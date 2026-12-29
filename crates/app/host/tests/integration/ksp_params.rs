//! KSP engine_par, filter subtypes, modulators, routing, convolution, and display readout tests.
#![cfg(test)]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use crate::support;

mod ksp_params {
    use std::sync::Arc;

    use kontra_engine::{Engine, Event, Plan, Region, SampleTime, Timed, Zone};
    use kontra_stream::{BlobKey, MemSource, Store, StoreConfig};

    use super::support::{
        MONO_F32 as FMT, RATE, dc_zone as zone, engine_level as level, ksp_engine as engine,
        ksp_engine_plan, timed_cc as cc, timed_off as off, timed_on as on,
    };

    #[test]
    fn a_script_bypass_takes_a_playing_voices_filter_out() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        // A high pass a route moves runs per voice; it blocks the zone's DC.
        plan.groups[0].inserts = vec![Some(super::support::fx(ir::EffectKind::Filter(
            ir::Filter {
                pass: ir::Pass::High,
                hz: 1000.0,
                stages: 1,
                ladder: None,
                damping: [1.4, 1.4, 1.4],
                gain: 1.0,
                octaves: 1.0,
                q_octaves: 0.0,
                band_2v1: false,
            },
        )))];
        plan.groups[0].mods = vec![ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(
                ir::Source::Controller(74),
                ir::ParamAddr::FilterCutoff { insert: 0 },
                0.0,
            ),
        }];
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on controller
            set_engine_par($ENGINE_PAR_EFFECT_BYPASS, 1, 0, 0, -1)
        end on",
        );
        assert!(level(&mut e, &[on(60)]).abs() < 1e-3, "filtered");
        let cc = Timed {
            at: SampleTime(0),
            body: Event::midi1(0xB0, 1, 100),
        };
        let open = level(&mut e, &[cc]);
        assert!((open - 0.5).abs() < 1e-3, "bypassed: {open}");
    }
    /// A group waveshaper bypassed at load clips each voice once a script
    /// switches it on.
    #[test]
    fn a_script_switches_on_a_waveshaper_bypassed_at_load() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Soft(1.0),
                lowpass_hz: None,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            }),
            bypass: true,
            output: 1.0,
            dry: 0.0,
        })];
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on controller
            set_engine_par($ENGINE_PAR_EFFECT_BYPASS, 0, 0, 0, -1)
        end on",
        );
        let dry = level(&mut e, &[on(60)]);
        assert!((dry - 0.5).abs() < 1e-3, "bypassed: {dry}");
        let cc = Timed {
            at: SampleTime(0),
            body: Event::midi1(0xB0, 1, 100),
        };
        level(&mut e, &[cc]);
        // 0.5 at four times the gain, then `2|x| − x²`: full scale.
        let on = level(&mut e, &[]);
        assert!((on - 1.0).abs() < 1e-2, "switched on: {on}");
    }
    #[test]
    fn a_script_finds_a_modulation_by_name_and_drives_it() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].mods = vec![ir::Mod {
            name: "Dyn".into(),
            slot: 3,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Controller(110), ir::ParamAddr::Volume, 0.0)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        }];
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on init
            set_engine_par($ENGINE_PAR_MOD_TARGET_INTENSITY, 1000000, 0, find_mod(0, \"Dyn\"), -1)
            set_controller(110, 64)
        end on",
        );
        // Full intensity: the level follows the controller linearly.
        let l = level(&mut e, &[on(60)]);
        assert!((l - 0.5 * 64.0 / 127.0).abs() < 1e-3, "{l}");
    }
    /// Table-driven KSP `on init` engine_par / modulator / bus / LFO / wavetable /
    /// stretch-speed / slot-type readback checks (Kontakt 8.13.1 oracle semantics).
    #[test]
    fn ksp_engine_par_init_readback_cases() {
        use kontra_engine::ir;

        struct Case {
            name: &'static str,
            setup: fn(&mut Plan),
            source: &'static str,
            want_msg: &'static str,
            want_unhandled: Option<u32>,
        }

        let cases: &[Case] = &[
            Case {
                name: "modulator_without_route",
                setup: |plan| {
                    plan.groups[0].routes = vec![ir::Routes {
                        slot: 33,
                        name: "Phase_P1".into(),
                        names: vec![String::new()],
                        depths: vec![0.0],
                    }];
                },
                source: "on init
                    message(find_mod(0, \"Phase_P1\") & \" \" & get_mod_idx(0, \"Phase_P1\") ...
                        & \" \" & find_mod(0, \"none\") & \" \" & get_mod_idx(0, \"none\") ...
                        & \" \" & $NI_NOT_FOUND)
                end on",
                want_msg: "33 33 0 -100 -100",
                want_unhandled: None,
            },
            Case {
                name: "get_target_idx_lookup",
                setup: |plan| {
                    plan.groups[0].routes = vec![ir::Routes {
                        slot: 3,
                        name: "LFO_P1".into(),
                        names: ["LFO_PITCH", "LFO_VOL", "LFO_PAN", "LFO_RES_F1_P1"]
                            .map(String::from)
                            .to_vec(),
                        depths: vec![0.0; 4],
                    }];
                },
                source: "on init
                    message(get_target_idx(0, get_mod_idx(0, \"LFO_P1\"), \"LFO_RES_F1_P1\") ...
                        & \" \" & get_target_idx(0, 3, \"nope\") & \" \" & get_target_idx(0, 9, \"LFO_VOL\"))
                end on",
                want_msg: "3 -100 -100",
                want_unhandled: None,
            },
            Case {
                name: "effect_and_lfo_laws",
                setup: |plan| {
                    let g = &mut plan.groups[0];
                    g.lfos = vec![ir::Lfo {
                        wave: ir::Wave::Multi {
                            weights: [0.0; 6],
                            width: 0.5,
                            normalize: true,
                        },
                        rate: ir::Rate::Hz(1.0),
                        phase: 0.0,
                        fade_ms: 0.0,
                        clock: ir::Clock::Voice,
                    }];
                    g.mods = vec![ir::Mod {
                        name: "LFO".into(),
                        slot: 3,
                        target: 0,
                        bypass: false,
                        route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pan, 0.0),
                    }];
                    g.inserts = vec![Some(super::support::fx(ir::EffectKind::Crush(ir::Crush {
                            rate: 1.0,
                            bits: 16.0,
                            noise: 0.0,
                            noise_tone: 1.0,
                            converter: None,
                        })))];
                },
                source: "on init
                    set_engine_par($ENGINE_PAR_LFO_SINE, 865000, 0, 3, -1)
                    set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 390018, 0, 3, -1)
                    set_engine_par($ENGINE_PAR_BITS, 500000, 0, 0, -1)
                    set_engine_par($ENGINE_PAR_INTMOD_PULSEWIDTH, 193000, 0, 3, -1)
                    message(get_engine_par($ENGINE_PAR_LFO_SINE, 0, 3, -1) & \" \" & get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 0, 3, -1) & \" \" & get_engine_par($ENGINE_PAR_BITS, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_INTMOD_PULSEWIDTH, 0, 3, -1))
                end on",
                want_msg: "865000 390018 500000 193000",
                want_unhandled: None,
            },
            Case {
                name: "num_groups_and_bus_volume",
                setup: |plan| {
                    let g = plan.groups[0].clone();
                    plan.groups.extend([g.clone(), g]);
                    let mut bus = plan.buses[0].clone();
                    bus.gain = (593_624.0f64 / 629_960.524_947_436_1).powi(3) as f32;
                    plan.buses.push(bus);
                },
                source: "on init
                    declare $before
                    $before := get_engine_par($ENGINE_PAR_VOLUME, -1, -1, 1024)
                    set_engine_par($ENGINE_PAR_VOLUME, 525135, -1, -1, 1024)
                    message($NUM_GROUPS & \" \" & $before & \" \" & get_engine_par($ENGINE_PAR_VOLUME, -1, -1, 1024))
                end on",
                want_msg: "3 593624 525135",
                want_unhandled: None,
            },
            Case {
                name: "stepped_lfo_whole_count",
                setup: |plan| {
                    let g = &mut plan.groups[0];
                    g.lfos = vec![ir::Lfo {
                        wave: ir::Wave::Sine,
                        rate: ir::Rate::Steps {
                            beats: 1.0 / 6.0,
                            count: 24.0,
                        },
                        phase: 0.0,
                        fade_ms: 0.0,
                        clock: ir::Clock::Voice,
                    }];
                    g.mods = vec![ir::Mod {
                        name: "LFO".into(),
                        slot: 3,
                        target: 0,
                        bypass: false,
                        route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pan, 0.0),
                    }];
                },
                source: "on init
                    set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 500000, 0, 3, -1)
                    message(get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 0, 3, -1))
                end on",
                want_msg: "500679",
                want_unhandled: None,
            },
            Case {
                name: "refused_out_of_range_set",
                setup: |plan| {
                    let k = kontra_kontakt_effects::supergt::INIT;
                    let model = kontra_kontakt_effects::supergt::MODULE.knob_model(&[
                        k.trim, k.saturation, k.character, k.sat_mode, k.char_mode, k.compress,
                        k.attack, k.release, k.hpf_mode, k.mix, 1.0,
                    ]);
                    plan.inserts = vec![Some(super::support::fx(model.build(&model.saved).unwrap()))];
                    plan.slot_shapes.saved_types = vec![(ir::RackAt::Inserts, 0, 46)];
                    plan.slot_models = vec![(ir::RackAt::Inserts, 0, model)];
                },
                source: "on init
                    declare @t
                    set_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, 500000, -1, 0, 1)
                    @t := get_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, -1, 0, 1)
                    set_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, 0, -1, 0, 1)
                    @t := @t & \" \" & get_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, -1, 0, 1)
                    set_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, -1, -1, 0, 1)
                    message(@t & \" \" & get_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, -1, 0, 1))
                end on",
                want_msg: "1 0 0",
                want_unhandled: None,
            },
            Case {
                name: "lfo_and_wavetable_readouts",
                setup: |plan| {
                    let g = &mut plan.groups[0];
                    g.lfos = vec![ir::Lfo {
                        wave: ir::Wave::Sine,
                        rate: ir::Rate::Steps {
                            beats: 1.0 / 6.0,
                            count: 24.0,
                        },
                        phase: 0.0,
                        fade_ms: 0.0,
                        clock: ir::Clock::Free,
                    }];
                    g.mods = vec![ir::Mod {
                        name: "LFO".into(),
                        slot: 3,
                        target: 0,
                        bypass: false,
                        route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pan, 0.0),
                    }];
                },
                source: "on init
                    declare @t
                    set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 500000, 0, 3, -1)
                    set_engine_par($ENGINE_PAR_LFO_PHASE, 250000, 0, 3, -1)
                    @t := get_engine_par_disp($ENGINE_PAR_INTMOD_FREQUENCY, 0, 3, -1)
                    @t := @t & \"|\" & get_engine_par_disp_ext($ENGINE_PAR_INTMOD_FREQUENCY, 0, 0, 3, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_LFO_PHASE, 0, 3, -1)
                    @t := @t & \"|\" & get_engine_par_disp($ENGINE_PAR_LFO_PHASE, 0, 3, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_INTMOD_RETRIGGER, 0, 3, -1)
                    set_engine_par($ENGINE_PAR_INTMOD_RETRIGGER, 500000, 0, 3, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_INTMOD_RETRIGGER, 0, 3, -1)
                    @t := @t & \"|\" & get_engine_par_disp_ext($ENGINE_PAR_WT_POSITION, 375491, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par_disp_ext($ENGINE_PAR_WT_INHARMONIC, 488462, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par_disp_ext($ENGINE_PAR_WT_MOD_TUNE, 501923, 0, -1, -1)
                    message(@t)
                end on",
                want_msg: "32.0|4609.0|250000|   90|0|1|37.5|-2.3|0.14",
                want_unhandled: Some(0),
            },
            Case {
                name: "lfo_rate_unit_switch",
                setup: |plan| {
                    let g = &mut plan.groups[0];
                    g.lfos = vec![ir::Lfo {
                        wave: ir::Wave::Sine,
                        rate: ir::Rate::Hz(2.0),
                        phase: 0.0,
                        fade_ms: 0.0,
                        clock: ir::Clock::Free,
                    }];
                    g.mods = vec![ir::Mod {
                        name: "LFO".into(),
                        slot: 3,
                        target: 0,
                        bypass: false,
                        route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pan, 0.0),
                    }];
                },
                source: "on init
                    declare @t
                    @t := get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY_UNIT, 0, 3, -1)
                    set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY_UNIT, $NI_SYNC_UNIT_16TH, 0, 3, -1)
                    set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 500000, 0, 3, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY_UNIT, 0, 3, -1)
                    @t := @t & \"|\" & get_engine_par_disp($ENGINE_PAR_INTMOD_FREQUENCY, 0, 3, -1)
                    set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY_UNIT, $NI_SYNC_UNIT_ABS, 0, 3, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY_UNIT, 0, 3, -1)
                    set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 500000, 0, 3, -1)
                    @t := @t & \"|\" & get_engine_par_disp($ENGINE_PAR_INTMOD_FREQUENCY, 0, 3, -1)
                    message(@t)
                end on",
                want_msg: "0|15|32.0|0|  1.5",
                want_unhandled: Some(0),
            },
            Case {
                name: "wavetable_form_mode",
                setup: |plan| {
                    plan.groups[0].wavetable = Some(kontra_prepare::read(ir::Wavetable {
                        position: 0.0,
                        phase: 0.0,
                        phase_random: 0.0,
                        gain: 1.0,
                        inharmonic: ir::Inharmonic::OFF,
                        modosc: ir::ModOsc::OFF,
                        quality: ir::Quality::High,
                        warps: [ir::Warp::OFF; 2],
                    }));
                },
                source: "on init
                    declare @t
                    @t := get_engine_par($ENGINE_PAR_WT_FORM_MODE, 0, -1, -1)
                    set_engine_par($ENGINE_PAR_WT_FORM_MODE, $NI_WT_FORM_SATURATE, 0, -1, -1)
                    set_engine_par($ENGINE_PAR_WT_FORM2_MODE, $NI_WT_FORM_BEND2P, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_FORM_MODE, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_FORM2_MODE, 0, -1, -1)
                    message(@t)
                end on",
                want_msg: "0|18|31",
                want_unhandled: Some(0),
            },
            Case {
                name: "wavetable_mod_wave_and_unit",
                setup: |plan| {
                    plan.groups[0].wavetable = Some(kontra_prepare::read(ir::Wavetable {
                        position: 0.0,
                        phase: 0.0,
                        phase_random: 0.0,
                        gain: 1.0,
                        inharmonic: ir::Inharmonic::OFF,
                        modosc: ir::ModOsc::OFF,
                        quality: ir::Quality::High,
                        warps: [ir::Warp::OFF; 2],
                    }));
                },
                source: "on init
                    declare @t
                    set_engine_par($ENGINE_PAR_WT_MOD_WAVE, 3, 0, -1, -1)
                    set_engine_par($ENGINE_PAR_WT_MOD_TUNE_UNIT, $NI_WT_MOD_TUNE_UNIT_HZ, 0, -1, -1)
                    set_engine_par($ENGINE_PAR_WT_PHASE, 250000, 0, -1, -1)
                    set_engine_par($ENGINE_PAR_WT_QUALITY, $NI_WT_QUALITY_BEST, 0, -1, -1)
                    @t := get_engine_par($ENGINE_PAR_WT_MOD_WAVE, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_MOD_TUNE_UNIT, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_PHASE, 0, -1, -1)
                    set_engine_par($ENGINE_PAR_WT_MOD_WAVE, 9, 0, -1, -1)
                    set_engine_par($ENGINE_PAR_WT_MOD_TUNE_UNIT, 3, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_MOD_WAVE, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_MOD_TUNE_UNIT, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_QUALITY, 0, -1, -1)
                    message(@t)
                end on",
                want_msg: "3|2|250000|3|2|3",
                want_unhandled: Some(1),
            },
            Case {
                name: "stretch_speed_percent",
                setup: |plan| {
                    plan.groups[0].speed = Some(1.0);
                },
                source: "on init
                    declare @t
                    set_engine_par($ENGINE_PAR_SPEED, 100000, 0, -1, -1)
                    @t := get_engine_par_disp($ENGINE_PAR_SPEED, 0, -1, -1)
                    set_engine_par($ENGINE_PAR_SPEED, 500000, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par_disp($ENGINE_PAR_SPEED, 0, -1, -1)
                    set_engine_par($ENGINE_PAR_SPEED, 1000000, 0, -1, -1)
                    @t := @t & \"|\" & get_engine_par_disp($ENGINE_PAR_SPEED, 0, -1, -1)
                    message(@t)
                end on",
                want_msg: "26.4|100.0|800.0",
                want_unhandled: Some(0),
            },
            Case {
                name: "other_effect_type_par_ignored",
                setup: |plan| {
                    plan.groups[0].inserts = vec![Some(super::support::fx(ir::EffectKind::Crush(ir::Crush {
                            rate: 0.1,
                            bits: 8.0,
                            noise: 0.0,
                            noise_tone: 0.8,
                            converter: None,
                        })))];
                    let lofi = kontra_ksp::constant("$EFFECT_TYPE_LOFI").unwrap();
                    plan.slot_shapes.saved_types = vec![(ir::RackAt::Group(0), 0, lofi)];
                },
                source: "on init
                    set_engine_par($ENGINE_PAR_STEREO_PAN, 123456, 0, 0, 1026)
                    message(get_engine_par($ENGINE_PAR_STEREO_PAN, 0, 0, 1026))
                end on",
                want_msg: "0",
                want_unhandled: Some(0),
            },
        ];

        for case in cases {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
            (case.setup)(&mut plan);
            let e = ksp_engine_plan(&store, plan, case.source);
            assert_eq!(e.last_message(), case.want_msg, "{}", case.name);
            if let Some(want_u) = case.want_unhandled {
                let got_u: u32 = e.unhandled_actions().iter().map(|a| a.1).sum();
                assert_eq!(
                    got_u,
                    want_u,
                    "{}: unhandled={:?}",
                    case.name,
                    e.unhandled_actions()
                );
            }
        }
    }
    #[test]
    fn route_intensities_follow_kontakts_laws() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let route = |target| ir::Mod {
            name: "LFO".into(),
            slot: 3,
            target,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Controller(110), ir::ParamAddr::Volume, 0.5)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        };
        plan.groups[0].mods = vec![route(1), route(0)];
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on init
            declare $a
            declare $b
            set_engine_par($ENGINE_PAR_MOD_TARGET_INTENSITY, 500000, 0, 3, 1)
            $a := get_engine_par($ENGINE_PAR_MOD_TARGET_INTENSITY, 0, 3, 1)
            set_engine_par($ENGINE_PAR_INTMOD_INTENSITY, 250000, 0, 3, -1)
            $b := get_engine_par($ENGINE_PAR_MOD_TARGET_MP_INTENSITY, 0, 3, 0)
            message($a & \" \" & $b & \" \" & get_engine_par($ENGINE_PAR_RELEASE_TRIGGER, 0, 0, -1))
            set_controller(110, 0)
        end on",
        );
        // Knob depth follows x², bipolar writers follow (2x − 1)³; generic -1 is route 0.
        assert_eq!(e.last_message(), "500000 250000 0");
        // Route 1 at depth 0.25 and route 0 at -0.125 (inverted):
        // at CC=0, route 1 attenuates to 0.75 and inverted route 0 stays at 1.0 (never boosts).
        let l = level(&mut e, &[on(60)]);
        assert!((l - 0.5 * 0.75 * 1.0).abs() < 1e-3, "{l}");
        // At CC=127, route 1 is 1.0 and inverted route 0 attenuates to 1 - 0.125 = 0.875.
        level(&mut e, &[cc(110, 127)]);
        for _ in 0..10 {
            level(&mut e, &[]);
        }
        let hi = level(&mut e, &[]);
        assert!((hi - 0.5 * 1.0 * 0.875).abs() < 1e-3, "{hi}");
    }
    /// Every group row of the optional `engine_par_clamp.tsv` fixture table
    /// (`Group`: par, value set, index, value held before, value read after):
    /// a start criterion drops every set, the voice group keeps any value
    /// unclamped, and `POST_FX_SLOT` stays 0.
    ///
    /// Set `KONTRA_MEASURED_FIXTURES_DIR` to run against external fixtures.
    #[test]
    fn a_groups_controls_take_sets_as_kontakt_takes_them() {
        use kontra_engine::ir::held_key;
        let path = std::env::var_os("KONTRA_MEASURED_FIXTURES_DIR")
            .map(std::path::PathBuf::from)
            .and_then(|dir| {
                let flat = dir.join("engine_par_clamp.tsv");
                if flat.is_file() {
                    Some(flat)
                } else {
                    let nested = dir.join("kontakt-bindings").join("engine_par_clamp.tsv");
                    nested.is_file().then_some(nested)
                }
            })
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../..")
                    .join("docs")
                    .join("re")
                    .join("kontakt-bindings")
                    .join("engine_par_clamp.tsv")
            });
        // anti-slop:allow-silent-return optional local measured fixture table (absent in public mirror)
        let Ok(table) = std::fs::read_to_string(&path) else {
            return;
        };
        let rows: Vec<Vec<&str>> = table
            .lines()
            .map(|l| l.split('\t').collect())
            .filter(|r: &Vec<&str>| r.first() == Some(&"Group"))
            .collect();
        assert!(rows.len() >= 13 * 9, "{}", rows.len());
        let int = |s: &str| s.parse::<i32>().unwrap();
        for r in &rows {
            let (par, value, index, before, after) =
                (r[3], int(r[4]), int(r[6]), int(r[8]), int(r[9]));
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
            let at = i8::try_from(index).unwrap();
            if par == "$ENGINE_PAR_TRACKING" {
                plan.groups[0].keytrack = f64::from(before);
            } else {
                plan.groups[0].held = vec![(at, held_key(par), before)];
            }
            let source = format!(
                "on init\n set_engine_par({par}, {value}, 0, {index}, -1)\n \
             message(get_engine_par({par}, 0, {index}, -1))\nend on"
            );
            let e = ksp_engine_plan(&store, plan, &source);
            assert_eq!(e.last_message(), after.to_string(), "{par} set {value}");
        }
    }
    #[test]
    fn a_script_sets_the_stages_of_a_routed_ahdsr() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let point = |ms, level| ir::Breakpoint {
            ms,
            level,
            curve: 0.0,
        };
        let g = &mut plan.groups[0];
        g.envelopes = vec![ir::Breakpoints {
            start: 0.0,
            points: vec![
                point(500.0, 1.0),
                point(0.0, 1.0),
                point(500.0, 1.0),
                point(10.0, 0.0),
            ],
            sustain: Some(2),
            loop_from: None,
            stages: true,
        }];
        // A flex envelope of the same shape at slot 1: no stages to set.
        let flex = ir::Breakpoints {
            stages: false,
            ..g.envelopes[0].clone()
        };
        g.envelopes.push(flex);
        g.mods = vec![ir::Mod {
            name: "ENV_AHDSR".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Volume, 1.0)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        }];
        g.mods.push(ir::Mod {
            name: "ENV_FLEX".into(),
            slot: 1,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Envelope(1), ir::ParamAddr::Pan, 0.0),
        });
        let mut e = ksp_engine_plan(&store, plan, "on init
            set_engine_par($ENGINE_PAR_ATTACK, 600000, 0, 1, -1)
            set_engine_par($ENGINE_PAR_ATTACK, 0, 0, 0, -1)
            set_engine_par($ENGINE_PAR_DECAY, 0, 0, 0, -1)
            set_engine_par($ENGINE_PAR_SUSTAIN, 500000, 0, 0, -1)
            set_engine_par($ENGINE_PAR_RELEASE, 250000, 0, 0, -1)
            message(get_engine_par($ENGINE_PAR_SUSTAIN, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_RELEASE, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_ATTACK, 0, 1, -1))
        end on");
        // A flex envelope reads 0 for AHDSR stage writes.
        assert_eq!(e.last_message(), "500000 250000 0");
        // No attack or decay: the note sits at the sustain level, 0.5³.
        let l = level(&mut e, &[on(60)]);
        assert!((l - 0.5 * 0.125).abs() < 1e-3, "{l}");
    }
    #[test]
    fn slot_knobs_move_a_filters_fields_through_the_slots_own_laws() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let filter = Some(super::support::fx(ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 300.0,
            stages: 1,
            ladder: None,
            damping: [2.0; 3],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        })));
        plan.groups[0].inserts = vec![filter.clone()];
        plan.inserts = vec![None, filter.clone()];
        let mut bus = plan.buses[0].clone();
        bus.inserts = vec![filter];
        plan.buses.push(bus);
        let law = |at, slot, knob, field, law| ir::SlotLaw {
            at,
            slot,
            knob,
            field,
            law,
        };
        let (group, inserts) = (ir::RackAt::Group(0), ir::RackAt::Inserts);
        let (cutoff, resonance) = (ir::SlotKnob::Cutoff, ir::SlotKnob::Resonance);
        plan.slot_laws = vec![
            law(
                group,
                0,
                cutoff,
                ir::EffectParam::FilterHz,
                ir::Law::Exp {
                    lo: 100.0,
                    hi: 10_000.0,
                },
            ),
            law(
                group,
                0,
                resonance,
                ir::EffectParam::FilterDamping(0),
                ir::Law::Linear { lo: 2.0, hi: 0.1 },
            ),
            law(
                group,
                0,
                resonance,
                ir::EffectParam::FilterGain,
                ir::Law::Linear { lo: 1.0, hi: 0.5 },
            ),
            law(
                ir::RackAt::Bus(0),
                0,
                cutoff,
                ir::EffectParam::FilterHz,
                ir::Law::Linear {
                    lo: 20.0,
                    hi: 20_000.0,
                },
            ),
            law(
                inserts,
                1,
                cutoff,
                ir::EffectParam::FilterHz,
                ir::Law::Linear {
                    lo: 20.0,
                    hi: 20_000.0,
                },
            ),
        ];
        let e = ksp_engine_plan(&store, plan, "on init
            set_engine_par($ENGINE_PAR_CUTOFF, 500000, 0, 0, -1)
            set_engine_par($ENGINE_PAR_RESONANCE, 250000, 0, 0, -1)
            set_engine_par($ENGINE_PAR_CUTOFF, 750000, -1, 1, 1)
            set_engine_par($ENGINE_PAR_CUTOFF, 250000, -1, 0, 1024)
            message(get_engine_par($ENGINE_PAR_CUTOFF, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_RESONANCE, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_CUTOFF, -1, 1, 1) & \" \" & get_engine_par($ENGINE_PAR_CUTOFF, -1, 0, 1024))
        end on");
        assert_eq!(e.last_message(), "500000 250000 750000 250000");
    }
    /// `EFFECT_SUBTYPE` switches a filter to a shape its slot offers: the
    /// resonance moves to the new last stage, the first goes critically damped.
    #[test]
    fn effect_subtype_switches_a_filter_to_its_slots_shape() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].inserts = vec![Some(super::support::fx(ir::EffectKind::Filter(
            ir::Filter {
                pass: ir::Pass::Low,
                hz: 300.0,
                stages: 1,
                ladder: None,
                damping: [2.0; 3],
                gain: 1.0,
                octaves: 0.0,
                q_octaves: 0.0,
                band_2v1: false,
            },
        )))];
        let law = |knob, field, law| ir::SlotLaw {
            at: ir::RackAt::Group(0),
            slot: 0,
            knob,
            field,
            law,
        };
        plan.slot_laws = vec![
            law(
                ir::SlotKnob::Resonance,
                ir::EffectParam::FilterLastDamping,
                ir::Law::Linear { lo: 2.0, hi: 0.1 },
            ),
            // Read the first stage and the gain back.
            law(
                ir::SlotKnob::Attack,
                ir::EffectParam::FilterDamping(0),
                ir::Law::Linear { lo: 2.0, hi: 0.0 },
            ),
            law(
                ir::SlotKnob::Release,
                ir::EffectParam::FilterGain,
                ir::Law::Linear { lo: 0.0, hi: 1.0 },
            ),
        ];
        plan.slot_shapes.slots = vec![(ir::RackAt::Group(0), 0)];
        plan.slot_shapes.shapes = vec![ir::SlotShape {
            id: 103,
            filter: ir::Filter {
                pass: ir::Pass::Low,
                hz: 300.0,
                stages: 2,
                ladder: None,
                damping: [2.0; 3],
                gain: 1.0,
                octaves: 0.0,
                q_octaves: 0.0,
                band_2v1: false,
            },
            laws: Vec::new().into(),
        }];
        // A shape with its own resonance law: the gain falls as it rises.
        let mut own = plan.slot_shapes.shapes[0].clone();
        own.id = 58;
        own.laws = vec![(
            ir::SlotKnob::Resonance,
            ir::EffectParam::FilterGain,
            ir::Law::Linear { lo: 1.0, hi: 0.0 },
        )]
        .into();
        plan.slot_shapes.shapes.push(own);
        let e = ksp_engine_plan(&store, plan, "on init
            set_engine_par($ENGINE_PAR_RESONANCE, 250000, 0, 0, -1)
            declare @s
            @s := get_engine_par($ENGINE_PAR_COMP_ATTACK, 0, 0, -1) & \" \"
            set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, 999, 0, 0, -1)
            @s := @s & get_engine_par($ENGINE_PAR_COMP_ATTACK, 0, 0, -1) & \" \"
            set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, 103, 0, 0, -1)
            @s := @s & get_engine_par($ENGINE_PAR_COMP_ATTACK, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_RESONANCE, 0, 0, -1) & \" \"
            set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, 58, 0, 0, -1)
            message(@s & get_engine_par($ENGINE_PAR_RESONANCE, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_COMP_DECAY, 0, 0, -1))
        end on");
        assert_eq!(e.last_message(), "237500 237500 0 250000 250000 750000");
    }
    /// A switch to a shape with its own cutoff law (AR → Daft, say) keeps the
    /// cutoff setting and moves the Hz to the new law.
    #[test]
    fn effect_subtype_keeps_the_cutoff_setting_through_the_new_law() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let filter = ir::Filter {
            pass: ir::Pass::Low,
            hz: 300.0,
            stages: 1,
            ladder: None,
            damping: [2.0; 3],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        };
        plan.groups[0].inserts = vec![Some(super::support::fx(ir::EffectKind::Filter(filter)))];
        let hz = |knob, lo, hi| ir::SlotLaw {
            at: ir::RackAt::Group(0),
            slot: 0,
            knob,
            field: ir::EffectParam::FilterHz,
            law: ir::Law::Linear { lo, hi },
        };
        // The delay-time knob reads the Hz back.
        plan.slot_laws = vec![
            hz(ir::SlotKnob::Cutoff, 100.0, 1100.0),
            hz(ir::SlotKnob::DelayTime, 0.0, 10_000.0),
        ];
        let own = (
            ir::SlotKnob::Cutoff,
            ir::EffectParam::FilterHz,
            ir::Law::Linear {
                lo: 1000.0,
                hi: 2000.0,
            },
        );
        plan.slot_shapes.slots = vec![(ir::RackAt::Group(0), 0)];
        plan.slot_shapes.shapes = vec![ir::SlotShape {
            id: 70,
            filter,
            laws: vec![own].into(),
        }];
        let e = ksp_engine_plan(&store, plan, "on init
            set_engine_par($ENGINE_PAR_CUTOFF, 500000, 0, 0, -1)
            declare @s
            @s := get_engine_par($ENGINE_PAR_DL_TIME, 0, 0, -1) & \" \"
            set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, 70, 0, 0, -1)
            message(@s & get_engine_par($ENGINE_PAR_CUTOFF, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_DL_TIME, 0, 0, -1))
        end on");
        assert_eq!(e.last_message(), "60000 500000 150000");
    }
    #[test]
    fn a_script_sets_a_send_effects_wet_and_dry_levels() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Gain(2.0)))];
        // Wet off, dry at unity (396851): only the dry path passes.
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on init
            set_engine_par($ENGINE_PAR_SEND_EFFECT_OUTPUT_GAIN, 0, -1, 0, $NI_INSERT_BUS)
            set_engine_par($ENGINE_PAR_SEND_EFFECT_DRY_LEVEL, 396851, -1, 0, $NI_INSERT_BUS)
        end on",
        );
        let l = level(&mut e, &[on(60)]);
        assert!((l - 0.5).abs() < 1e-3, "{l}");
    }
    /// `$NI_BUS_OFFSET + n` puts a group on bus n; −1 puts it back on the main bus.
    #[test]
    fn a_script_moves_a_group_onto_a_bus() {
        use kontra_engine::Bus;
        let play = |set: &str| {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
            plan.buses.push(Bus {
                name: "Room".into(),
                gain: 0.5,
                pan: 0.0,
                inserts: Vec::new(),
                sends: Vec::new(),
                to_main: true,
                output: 0,
                muted: false,
                solo: false,
                solo_safe: false,
                enabled: true,
                mono: false,
                mods: Vec::new(),
                blends: Vec::new(),
                lfos: Vec::new(),
            });
            let mut e = ksp_engine_plan(
                &store,
                plan,
                &format!(
                    "on init
                    set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, $NI_BUS_OFFSET, 0, -1, -1)
                    {set}
                    message(get_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 0, -1, -1))
                end on"
                ),
            );
            (level(&mut e, &[on(60)]), e.last_message().to_owned())
        };
        let (l, read) = play("");
        assert!(
            (l - 0.25).abs() < 1e-3 && read == "1024",
            "on the bus: {l} {read}"
        );
        let (l, read) = play("set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, -1, 0, -1, -1)");
        assert!(
            (l - 0.5).abs() < 1e-3 && read == "-1",
            "on the main bus: {l} {read}"
        );
    }
    /// `set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, n, -1, -1, $NI_BUS_OFFSET + b)`
    /// in `on init` routes bus b to stem n: the engine grows that stem, the bus
    /// plays only there, and the script reads both back.
    #[test]
    fn a_script_routes_a_bus_to_another_output() {
        use kontra_engine::Bus;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.buses.push(Bus {
            name: "Room".into(),
            ..plan.buses[0].clone()
        });
        let stem = 2;
        let mut e = ksp_engine_plan(
            &store,
            plan,
            &format!(
                "on init
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, $NI_BUS_OFFSET, 0, -1, -1)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, {stem}, -1, -1, $NI_BUS_OFFSET)
                message(get_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, -1, -1, $NI_BUS_OFFSET))
            end on"
            ),
        );
        assert_eq!(e.last_message(), stem.to_string());
        assert_eq!(e.output_count(), stem + 1);
        let mut bufs = vec![vec![[0.0_f32; 2]; 4096]; stem + 1];
        let mut outs: Vec<&mut [[f32; 2]]> = bufs.iter_mut().map(Vec::as_mut_slice).collect();
        e.process_multi(&mut outs, &[on(60)]);
        let last: Vec<f32> = bufs.iter().map(|b| b.last().unwrap()[0]).collect();
        for (n, &l) in last.iter().enumerate() {
            if n == stem {
                assert!((l - 0.5).abs() < 1e-3, "stem {n}: {last:?}");
            } else {
                assert!(l.abs() < 1e-6, "stem {n} silent: {last:?}");
            }
        }
    }
    #[test]
    fn a_script_sets_a_send_level_by_the_volume_law() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Sends([0.0; 8]),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.sends = vec![Some(super::support::fx(ir::EffectKind::Gain(1.0)))];
        // Chorus's reverb mix at 80 of 127; its saved level is 0.24994.
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on init
            set_engine_par($ENGINE_PAR_SENDLEVEL_0, 396821, -1, 0, $NI_INSERT_BUS)
        end on",
        );
        let l = level(&mut e, &[on(60)]);
        // Dry 0.5 plus the send's return 0.5 × 0.25.
        assert!((l - 0.5 * 1.24997).abs() < 1e-3, "{l}");
    }
    /// Level of the reverb tail 0.25 s after a 2 s note, through a reverb in the
    /// instrument insert whose time is 0.5 s unless `script` moves it.
    fn reverb_tail(script: &str) -> f32 {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Reverb(
            ir::Reverb {
                seconds: 0.5,
                size: 1.0,
                network: None,
                damping: 0.0,
                diffusion: 1.0,
                predelay_ms: 0.0,
                high_cut_hz: 20_000.0,
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: 0.0,
                modulation_hz: 0.0,
            },
        )))];
        let mut e = ksp_engine_plan(&store, plan, script);
        let mut out = vec![[0.0f32; 2]; 4096];
        e.process(&mut out, &[on(60)]);
        // 26 blocks of 4096 frames: the note ends at 96000 frames, the last block starts 0.22 s later.
        for _ in 0..26 {
            e.process(&mut out, &[]);
        }
        let energy: f32 = out.iter().map(|f| f[0] * f[0]).sum();
        10.0 * (energy / 4096.0).max(1e-30).log10()
    }
    #[test]
    fn a_script_moves_a_playing_reverbs_time() {
        let short = reverb_tail("on init\nend on");
        // RV2_TIME 500000 is x = 0.5: 0.5·e^(3.7·0.5) ≈ 3.2 s, set on the note as it plays.
        let long = reverb_tail(
            "on note
            set_engine_par($ENGINE_PAR_RV2_TIME, 500000, -1, 0, $NI_INSERT_BUS)
        end on",
        );
        assert!(long > short + 10.0, "short {short} dB, long {long} dB");
    }
    /// `set_engine_par` async semantics: returns −1 in `on init` (including
    /// effect type sets); outside `on init`, an effect type change returns its
    /// async id and `on async_complete` follows.
    #[test]
    fn an_effect_type_change_outside_init_completes_asynchronously() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $a
            declare $i
            declare $b
            $a := set_engine_par($ENGINE_PAR_EFFECT_BYPASS, 1, -1, 0, 1)
            $i := set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_NONE, -1, 0, 1)
        end on
        on note
            $b := set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_NONE, -1, 0, 1)
        end on
        on async_complete
            message($a & \" \" & $i & \" \" & $b & \" \" & $NI_ASYNC_ID)
        end on",
        );
        level(&mut e, &[on(60)]);
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "-1 -1 1 1");
    }
    /// An effect type loads into an empty slot: at once in `on init`; later the
    /// host builds it off the audio thread, and `on async_complete` follows its
    /// install.
    #[test]
    fn a_script_loads_an_effect_type_into_a_slot() {
        use kontra_engine::{Prepared, ir};
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].mods.clear();
        plan.inserts = vec![None];
        let high = ir::Filter {
            pass: ir::Pass::High,
            hz: 10_000.0,
            stages: 1,
            ladder: None,
            damping: [2.0; 3],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        };
        let ty = |id, effect| ir::SlotType {
            id,
            subtype: false,
            reads: id * 10,
            kind: id,
            effect,
            laws: Vec::new().into(),
            model: None,
        };
        let effect = super::support::fx(ir::EffectKind::Filter(high));
        plan.slot_shapes.types = vec![ty(0, None), ty(7, Some(effect))];
        plan.inserts.push(None);
        plan.slot_shapes.subtypes = vec![(ir::RackAt::Inserts, 1, 90)];
        let mut e = ksp_engine_plan(&store, plan, "on init
            declare $a
            declare $b
            $a := set_engine_par($ENGINE_PAR_EFFECT_TYPE, 7, -1, 0, 1)
            message(get_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, -1, 0, 1) & \" \" & get_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, -1, 1, 1))
        end on
        on note
            $b := set_engine_par($ENGINE_PAR_EFFECT_TYPE, 0, -1, 0, 1)
        end on
        on async_complete
            message($a & \" \" & $b & \" \" & $NI_ASYNC_ID)
        end on");
        // The loaded type's subtype, and slot 1's saved one.
        assert_eq!(e.last_message(), "70 90");
        // The high-pass loaded in init holds the DC back.
        assert!(level(&mut e, &[on(60)]).abs() < 1e-3);
        let mut requests = Vec::new();
        e.drain_requests(|r| requests.push(r));
        assert_eq!(requests.len(), 1);
        assert!(level(&mut e, &[]).abs() < 1e-3, "nothing until installed");
        assert_eq!(e.last_message(), "70 90");
        let old = e.install(Prepared::new(requests[0].clone(), None, RATE));
        assert!(old.request().effect.is_some(), "the high-pass comes back");
        assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
        assert_eq!(e.last_message(), "-1 1 1");
    }
    /// `wait_async` holds its callback until the effect type it waits on is
    /// installed, so the knob writes after it reach the new unit (Conflux's FX
    /// menu: subtype, wait, cutoff).
    #[test]
    fn wait_async_holds_until_the_effect_type_is_installed() {
        use kontra_engine::{Prepared, ir};
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].mods.clear();
        plan.inserts = vec![None];
        let ty = |id| ir::SlotType {
            id,
            subtype: false,
            reads: id * 10,
            kind: id,
            effect: None,
            laws: Vec::new().into(),
            model: None,
        };
        plan.slot_shapes.types = vec![ty(0), ty(7)];
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on init
            set_engine_par($ENGINE_PAR_EFFECT_TYPE, 7, -1, 0, 1)
            message(\"init \" & get_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, -1, 0, 1))
        end on
        on note
            wait_async(set_engine_par($ENGINE_PAR_EFFECT_TYPE, 0, -1, 0, 1))
            message(\"after \" & get_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, -1, 0, 1))
        end on",
        );
        assert_eq!(e.last_message(), "init 70");
        level(&mut e, &[on(60)]);
        let mut requests = Vec::new();
        e.drain_requests(|r| requests.push(r));
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "init 70", "still waiting");
        e.install(Prepared::new(requests[0].clone(), None, RATE));
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "after 0");
    }
    /// `$ENGINE_PAR_RV2_TYPE` after `on init` builds the reverb again with the
    /// other network (Hall is 1, measured), its controls as the script left them;
    /// it saves no effect type, and the network it already plays asks nothing.
    #[test]
    fn a_reverb_type_change_rebuilds_the_reverb_with_its_network() {
        use kontra_engine::{Prepared, ir};
        let [room, hall] = kontra_format_kontakt::reverb_networks();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Reverb(kontra_format_kontakt::reverb(0, [0.5; 9])),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on note
            set_engine_par($ENGINE_PAR_RV2_TIME, 0, -1, 0, $NI_INSERT_BUS)
            set_engine_par($ENGINE_PAR_RV2_TYPE, $NI_REVERB2_TYPE_HALL, -1, 0, $NI_INSERT_BUS)
        end on",
        );
        level(&mut e, &[on(60)]);
        let mut requests = Vec::new();
        e.drain_requests(|r| requests.push(r));
        let [r] = &requests[..] else {
            panic!("{requests:?}");
        };
        let Some(ir::EffectKind::Reverb(reverb)) = r.effect.as_ref().map(|e| e.kind.clone()) else {
            panic!("{r:?}");
        };
        assert_ne!(room, hall);
        assert_eq!(
            (reverb.network, reverb.seconds, r.ty),
            (Some(hall), 0.5, None)
        );
        e.install(Prepared::new(r.clone(), None, RATE));
        level(&mut e, &[on(62)]);
        e.drain_requests(|r| panic!("{r:?}"));
    }
    #[test]
    fn a_bus_pan_glides_in_a_line_over_50_ms() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        for g in &mut plan.groups {
            g.mods.clear();
            g.bus = 1;
        }
        let bus = plan.buses[0].clone();
        plan.buses.push(bus);
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on controller
            set_engine_par($ENGINE_PAR_PAN, 0, -1, -1, 1024)
        end on",
        );
        let mut out = vec![[0.0; 2]; 480];
        e.process(&mut out, &[on(60)]);
        let [l, r] = out[479];
        // Hard left in Kontakt 8: R falls 0.2 every 10 ms, L holds.
        let cc = Timed {
            at: SampleTime(0),
            body: Event::midi1(0xB0, 1, 100),
        };
        e.process(&mut out, &[cc]);
        assert!(
            (out[479][0] - l).abs() < 1e-4 && (out[479][1] - 0.8 * r).abs() < 1e-3,
            "{:?} from {l} {r}",
            out[479]
        );
        let mut rest = vec![[0.0; 2]; 1920];
        e.process(&mut rest, &[]);
        assert!(
            rest[1918][1] > 0.0 && rest[1919][1].abs() < 1e-6,
            "{:?}",
            &rest[1916..]
        );
    }
    #[test]
    fn a_scripts_group_pan_glides_as_a_one_pole() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        let source = "on controller\n  set_engine_par($ENGINE_PAR_PAN, 1000000, 0, -1, -1)\nend on";
        let mut e = ksp_engine_plan(&store, plan, source);
        let mut out = vec![[0.0f32; 2]; 48_000];
        e.process(&mut out, &[on(60)]);
        let centre = out[47_999][0];
        e.process(
            &mut out,
            &[Timed {
                at: SampleTime(0),
                body: Event::midi1(0xB0, 20, 1),
            }],
        );
        // Hard right: the left side falls as a one-pole of 37.5 ms.
        let left = |ms: f32| out[(ms * 48.0) as usize][0] / centre;
        assert!(left(1.0) > 0.9, "{}", left(1.0));
        assert!(
            (left(37.5) - (-1.0f32).exp()).abs() < 0.05,
            "{}",
            left(37.5)
        );
        assert!(left(150.0) < 0.03, "{}", left(150.0));
    }
    #[test]
    fn a_linear_volume_controller_and_an_expression_controller_scale_the_output() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.output.controllers = Some(ir::OutputControllers {
            volume: 7,
            pan: 10,
            top_db: 6.0,
            power: 1,
            expression: Some(11),
        });
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let cc = |n: u8, v: u8| Timed {
            at: SampleTime(0),
            body: Event::midi1(0xB0, n, v),
        };
        let mut out = vec![[0.0f32; 2]; 48_000];
        e.process(&mut out, &[on(60)]);
        assert!((out[47_999][0] - 0.5).abs() < 1e-4, "{:?}", out[47_999]);
        e.process(&mut out, &[cc(7, 64), cc(11, 32)]);
        let gain = 10f32.powf(6.0 / 20.0) * 64.0 / 127.0 * 32.0 / 127.0;
        assert!(
            (out[47_999][0] - 0.5 * gain).abs() < 1e-4,
            "{:?}",
            out[47_999]
        );
    }
    #[test]
    fn volume_and_pan_controllers_set_the_output_unless_a_script_ignores_them() {
        use kontra_engine::ir;
        let run = |source: &str| {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
            for g in &mut plan.groups {
                g.mods.clear();
            }
            // Saved at -6 dB; CC 7 replaces it, CC 10 pans.
            plan.output = ir::Output {
                volume_db: -6.0,
                controllers: Some(ir::OutputControllers {
                    volume: 7,
                    pan: 10,
                    top_db: 0.0,
                    power: 3,
                    expression: None,
                }),
                ..ir::Output::UNITY
            };
            let mut e = ksp_engine_plan(&store, plan, source);
            let cc = |n: u8, v: u8| Timed {
                at: SampleTime(0),
                body: Event::midi1(0xB0, n, v),
            };
            let mut out = vec![[0.0f32; 2]; 48_000];
            e.process(&mut out, &[on(60)]);
            let saved = out[47_999];
            e.process(&mut out, &[cc(7, 64), cc(10, 32)]);
            (saved, out[47_999])
        };
        let (saved, moved) = run("on init\nend on");
        let half = 10f32.powf(-6.0 / 20.0);
        assert!((saved[0] - 0.5 * half).abs() < 1e-4, "{saved:?}");
        let cubed = (64.0f32 / 127.0).powi(3);
        assert!((moved[0] - 0.5 * cubed).abs() < 1e-4, "{moved:?}");
        assert!(
            (moved[1] - 0.5 * cubed * 32.0 / 63.5).abs() < 1e-4,
            "{moved:?}"
        );
        let (saved, ignored) = run("on controller\n  ignore_controller\nend on");
        assert_eq!(saved, ignored);
    }
    /// A filter a script loads after `on init` follows the shape a later
    /// subtype write switches it to: the loaded low pass passes the zone's DC,
    /// the high pass it becomes blocks it.
    #[test]
    fn a_loaded_filter_follows_its_subtype() {
        use kontra_engine::{Prepared, ir};
        let filter = |pass| ir::Filter {
            pass,
            hz: 2000.0,
            stages: 1,
            ladder: None,
            damping: [1.4; 3],
            gain: 1.0,
            octaves: 10.0,
            q_octaves: 0.0,
            band_2v1: false,
        };
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].mods.clear();
        plan.inserts = vec![None];
        let effect = Some(super::support::fx(ir::EffectKind::Filter(filter(
            ir::Pass::Low,
        ))));
        plan.slot_shapes.types = vec![ir::SlotType {
            id: 7,
            subtype: false,
            reads: 0,
            kind: 7,
            effect,
            laws: Vec::new().into(),
            model: None,
        }];
        plan.slot_shapes.slots = vec![(ir::RackAt::Inserts, 0)];
        plan.slot_shapes.shapes = vec![ir::SlotShape {
            id: 54,
            filter: filter(ir::Pass::High),
            laws: Vec::new().into(),
        }];
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on note
            wait_async(set_engine_par($ENGINE_PAR_EFFECT_TYPE, 7, -1, 0, 1))
            set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, 54, -1, 0, 1)
        end on",
        );
        level(&mut e, &[on(60)]);
        let mut requests = Vec::new();
        e.drain_requests(|r| requests.push(r));
        e.install(Prepared::new(requests[0].clone(), None, RATE));
        level(&mut e, &[]);
        let after = level(&mut e, &[]);
        assert!(after.abs() < 1e-3, "{after}");
    }
    /// What Kontakt 8.13.1 showed for ANALOG STRINGS' parameters at settings
    /// 0, .1, .25, .5, .75 and 1 (oracle probe 2026-10-29, scratch/laneB/disp).
    #[test]
    fn parameter_texts_read_as_kontakt_shows_them() {
        let cases = [
            ("CUTOFF", "  8.2| 18.9| 66.4|538.6|  4.4k| 35.5k"),
            ("RESONANCE", "0.0|10.0|25.0|50.0|75.0|100.0"),
            ("ATK_CURVE", "-100|-80|-50|0|50|100"),
            ("BITS", "  1.0|  1.6|  4.0|  8.0| 12.0|Off"),
            ("FREQUENCY", " 50.0|  4.8k| 12.0k| 24.0k| 36.0k|Off"),
            ("CH_PHASE", "  0.0|  9.0| 22.5| 45.0| 67.5| 90.0"),
            ("CH_SPEED", " 0.05| 0.08| 0.18| 0.63|  2.2|  8.0"),
            ("COMP_ATTACK", "  1.0|  3.4| 10.8| 52.8|232.4|  1.0k"),
            ("COMP_DECAY", " 50.0| 74.6|135.0|358.7|948.0|  2.5k"),
            ("FREQ2", " 20.0| 39.9|112.5|632.5|  3.6k| 20.0k"),
            ("GAIN1", "-18.0|-14.4| -9.0| 0.00|  9.0| 18.0"),
            ("LFO_DELAY", " 0.00|  2.7| 14.8|139.4|  1.2k| 10.0k"),
            ("LIM_IN_GAIN", "-24.0|-19.2|-12.0| 0.00| 12.0| 24.0"),
            ("LIM_RELEASE", " 10.0| 16.7| 34.3|107.7|329.5|  1.0k"),
            ("RATIO", "1: 1.0|1: 1.4|1: 2.2|1: 5.0|1:11.2|1:25.0"),
            ("RV_PREDELAY", " 0.00|  1.1|  4.2| 17.1| 56.9|180.0"),
            ("SHAPE", "-100.0|-80.0|-50.0|0.0|50.0|100.0"),
            ("STEREO", "mono|-80.0|-50.0|0.0|50.0|100.0"),
            ("STEREO_PAN", "100 L|80 L|50 L|Center|50 R|100 R"),
            ("THRESHOLD", "-68.0|-61.5|-51.8|-35.5|-19.2| -3.0"),
        ];
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        for (name, want) in cases {
            let shown: Vec<_> = [0, 100_000, 250_000, 500_000, 750_000, 1_000_000]
                .map(|v| format!("get_engine_par_disp_ext($ENGINE_PAR_{name}, {v}, -1, -1, -1)"))
                .into();
            let source = format!(
                "on init\n declare @t\n @t := {}\nend on\non note\n message(@t)\nend on",
                shown.join(" & \"|\" & ")
            );
            let mut e = engine(&store, Vec::new(), &source);
            level(&mut e, &[on(60)]);
            assert_eq!(e.last_message(), want, "{name}");
        }
    }
    /// Every `get_engine_par_disp` text row in the optional
    /// `engine-par-disp.tsv` fixture table (rows: name, value, text), verified
    /// against KONTRA at the same values.
    ///
    /// Set `KONTRA_MEASURED_FIXTURES_DIR` to run against external fixtures.
    #[test]
    fn every_measured_engine_par_text_reads_as_kontakt_shows_it() {
        let path = std::env::var_os("KONTRA_MEASURED_FIXTURES_DIR")
            .map(std::path::PathBuf::from)
            .and_then(|dir| {
                let flat = dir.join("engine-par-disp.tsv");
                if flat.is_file() {
                    Some(flat)
                } else {
                    let nested = dir.join("kontakt-bindings").join("engine-par-disp.tsv");
                    nested.is_file().then_some(nested)
                }
            })
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../..")
                    .join("docs")
                    .join("re")
                    .join("kontakt-bindings")
                    .join("engine-par-disp.tsv")
            });
        // anti-slop:allow-silent-return optional local measured fixture table (absent in public mirror)
        let Ok(table) = std::fs::read_to_string(&path) else {
            return;
        };
        let mut by_name: Vec<(&str, Vec<&str>, Vec<&str>)> = Vec::new();
        for line in table.lines().filter(|l| !l.starts_with('#')) {
            let mut cells = line.splitn(3, '\t');
            let (Some(name), Some(x), Some(text)) = (cells.next(), cells.next(), cells.next())
            else {
                panic!("bad row {line:?}");
            };
            match by_name.last_mut() {
                Some((n, xs, texts)) if *n == name => {
                    xs.push(x);
                    texts.push(text);
                }
                _ => by_name.push((name, vec![x], vec![text])),
            }
        }
        // Names measured but not shown yet: the table's `# pending` line.
        let pending: Vec<&str> = (table.lines())
            .find_map(|l| l.strip_prefix("# pending:"))
            .map_or(Vec::new(), |l| l.split_whitespace().collect());
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut wrong = Vec::new();
        let mut now_right = Vec::new();
        for (name, xs, want) in &by_name {
            // Twenty points a script: a KSP string holds only so many texts.
            let shown: String = (xs.chunks(20))
                .map(|xs| {
                    let reads: String = (xs.iter())
                    .map(|x| {
                        format!(
                            " @t := @t & get_engine_par_disp_ext({name}, {x}, -1, -1, -1) & \"|\"\n"
                        )
                    })
                    .collect();
                    let source = format!(
                        "on init\n declare @t\n{reads}end on\non note\n message(@t)\nend on"
                    );
                    let mut e = engine(&store, Vec::new(), &source);
                    level(&mut e, &[on(60)]);
                    e.last_message().to_owned()
                })
                .collect();
            let want = want.iter().map(|t| format!("{t}|")).collect::<String>();
            let right = shown == want;
            if pending.contains(name) {
                if right {
                    now_right.push(*name);
                }
            } else if !right {
                wrong.push(format!("{name}\n  kontakt {want}\n  kontra  {shown}"));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of {}:\n{}",
            wrong.len(),
            by_name.len(),
            wrong.join("\n")
        );
        assert!(
            now_right.is_empty(),
            "shown right now, drop from `# pending`: {now_right:?}"
        );
    }
    /// Every filter family's `$ENGINE_PAR_CUTOFF` display dispatches on the slot's
    /// active subtype (saved or switched) across all 10 sweep points (KT-10).
    #[test]
    fn cutoff_display_dispatches_by_filter_subtype() {
        let pts = [
            0, 50_000, 100_000, 250_000, 333_333, 500_000, 666_667, 750_000, 900_000, 1_000_000,
        ];
        let cases: &[(i32, [&str; 10])] = &[
            (
                100,
                [
                    "  8.2", " 12.4", " 18.9", " 66.4", "133.4", "538.6", "  2.2k", "  4.4k",
                    " 15.4k", " 35.5k",
                ],
            ),
            (
                52,
                [
                    " 26.0", " 36.2", " 50.4", "136.6", "237.6", "718.9", "  2.2k", "  3.8k",
                    " 10.2k", " 19.9k",
                ],
            ),
            (
                31,
                [
                    " 26.0", " 36.2", " 50.4", "136.6", "237.6", "718.9", "  2.2k", "  3.8k",
                    " 10.2k", " 19.9k",
                ],
            ),
            (
                70,
                [
                    " 26.0", " 37.2", " 53.4", "157.8", "288.1", "959.7", "  3.2k", "  5.8k",
                    " 17.2k", " 35.5k",
                ],
            ),
            (
                16,
                [
                    " 26.0", " 34.6", " 46.2", "110.0", "178.0", "466.2", "  1.2k", "  2.0k",
                    "  4.7k", "  8.4k",
                ],
            ),
            (
                17,
                [
                    " 26.0", " 34.6", " 46.2", "110.0", "178.0", "466.2", "  1.2k", "  2.0k",
                    "  4.7k", "  8.4k",
                ],
            ),
            (
                19,
                [
                    " 26.0", " 35.8", " 49.3", "128.9", "220.0", "640.5", "  1.9k", "  3.2k",
                    "  8.3k", " 15.8k",
                ],
            ),
            (
                8,
                [
                    " 43.6", " 63.8", " 91.2", "248.3", "422.8", "  1.2k", "  3.3k", "  5.4k",
                    " 12.6k", " 21.8k",
                ],
            ),
            (
                2,
                [
                    " 43.6", " 63.8", " 91.2", "248.3", "422.8", "  1.2k", "  3.3k", "  5.4k",
                    " 12.6k", " 21.8k",
                ],
            ),
            (
                3,
                [
                    " 36.1", " 52.8", " 75.5", "205.7", "350.2", "990.3", "  2.7k", "  4.5k",
                    " 10.5k", " 18.1k",
                ],
            ),
            (
                13,
                [
                    " 0.00", "  5.0", " 10.0", " 25.0", " 33.3", " 50.0", " 66.7", " 75.0",
                    " 90.0", "100.0",
                ],
            ),
            (
                14,
                [
                    " 0.00", "  5.0", " 10.0", " 25.0", " 33.3", " 50.0", " 66.7", " 75.0",
                    " 90.0", "100.0",
                ],
            ),
            (
                15,
                [
                    " 0.00", "  5.0", " 10.0", " 25.0", " 33.3", " 50.0", " 66.7", " 75.0",
                    " 90.0", "100.0",
                ],
            ),
            (
                63,
                [
                    "  2.6", "  4.3", "  7.3", " 34.6", " 82.4", "466.2", "  2.6k", "  6.3k",
                    " 29.8k", " 84.4k",
                ],
            ),
        ];
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        for (i, &(sub, want)) in cases.iter().enumerate() {
            let mut lines = String::from("on init\n  declare @out\n");
            for raw in pts {
                lines.push_str(&format!(
                "  @out := @out & get_engine_par_disp_ext($ENGINE_PAR_CUTOFF, {raw}, -1, {i}, 1) & \"|\"\n"
            ));
            }
            lines.push_str("  message(@out)\nend on\n");
            let mut plan = Plan::new(Vec::new(), 16);
            plan.slot_shapes.subtypes = vec![(kontra_engine::ir::RackAt::Inserts, i as u8, sub)];
            let e = ksp_engine_plan(&store, plan, &lines);
            let expected: String = want.iter().map(|t| format!("{t}|")).collect();
            assert_eq!(e.last_message(), expected, "subtype {sub}");
        }
        // Generic/empty slot (-1, -1, -1) still uses AR LP2 default (538.6 at 500000).
        let script = kontra_ksp::compile(
        "on init\n  message(get_engine_par_disp_ext($ENGINE_PAR_CUTOFF, 500000, -1, -1, -1))\nend on",
        &[],
    )
    .unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(e.last_message(), "538.6");
    }
    /// Each Kontakt identity reaches the intended physical field and can be read
    /// back through the same measured law. The type change exposes the prepared
    /// slot without relying on rendered audio to identify a field.
    #[test]
    fn reverb_controls_write_read_and_keep_missing_target_semantics() {
        use kontra_engine::{Prepared, ir};
        let cases = [
            ("TIME", ir::ReverbPar::Seconds),
            ("SIZE", ir::ReverbPar::Size),
            ("DAMPING", ir::ReverbPar::Damping),
            ("DIFF", ir::ReverbPar::Diffusion),
            ("PREDELAY", ir::ReverbPar::Predelay),
            ("HIGHCUT", ir::ReverbPar::HighCut),
            ("LOWSHELF", ir::ReverbPar::LowShelf),
            ("STEREO", ir::ReverbPar::Stereo),
            ("MOD", ir::ReverbPar::Modulation),
        ];
        for (name, par) in cases {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
            let original = kontra_format_kontakt::reverb(0, [0.5; 9]);
            plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Reverb(
                original.clone(),
            )))];
            let source = format!(
                "on note\n\
            set_engine_par($ENGINE_PAR_RV2_{name}, 250000, -1, 0, $NI_INSERT_BUS)\n\
            message(get_engine_par($ENGINE_PAR_RV2_{name}, -1, 0, $NI_INSERT_BUS))\n\
            set_engine_par($ENGINE_PAR_RV2_TYPE, $NI_REVERB2_TYPE_HALL, -1, 0, $NI_INSERT_BUS)\n\
            end on"
            );
            let mut e = ksp_engine_plan(&store, plan, &source);
            level(&mut e, &[on(60)]);
            let read: i32 = e.last_message().parse().unwrap();
            assert!((read - 250_000).abs() <= 1, "{name}: {read}");
            let mut requests = Vec::new();
            e.drain_requests(|r| requests.push(r));
            let [request] = &requests[..] else {
                panic!("{name}: {requests:?}")
            };
            let Some(ir::EffectKind::Reverb(actual)) =
                request.effect.as_ref().map(|effect| effect.kind.clone())
            else {
                panic!("{name}: {request:?}");
            };
            let expected = kontra_format_kontakt::reverb_laws().get(par).eval(0.25);
            for control in ir::ReverbPar::ALL {
                let want = if control == par {
                    expected
                } else {
                    original.control(control)
                };
                assert_eq!(actual.control(control), want, "{name} changed {control:?}");
            }
            e.install(Prepared::new(request.clone(), None, RATE));
        }

        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = engine(
            &store,
            Vec::new(),
            "on note\n\
        set_engine_par($ENGINE_PAR_RV2_TIME, 250000, -1, 42, $NI_INSERT_BUS)\n\
        message(get_engine_par($ENGINE_PAR_RV2_TIME, -1, 42, $NI_INSERT_BUS))\n\
        end on",
        );
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "0");
        assert_eq!(e.unhandled_actions(), []);
    }
    #[test]
    fn reverb_control_on_non_reverb_remains_unhandled() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Gain(0.75)))];
        let source = "on note\n\
        set_engine_par($ENGINE_PAR_RV2_TIME, 250000, -1, 0, $NI_INSERT_BUS)\n\
        message(get_engine_par($ENGINE_PAR_RV2_TIME, -1, 0, $NI_INSERT_BUS))\n\
        end on";
        let mut e = ksp_engine_plan(&store, plan, source);
        level(&mut e, &[on(60)]);
        let actions = e.unhandled_actions();
        assert!(
            actions
                .iter()
                .any(|(action, _)| *action == kontra_engine::Action::SetEnginePar),
            "{actions:?}"
        );
        assert!(
            actions
                .iter()
                .any(|(action, _)| *action == kontra_engine::Action::GetEnginePar),
            "{actions:?}"
        );
    }
    /// Dolce's empty START groups: an envelope stage written to a group with no
    /// envelope (`find_mod` answers 0 for a miss) is a missing target, answered.
    #[test]
    fn an_envelope_stage_on_a_group_without_one_is_a_missing_target() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (a, b) = (zone(&mut store, 0.5, 0), zone(&mut store, 0.5, 0));
        let mut e = engine(
            &store,
            vec![a],
            "on init
            set_engine_par($ENGINE_PAR_ATTACK, 500000, 0, find_mod(0, \"ENV_AHDSR\"), -1)
            set_engine_par($ENGINE_PAR_SUSTAIN, 1000000, 0, 0, -1)
            message(get_engine_par($ENGINE_PAR_ATTACK, 0, 0, -1) & \"|\" ...
                & get_engine_par_disp($ENGINE_PAR_ATTACK, 0, 0, -1) & \"|\")
        end on",
        );
        assert_eq!(e.unhandled_actions(), vec![]);
        // A missing target reads 0 and shows "".
        assert_eq!(e.last_message(), "0||");
        // The dropped writes leave the group's envelope as it was.
        let mut plain = engine(&store, vec![b], "on init\nend on");
        assert_eq!(level(&mut e, &[on(60)]), level(&mut plain, &[on(60)]));
    }
    /// Conflux: a route the engine does not carry (a wavetable target) keeps
    /// the depth it was saved with; a script reads it, shows it and moves it.
    #[test]
    fn a_route_not_carried_keeps_its_depth_for_the_script() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].routes = vec![ir::Routes {
            slot: 53,
            name: "CC1".into(),
            names: vec!["WT_POSITION".into()],
            depths: vec![-1.0],
        }];
        let e = ksp_engine_plan(&store, plan, "on init
            declare $before
            $before := get_engine_par($ENGINE_PAR_MOD_TARGET_MP_INTENSITY, 0, 53, -1)
            set_engine_par($ENGINE_PAR_MOD_TARGET_MP_INTENSITY, 1000000, 0, 53, -1)
            message($before & \" \" & get_engine_par($ENGINE_PAR_MOD_TARGET_MP_INTENSITY, 0, 53, -1) ...
                & \" \" & get_engine_par_disp($ENGINE_PAR_MOD_TARGET_MP_INTENSITY, 0, 53, -1))
        end on");
        assert_eq!(e.unhandled_actions(), vec![]);
        let message = e.last_message();
        assert!(message.starts_with("0 1000000 "), "{message}");
    }
    /// Morphology finds its wavetables' zones by name and reads their group;
    /// Conflux reads which effect each instrument insert slot holds. Values as
    /// Kontakt 8.13.1 answered them (find_zone is exact; a missing zone reads
    /// -1; ANALOG's Jump slot reads 31 and an empty one 0).
    #[test]
    fn a_script_finds_zones_and_reads_their_slots_types() {
        use kontra_engine::{SavedZoneDesc, ir};
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.push_saved_zone(
            SavedZoneDesc {
                id: 3494,
                group: 932,
                keys: 24..=108,
                velocities: 1..=127,
                root: 36,
                start: 0,
                end: 204_800,
                start_mod: 204_800,
                sample_rate: 44_100,
                volume_db: 0.0,
                pan: 0.0,
                tune_semitones: 0.0,
                key_fade: (0, 0),
                velocity_fade: (0, 0),
                sample_idx: None,
                custom_name: Some("Warmth"),
                loops: &[],
            },
            None,
        );
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Gain(1.0))), None];
        plan.slot_shapes.saved_types = vec![(ir::RackAt::Inserts, 0, 31)];
        plan.slot_shapes.types = vec![ir::SlotType {
            id: 0,
            subtype: false,
            reads: 0,
            kind: 0,
            effect: None,
            laws: Vec::new().into(),
            model: None,
        }];
        let e = ksp_engine_plan(
            &store,
            plan,
            "on init
            declare ui_waveform $wave(6, 6)
            declare $z
            $z := find_zone(\"Warmth\")
            attach_zone($wave, $z, 0)
            message($z & \" \" & find_zone(\"warmth\") ...
                & \" \" & get_zone_par($z, $ZONE_PAR_GROUP) ...
                & \" \" & get_zone_par($z, $ZONE_PAR_ROOT_KEY) ...
                & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_END) ...
                & \" \" & get_zone_par(1, $ZONE_PAR_GROUP) ...
                & \" \" & get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) ...
                & \" \" & get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 1, 1))
        end on",
        );
        assert_eq!(e.unhandled_actions(), vec![]);
        assert_eq!(e.last_message(), "3494 -1 932 36 204800 -1 31 0");
    }
    /// A module KONTRA has no processor for keeps the values it was saved with
    /// and those a script sets (Replika's saturation): they
    /// read back, and on a slot holding another type the control names nothing
    /// and reads 0.
    #[test]
    fn an_uncarried_modules_controls_hold_what_a_script_sets() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let pass = Some(super::support::fx(ir::EffectKind::Gain(1.0)));
        plan.inserts = vec![pass.clone(), pass];
        // Slot 0 holds AET Filter (25), slot 1 a Jump (31).
        plan.slot_shapes.saved_types =
            vec![(ir::RackAt::Inserts, 0, 25), (ir::RackAt::Inserts, 1, 31)];
        // What the instrument saved there (the translator's held seeds).
        let link = ir::held_key("$ENGINE_PAR_EXP_FILTER_MORPH");
        plan.slot_shapes.held = vec![(ir::RackAt::Inserts, 0, link, 1)];
        let script = kontra_ksp::compile(
            "on init
            declare $saved
            $saved := get_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, -1, 0, 1)
            set_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, 2, -1, 0, 1)
            set_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, 1, -1, 1, 1)
            message($saved & \" \" & get_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, -1, 0, 1) ...
                & \" \" & get_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, -1, 1, 1))
        end on",
            &[],
        )
        .unwrap();
        let mut sp = kontra_host::script::plan(&script, &[], &[]);
        let idx = script
            .symbols
            .iter()
            .position(|s| s.as_ref() == "$ENGINE_PAR_EXP_FILTER_MORPH")
            .unwrap();
        sp.module_pars.by_id[idx] = Some(kontra_engine::EnginePar::Opaque(link));
        plan.scripts = vec![sp];
        let e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(e.unhandled_actions(), vec![]);
        assert_eq!(e.last_message(), "1 2 0");
    }
    /// A module a script loads answers reads at once with Kontakt's fresh
    /// values (a held control: AET Filter's EXP_FILTER_MORPH, as a fresh unit holds it).
    #[test]
    fn a_loaded_module_reads_its_fresh_values() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let unit = |kind| ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        plan.inserts = vec![Some(unit(ir::EffectKind::Gain(1.0)))];
        plan.slot_shapes.types = vec![ir::SlotType {
            id: 25,
            subtype: false,
            reads: 0,
            kind: 25,
            effect: Some(unit(ir::EffectKind::Stereo {
                width: 0.5,
                pan: 0.0,
            })),
            laws: Vec::new().into(),
            model: None,
        }];
        let mode = ir::held_key("$ENGINE_PAR_EXP_FILTER_MORPH");
        plan.slot_shapes.fresh = vec![(25, mode, 1), (40, mode, 2)];
        let script = kontra_ksp::compile(
            "on init
            set_engine_par($ENGINE_PAR_EFFECT_TYPE, 25, -1, 0, 1)
            message(get_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, -1, 0, 1))
        end on",
            &[],
        )
        .unwrap();
        let mut sp = kontra_host::script::plan(&script, &[], &[]);
        let idx = script
            .symbols
            .iter()
            .position(|s| s.as_ref() == "$ENGINE_PAR_EXP_FILTER_MORPH")
            .unwrap();
        sp.module_pars.by_id[idx] = Some(kontra_engine::EnginePar::Opaque(mode));
        plan.scripts = vec![sp];
        let e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(e.last_message(), "1");
    }
    /// Knobs that interact compose in any order: each move rebuilds the slot
    /// from all its knobs (saved input 0.4 and make-up 0.8; the input also
    /// drives the make-up), and each reads back as set.
    #[test]
    fn interacting_knobs_rebuild_the_slot_in_any_order() {
        use kontra_engine::ir;
        fn build(p: &[f32]) -> Option<ir::EffectKind> {
            let (input, makeup) = (*p.first()?, *p.get(1)?);
            Some(ir::EffectKind::Compressor(ir::Compressor {
                threshold_db: -50.0 * input,
                ratio: 4.0,
                knee_db: 0.0,
                attack_ms: 10.0,
                release_ms: 100.0,
                makeup_db: 50.0 * makeup - 40.0 + 50.0 * input - 10.0,
                makeup_slope: 0.0,
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                mix: 1.0,
                detector: ir::Detector::Output,
                sidechain_hz: None,
                sidechain_bus: None,
            }))
        }
        struct Model;
        impl ir::EffectModel for Model {
            fn build(&self, p: &[f32]) -> Option<ir::EffectKind> {
                build(p)
            }
        }
        static MODEL: Model = Model;
        let model_id = ir::register_test_model(&MODEL).unwrap();
        let run = |first: &str, second: &str| {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
            let kind = build(&[0.4, 0.8]).unwrap();
            plan.groups[0].inserts = vec![Some(ir::Effect {
                kind,
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })];
            plan.slot_models = vec![(
                ir::RackAt::Group(0),
                0,
                ir::KnobModel {
                    id: model_id,
                    knobs: [ir::SlotKnob::Input, ir::SlotKnob::Makeup].into(),
                    saved: [0.4, 0.8].into(),
                },
            )];
            let e = ksp_engine_plan(
                &store,
                plan,
                &format!(
                    "on init
                    set_engine_par($ENGINE_PAR_FCOMP_{first}, 0, 0, -1)
                    set_engine_par($ENGINE_PAR_FCOMP_{second}, 0, 0, -1)
                    message(get_engine_par($ENGINE_PAR_FCOMP_INPUT, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_FCOMP_MAKEUP, 0, 0, -1))
                end on"
                ),
            );
            let sounds = e.group_sounds();
            let effect = sounds[0].1[0].as_ref().map(|e| e.kind.clone());
            (e.last_message().to_owned(), effect)
        };
        let want = build(&[0.8, 0.6]);
        let a = run("INPUT, 800000", "MAKEUP, 600000");
        let b = run("MAKEUP, 600000", "INPUT, 800000");
        assert_eq!(a, ("800000 600000".to_owned(), want));
        assert_eq!(b, a);
    }
    /// A recalled project's type loaded into an empty slot before the engine is
    /// built (Rack::load_built → Plan::load_type) starts at its model's saved
    /// knobs: scripts read and move them as in a slot that held it all along.
    #[test]
    fn a_restored_type_in_an_empty_slot_reads_and_moves_its_modelled_knobs() {
        use kontra_engine::ir;
        fn build(p: &[f32]) -> Option<ir::EffectKind> {
            let (input, makeup) = (*p.first()?, *p.get(1)?);
            Some(ir::EffectKind::Compressor(ir::Compressor {
                threshold_db: -50.0 * input,
                ratio: 4.0,
                knee_db: 0.0,
                attack_ms: 10.0,
                release_ms: 100.0,
                makeup_db: 50.0 * makeup - 40.0,
                makeup_slope: 0.0,
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                mix: 1.0,
                detector: ir::Detector::Output,
                sidechain_hz: None,
                sidechain_bus: None,
            }))
        }
        struct Model;
        impl ir::EffectModel for Model {
            fn build(&self, p: &[f32]) -> Option<ir::EffectKind> {
                build(p)
            }
        }
        static MODEL: Model = Model;
        let model_id = ir::register_test_model(&MODEL).unwrap();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].inserts = vec![None];
        let model = ir::KnobModel {
            id: model_id,
            knobs: [ir::SlotKnob::Input, ir::SlotKnob::Makeup].into(),
            saved: [0.4, 0.8].into(),
        };
        let effect = build(&model.saved).map(|kind| ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        plan.slot_shapes.types = vec![ir::SlotType {
            id: 30,
            subtype: false,
            reads: 300,
            kind: 30,
            effect,
            laws: Vec::new().into(),
            model: Some(model),
        }];
        assert!(plan.load_type(ir::RackAt::Group(0), 0, 0));
        let e = ksp_engine_plan(&store, plan, "on init
            declare @was
            @was := get_engine_par($ENGINE_PAR_FCOMP_INPUT, 0, 0, -1)
            set_engine_par($ENGINE_PAR_FCOMP_INPUT, 600000, 0, 0, -1)
            message(@was & \" \" & get_engine_par($ENGINE_PAR_FCOMP_INPUT, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_FCOMP_MAKEUP, 0, 0, -1))
        end on");
        assert_eq!(e.last_message(), "400000 600000 800000");
        let sounds = e.group_sounds();
        assert_eq!(
            sounds[0].1[0].as_ref().map(|e| e.kind.clone()),
            build(&[0.6, 0.8])
        );
    }
    /// A Solid G-EQ's bell switch reads any value but 0 back as 1 and shows no
    /// text; its gains show ±20 dB.
    #[test]
    fn a_bell_switch_reads_one_and_shows_nothing() {
        use kontra_engine::ir;
        fn build(p: &[f32]) -> Option<ir::EffectKind> {
            let gain_db = 40.0 * p.first()? - 20.0;
            let shape = if *p.get(1)? > 0.5 {
                ir::Shape::Peak
            } else {
                ir::Shape::LowShelf
            };
            let band = ir::Bell {
                shape,
                hz: 100.0,
                q: 0.7,
                gain_db,
            };
            Some(ir::EffectKind::Eq([
                band,
                ir::Bell::FLAT,
                ir::Bell::FLAT,
                ir::Bell::FLAT,
            ]))
        }
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].inserts = vec![Some(super::support::fx(build(&[0.5, 0.0]).unwrap()))];
        struct Model;
        impl ir::EffectModel for Model {
            fn build(&self, p: &[f32]) -> Option<ir::EffectKind> {
                build(p)
            }
        }
        static MODEL: Model = Model;
        let model_id = ir::register_test_model(&MODEL).unwrap();
        let model = ir::KnobModel {
            id: model_id,
            knobs: [ir::SlotKnob::BandGain(0), ir::SlotKnob::BandBell(0)].into(),
            saved: [0.5, 0.0].into(),
        };
        plan.slot_models = vec![(ir::RackAt::Group(0), 0, model)];
        plan.slot_shapes.saved_types = vec![(ir::RackAt::Group(0), 0, 28)];
        let e = ksp_engine_plan(&store, plan, "on init
            set_engine_par($ENGINE_PAR_SEQ_LF_BELL, 2, 0, 0, -1)
            set_engine_par($ENGINE_PAR_SEQ_LF_GAIN, 250000, 0, 0, -1)
            message(get_engine_par($ENGINE_PAR_SEQ_LF_BELL, 0, 0, -1) & \"[\" & get_engine_par_disp($ENGINE_PAR_SEQ_LF_BELL, 0, 0, -1) & \"]\" & get_engine_par_disp($ENGINE_PAR_SEQ_LF_GAIN, 0, 0, -1))
        end on");
        assert_eq!(e.last_message(), "1[]-10.0");
        assert!(e.unhandled_actions().is_empty());
        let sounds = e.group_sounds();
        let eq = sounds[0].1[0].as_ref().map(|e| e.kind.clone());
        assert_eq!(eq, build(&[0.25, 1.0]));
    }
    /// AO's amplitude attack knob: `modulations["DAHDSR 1"]:setParameter(
    /// "AttackTime", v)` reaches the group's envelope for the next note.
    #[test]
    fn a_scripts_attack_time_reaches_the_next_notes_envelope() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.25, 0);
        z.keys = 0..=127;
        let plan = Plan::new(vec![z], 16);
        let tree = "return {params={},db=0,pan=0,auxs={},layers={{params={},
        modulations={{params={Name='DAHDSR 1',AttackTime='0'},env={'DAHDSR',{0,-1}}}}}}}";
        let source = "function onNote(e)
            if e.note == 62 then
                Program.layers[1].modulations['DAHDSR 1']:setParameter('AttackTime', 1)
            end
            postEvent(e)
        end";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let compiled = kontra_lua::compile(source, &modules, &[]).unwrap();
        let mut plan = plan;
        plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let gate = level(&mut e, &[on(60)]);
        assert!((gate - 0.25).abs() < 1e-3, "no attack: {gate}");
        level(&mut e, &[off(60)]);
        level(&mut e, &[]);
        // A 1 s attack: 4096 frames in, under a tenth of the way.
        let rising = level(&mut e, &[on(62)]);
        assert!(rising > 0.0 && rising < 0.025, "1 s attack at {rising}");
        assert_eq!(e.stats().actions_unhandled, 0);
    }
    #[test]
    fn live_set_engine_par_updates_active_voice_envelope() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 1.0, 0)], 16);
        plan.groups[0].mods = vec![ir::Mod {
            name: "ENV_AHDSR".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::AMP_ENVELOPE,
        }];
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on controller
            if ($CC_NUM = 1)
                set_engine_par($ENGINE_PAR_SUSTAIN, 500000, 0, 0, -1)
            end if
        end on",
        );
        let before = level(&mut e, &[on(60)]);
        assert!((before - 1.0).abs() < 1e-3, "{before}");
        // Lower sustain to 0.5 (gain = 0.5^3 = 0.125) while note is held.
        let after = level(&mut e, &[cc(1, 127)]);
        assert!(
            (after - 0.125).abs() < 1e-3,
            "live sustain update should reach active voice: {after}"
        );
    }
    /// `$ENGINE_PAR_TRACKING` off plays every key at the root's rate; on, an
    /// octave up plays twice as fast. The sample is a ramp, so the level a
    /// block ends on is how far the voice read.
    #[test]
    fn tracking_set_by_a_script_moves_the_pitch_a_key_plays() {
        let frames = 96_000u32;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let bytes = (0..frames)
            .flat_map(|i| (i as f32 / frames as f32).to_le_bytes())
            .collect();
        let key = BlobKey {
            file: "ramp".into(),
            offset: 0,
            fmt: FMT,
        };
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(FMT, bytes)),
                u64::from(frames),
                std::slice::from_ref(&(0..u64::from(frames))),
            )
            .unwrap();
        let region = Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: u64::from(frames),
            loops: Default::default(),
            reverse: false,
        };
        let root = 60;
        let read = |tracking: i32| {
            let z = Zone::new(region.clone(), root, RATE);
            let src = format!(
                "on init\n set_engine_par($ENGINE_PAR_TRACKING, {tracking}, 0, -1, -1)\nend on"
            );
            let mut e = engine(&store, vec![z], &src);
            level(&mut e, &[on(root + 12)])
        };
        let (off, on) = (read(0), read(1));
        assert!(off > 0.0, "the voice plays");
        assert!(
            (on / off - 2.0).abs() < 0.05,
            "octave up reads {on}, root rate {off}"
        );
    }
    /// A script's `ENVF_*` sets move the group's envelope follower live: more
    /// gain boost ducks a follower-driven volume deeper, a longer attack ducks
    /// the onset less, and each reads back the value it was set to.
    #[test]
    fn a_scripts_envelope_follower_sets_move_what_the_follower_ducks() {
        use kontra_engine::ir;
        let run = |sets: &str| {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
            let g = &mut plan.groups[0];
            g.mods.clear();
            g.followers = vec![ir::EnvelopeFollower {
                attack_ms: 5.0,
                release_ms: 40.0,
                adaption_ms: 0.0,
                gain_db: 0.0,
            }];
            g.mods.push(ir::Mod {
                name: "ENVF".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::EnvelopeFollower(0),
                    ir::ParamAddr::Volume,
                    -0.8,
                )
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            });
            let mut e = ksp_engine_plan(&store, plan, &format!("on init\n{sets}\nend on"));
            let msg = e.last_message().to_string();
            let mut out = vec![[0.0f32; 2]; 9_600];
            e.process(&mut out, &[on(60)]);
            let mean = |r: std::ops::Range<usize>| {
                let n = r.len() as f32;
                out[r].iter().map(|f| f[0].abs()).sum::<f32>() / n
            };
            (mean(240..960), mean(4_800..9_600), msg)
        };
        let set = |par: &str, x: i32| {
            format!(
                "set_engine_par($ENGINE_PAR_ENVF_{par}, {x}, 0, 0, -1)\n\
             message(get_engine_par($ENGINE_PAR_ENVF_{par}, 0, 0, -1))"
            )
        };
        let (_, flat, _) = run(&set("GAIN_BOOST", 0));
        let (_, boosted, read) = run(&set("GAIN_BOOST", 1_000_000));
        assert_eq!(read, "1000000");
        assert!(
            boosted < flat,
            "24 dB boost ducks deeper: {boosted} vs {flat}"
        );
        let (fast_onset, fast_steady, _) = run(&set("ATTACK", 0));
        let (slow_onset, slow_steady, read) = run(&set("ATTACK", 1_000_000));
        assert!(
            (read.parse::<i32>().unwrap() - 1_000_000).abs() <= 1,
            "{read}"
        );
        assert!(
            slow_onset > fast_onset,
            "a 2.5 s attack ducks the onset less: {slow_onset} vs {fast_onset}"
        );
        assert!(slow_steady > fast_steady, "and is still rising at 200 ms");
        let (_, _, read) = run(&set("RELEASE", 500_000));
        assert!(
            (read.parse::<i32>().unwrap() - 500_000).abs() <= 1,
            "{read}"
        );
    }

    /// A group's `$ENGINE_PAR_OUTPUT_CHANNEL` (1..15) routes voices directly to
    /// that stereo output stem whether set in `on init` or live in `on note`.
    #[test]
    fn script_routes_group_to_output_stem_at_init_and_live() {
        let cases = [
            (
                "on_init",
                "on init
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 1, 0, -1, -1)
                message(get_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 0, -1, -1))
            end on",
                Some("1"),
            ),
            (
                "on_note",
                "on note
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 1, 0, -1, -1)
            end on",
                None,
            ),
        ];
        for (label, source, want_msg) in cases {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let z = zone(&mut store, 0.5, 0);
            let script = kontra_ksp::compile(source, &[]).unwrap();
            let mut plan = Plan::new(vec![z], 16);
            plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
            let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
            if let Some(msg) = want_msg {
                assert_eq!(e.last_message(), msg, "{label}");
                assert_eq!(e.output_count(), 16, "{label}");
            }
            let mut bufs = vec![vec![[0.0_f32; 2]; 4096]; 2];
            let mut outs: Vec<&mut [[f32; 2]]> = bufs.iter_mut().map(Vec::as_mut_slice).collect();
            e.process_multi(&mut outs, &[on(60)]);
            let last: Vec<f32> = bufs.iter().map(|b| b.last().unwrap()[0]).collect();
            assert!(last[0].abs() < 1e-6, "{label}: main silent: {last:?}");
            assert!((last[1] - 0.5).abs() < 1e-3, "{label}: stem 1: {last:?}");
        }
    }
}
