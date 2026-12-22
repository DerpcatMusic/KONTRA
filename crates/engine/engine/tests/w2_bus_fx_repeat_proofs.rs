//! Wave 2 engine behavioral proofs for:
//! - `KT-22` `Bus::DIRECT_MAIN` (stem 0 bypassing Instrument Insert, Send, Main, and Output fader)
//!   and runtime `$ENGINE_PAR_OUTPUT_CHANNEL` bus rerouting (`on ui_control` / `on controller`).
//! - `#1378` Runtime `fx_types::load_type` on `RackAt::Inserts`, `RackAt::Bus`, and `RackAt::Group(_)`
//!   with synchronous immediate next-line `set_engine_par` parameter retention across `install()`,
//!   while keeping the old live DSP running until `install()` completes.
//! - `#1379` `repeat_cuts` rapid same-key retriggering fading cleanly without falsely inflating
//!   `stats.voices_stolen` or re-cutting already-fading voices.

#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_engine::{
    Callbacks, Controls, Engine, EnginePar, EnginePars, Event, HostNote, HostPattern, Plan,
    Prepared, Region, SampleTime, ScriptPlan, Timed, Zone, ir,
};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;

fn dc_zone(store: &mut Store, name: &str, amp: f32, frames: u64) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 2,
    };
    let mut bytes = Vec::with_capacity(frames as usize * 8);
    for _ in 0..frames {
        bytes.extend(amp.to_le_bytes());
        bytes.extend(amp.to_le_bytes());
    }
    let sample = store
        .load(
            &BlobKey {
                file: name.into(),
                offset: 0,
                fmt,
            },
            Arc::new(MemSource::new(fmt, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load dc sample");
    let mut z = Zone::new(
        Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        },
        60,
        RATE,
    );
    z.keys = 0..=127;
    z
}

fn compile_min_ksp(src: &str, pars: &[(&str, ir::Drives)]) -> ScriptPlan {
    let script = kontra_ksp::compile(src, &[]).expect("compile KSP");
    let entry = |kind| script.callback(kind, None);
    let mut cells = vec![None; script.variables.len()];
    for c in &script.controls {
        let base = match script.variables.get(c.variable as usize).map(|v| v.cells) {
            Some(Cells::Int { base, .. } | Cells::Real { base, .. }) => Some(base),
            _ => None,
        };
        if let Some(slot) = cells.get_mut(c.variable as usize) {
            *slot = base;
        }
    }
    let value_par = script
        .symbols
        .iter()
        .position(|s| s.eq_ignore_ascii_case("$CONTROL_PAR_VALUE"))
        .map_or(0, |i| SYMBOL_BASE + i as i32);
    let mut knobs: Vec<(ir::KnobTarget, ir::Law)> = Vec::new();
    let by_id: Box<[Option<EnginePar>]> = script
        .symbols
        .iter()
        .map(|sym| {
            let (_, drives) = pars.iter().find(|(n, _)| sym.eq_ignore_ascii_case(n))?;
            match drives {
                ir::Drives::Engine(ep) => Some(*ep),
                ir::Drives::Knob(target, law) => {
                    let idx = u16::try_from(knobs.len()).ok()?;
                    knobs.push((*target, law.clone()));
                    Some(EnginePar::Knob(idx))
                }
            }
        })
        .collect();
    ScriptPlan {
        program: script.program.clone(),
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
        coroutines: 64,
        hears_own_releases: true,
        held_release_ends_children: true,
        controls: Controls {
            first: FIRST_UI_ID,
            value_par,
            cells,
            ..Controls::default()
        },
        module_pars: EnginePars {
            first: SYMBOL_BASE,
            by_id,
            readouts: vec![None; script.symbols.len()].into(),
            owners: vec![None; script.symbols.len()].into(),
            accepts: vec![None; script.symbols.len()].into(),
        },
        view: None,
        links: vec![],
        reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
        reverb_networks: vec![],
        lfo_units: vec![],
        warp_modes: vec![],
        mod_kinds: vec![],
        knobs,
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
    }
}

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
