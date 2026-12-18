#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::f32::consts::TAU;
use std::sync::Arc;

use kontra_behaviour::mir;
use kontra_engine::{
    Callbacks, Controls, Engine, EnginePar, EnginePars, Event, Group, LookPars, Plan, Play, Region,
    SavedZoneDesc, ScriptPlan, Timed, Zone,
};
use kontra_events::HostNote;
use kontra_ir::{self as ir, Filter, Pass, held_key};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, LoadRequest, MemSource, SampleFmt, Store, StoreConfig};
use kontra_time::SampleTime;
use kontra_voice::{Inharmonic, ModOsc, PERIOD, Quality, Read, SIZE, Table, Warp};

const RATE: u32 = 48_000;

fn make_sample(
    store: &mut Store,
    tag: &str,
    frames: usize,
    f: impl Fn(usize) -> f32,
) -> Arc<kontra_stream::Sample> {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let mut bytes = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        bytes.extend_from_slice(&f(i).to_le_bytes());
    }
    store
        .load_many_now(vec![LoadRequest {
            key: BlobKey {
                file: tag.into(),
                offset: 0,
                fmt,
            },
            source: Arc::new(MemSource::new(fmt, bytes)),
            frames: frames as u64,
            pin: std::iter::once(0..frames as u64).collect(),
        }])
        .into_iter()
        .next()
        .unwrap()
        .unwrap()
}

fn compile_ksp(src: &str) -> ScriptPlan {
    let script = kontra_ksp::compile(src, &[]).unwrap();
    let entry = |kind| script.callback(kind, None);
    let sym_id = |name: &str| {
        script
            .symbols
            .iter()
            .position(|s| s.eq_ignore_ascii_case(name))
            .map_or(0, |i| SYMBOL_BASE + i as i32)
    };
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
    let by_id: Box<[Option<EnginePar>]> = script
        .symbols
        .iter()
        .map(|sym| {
            let up = sym.to_ascii_uppercase();
            if up.starts_with("$ENGINE_PAR_START_CRITERIA_") {
                Some(EnginePar::GroupHeld {
                    key: held_key(&up),
                    set: ir::HeldSet::Drop,
                })
            } else if up.starts_with("$ENGINE_PAR_") {
                Some(EnginePar::Opaque(held_key(&up)))
            } else {
                None
            }
        })
        .collect();
    let sym_or = |name: &str, fallback: i32| {
        let id = sym_id(name);
        if id == 0 { fallback } else { id }
    };
    let look = LookPars {
        meter: sym_or("$CONTROL_PAR_METER_TYPE", -1001),
        meter_group: sym_or("$CONTROL_PAR_METER_GROUP", -1002),
        meter_generic: sym_or("$CONTROL_PAR_METER_GENERIC", -1003),
        wf_zone: sym_or("$CONTROL_PAR_WF_ZONE", -1004),
        wf_flags: sym_or("$CONTROL_PAR_WF_FLAGS", -1005),
        ..LookPars::default()
    };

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
            ui_control: (0u32..)
                .zip(&script.controls)
                .map(|(n, c)| {
                    (
                        FIRST_UI_ID + c.variable as i32,
                        script.callback(CallbackKind::UiControl, Some(n)),
                    )
                })
                .collect(),
            widget: None,
        },
        coroutines: 64,
        hears_own_releases: true,
        held_release_ends_children: true,
        controls: Controls {
            first: FIRST_UI_ID,
            value_par: sym_id("$CONTROL_PAR_VALUE"),
            cells,
            look,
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
    }
}

fn note_on_ch(at: u64, channel: u8, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        },
    }
}

fn estimate_freq_hz(buf: &[[f32; 2]]) -> f32 {
    let mut crossings = 0usize;
    for w in buf.windows(2) {
        if w[0][0] <= 0.0 && w[1][0] > 0.0 {
            crossings += 1;
        }
    }
    crossings as f32 * RATE as f32 / buf.len().max(1) as f32
}

#[test]
fn detect_sample_drum_and_instrument_types_classify_audio() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let kick_frames: Vec<[f32; 2]> = (0..RATE as usize / 5)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let env = (-t * 24.0).exp();
            let v = env * (TAU * (45.0 + 55.0 * (-t * 30.0).exp()) * t).sin();
            [v; 2]
        })
        .collect();
    let hh_frames: Vec<[f32; 2]> = (0..RATE as usize / 10)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let env = (-t * 45.0).exp();
            let v = env * (TAU * 6800.0 * t).sin();
            [v; 2]
        })
        .collect();
    let flute_frames: Vec<[f32; 2]> = (0..RATE as usize)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let atk = (t / 0.060).min(1.0);
            let v = 0.7 * atk * (TAU * 520.0 * t).sin();
            [v; 2]
        })
        .collect();

    assert_eq!(mir::sample_type(&kick_frames, RATE), Some(mir::SAMPLE_DRUM));
    assert_eq!(mir::drum_type(&kick_frames, RATE), Some(mir::DRUM_KICK));
    assert_eq!(mir::drum_type(&hh_frames, RATE), Some(mir::DRUM_CLOSED_HH));
    assert_eq!(
        mir::sample_type(&flute_frames, RATE),
        Some(mir::SAMPLE_INSTRUMENT)
    );
    assert_eq!(
        mir::instrument_type(&flute_frames, RATE),
        Some(mir::INST_FLUTE)
    );

    let kick_sample = make_sample(&mut store, "mir-kick", kick_frames.len(), |i| {
        kick_frames[i][0]
    });
    let tmp_path = std::env::temp_dir().join(format!("kontra_mir_kick_{}.raw", std::process::id()));
    let mut pcm_bytes = Vec::with_capacity(kick_frames.len() * 2);
    for frame in &kick_frames {
        let s = (frame[0].clamp(-1.0, 1.0) * 32767.0) as i16;
        pcm_bytes.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(&tmp_path, &pcm_bytes).unwrap();
    let ir_sample = ir::Sample {
        name: "mir-kick".to_string(),
        file: tmp_path.clone(),
        offset: 0,
        len: Some(pcm_bytes.len() as u64),
        channels: 1,
        frames: kick_frames.len() as u64,
        rate: RATE,
        keystream: None,
        raw: Some(ir::RawPcm::I16Le),
    };

    let mut zone = Zone::new(
        Region {
            sample: kick_sample,
            start: 0,
            end: kick_frames.len() as u64,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        60,
        RATE,
    );
    zone.id = 0;

    let script = compile_ksp(
        r#"
        on init
            declare $s_type
            declare $d_type
            declare $i_type
            detect_sample_type(0, $s_type)
            detect_drum_type(0, $d_type)
            detect_instrument_type(0, $i_type)
        end on
        "#,
    );
    let mut plan = Plan::new(vec![], 8);
    plan.zones = vec![zone];
    plan.push_saved_zone(
        SavedZoneDesc {
            id: 0,
            group: 0,
            keys: 0..=127,
            velocities: 1..=127,
            root: 60,
            start: 0,
            end: kick_frames.len() as u64,
            start_mod: 0,
            sample_rate: RATE,
            volume_db: 0.0,
            pan: 0.0,
            tune_semitones: 0.0,
            key_fade: (0, 0),
            velocity_fade: (0, 0),
            sample_idx: None,
            custom_name: None,
            loops: &[],
        },
        Some(Arc::new(ir_sample)),
    );
    plan.scripts = vec![script];
    let engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let _ = std::fs::remove_file(&tmp_path);
    assert_eq!(engine.stats().actions_unhandled, 0);
    assert_eq!(engine.script_cell_in(0, 0), Some(1));
    assert_eq!(engine.script_cell_in(0, 1), Some(0));
    assert!(engine.script_cell_in(0, 2).is_some());
}

#[test]
fn mpe_event_pars_and_load_komplete_ui_work_cleanly() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let sine = make_sample(&mut store, "mpe-sine", RATE as usize, |i| {
        0.5 * (TAU * 220.0 * i as f32 / RATE as f32).sin()
    });
    let zone = Zone::new(
        Region {
            sample: sine,
            start: 0,
            end: RATE as u64,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        60,
        RATE,
    );
    let script = compile_ksp(
        r#"
        on init
            declare $got_pitch
            declare $got_press
            declare $got_slide
            load_komplete_ui("custom.qml")
        end on
        on note
            set_event_par($EVENT_ID, $EVENT_PAR_MPE_PITCH, 1200000)
            set_event_par($EVENT_ID, $EVENT_PAR_MPE_PRESSURE, 750000)
            set_event_par($EVENT_ID, $EVENT_PAR_MPE_SLIDE, 300000)
            $got_pitch := get_event_par($EVENT_ID, $EVENT_PAR_MPE_PITCH)
            $got_press := get_event_par($EVENT_ID, $EVENT_PAR_MPE_PRESSURE)
            $got_slide := get_event_par($EVENT_ID, $EVENT_PAR_MPE_SLIDE)
        end on
        "#,
    );
    let mut plan = Plan::new(vec![zone], 8);
    plan.scripts = vec![script];
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 4096];
    engine.process(&mut out, &[note_on_ch(0, 0, 60)]);
    assert_eq!(engine.stats().actions_unhandled, 0);
    assert_eq!(engine.script_cell_in(0, 0), Some(1_200_000));
    assert_eq!(engine.script_cell_in(0, 1), Some(750_000));
    assert_eq!(engine.script_cell_in(0, 2), Some(300_000));
    let hz = estimate_freq_hz(&out[512..]);
    assert!(
        (hz - 440.0).abs() < 25.0,
        "Expected +12st MPE pitch -> ~440 Hz, got {hz} Hz"
    );
}

#[test]
fn ui_level_meter_fx_gr_and_ui_wavetable_live_position() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let loud_dc = make_sample(&mut store, "gr-loud", RATE as usize, |_| 0.9);

    let mut data = Vec::new();
    let mut spans = Vec::new();
    for &len in &SIZE {
        let first = data.len() as u32;
        for i in 0..len {
            let ph = f32::from(i as u16) / len as f32;
            data.push(((TAU * ph).sin() * 24_000.0).round() as i16);
        }
        spans.push((first, len));
    }
    let data: Arc<[i16]> = data.into();
    let spans: Arc<[(u32, u32)]> = spans.into();
    let read = Read {
        position: 0.10,
        phase: 0.0,
        phase_random: 0.0,
        gain: 1.0,
        inharmonic: Inharmonic::OFF,
        modosc: ModOsc::OFF,
        rate: RATE as f32,
        quality: Quality::Medium,
        warps: [Warp::OFF; 2],
    };
    let tbl = Table::new((data, 1.0 / 32_767.0), spans, read).unwrap();

    let mut zone = Zone::new(
        Region {
            sample: loud_dc,
            start: 0,
            end: RATE as u64,
            loops: None,
            mix: None,
            table: Some(Arc::new(tbl)),
            reverse: false,
        },
        60,
        RATE,
    );
    zone.id = 0;

    let script = compile_ksp(
        r#"
        on init
            declare ui_level_meter $gr_meter (0, 100)
            declare ui_wavetable $wt_view
            attach_level_meter(get_ui_id($gr_meter), -1, 0, 1, 1)
            attach_zone($wt_view, 0, 0)
        end on
        "#,
    );

    let mut plan = Plan::new(vec![zone], 8);
    let mut grp = Group::standard();
    grp.wavetable = Some(read);
    grp.lfos = vec![ir::Lfo {
        wave: ir::Wave::Triangle,
        rate: ir::Rate::Hz(4.0),
        clock: ir::Clock::Voice,
        fade_ms: 0.0,
        phase: 0.0,
    }];
    grp.mods = vec![ir::Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(
            ir::Source::Lfo(0),
            ir::ParamAddr::Wavetable(ir::TableValue::Position),
            0.8,
        ),
    }];
    plan.groups = vec![grp];
    plan.inserts = vec![Some(ir::Effect {
        bypass: false,
        output: 1.0,
        dry: 0.0,
        kind: ir::EffectKind::Compressor(ir::Compressor {
            threshold_db: -24.0,
            ratio: 8.0,
            knee_db: 0.0,
            attack_ms: 1.0,
            release_ms: 50.0,
            makeup_db: 0.0,
            makeup_slope: 0.0,
            link: true,
            link_mode: ir::CompLinkMode::StereoMax,
            mix: 1.0,
            sidechain_hz: None,
            sidechain_bus: None,
            detector: ir::Detector::Input,
        }),
    })];
    plan.scripts = vec![script];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 2048];
    engine.process(&mut out, &[note_on_ch(0, 0, 60)]);

    let meter_id = FIRST_UI_ID;
    let wt_id = FIRST_UI_ID + 1;
    let gr_db = engine.fx_gain_reduction_db(-1, 0, 1);
    let meter_val = engine.level_meter_value(0, meter_id);
    assert!(
        gr_db < -1.0,
        "Compressor must report gain reduction, got {gr_db} dB"
    );
    assert!(
        meter_val > 0,
        "Attached FX GR meter must be positive, got {meter_val}"
    );

    let pos_a = engine.ui_wavetable_position(0, wt_id).unwrap();
    let mut advance = vec![[0.0f32; 2]; 4800];
    engine.process(&mut advance, &[]);
    let pos_b = engine.ui_wavetable_position(0, wt_id).unwrap();
    assert!(
        (pos_b - pos_a).abs() > 0.05 && (pos_a - 0.10).abs() > 0.05,
        "Wavetable live playback position should track LFO modulation: a={pos_a}, b={pos_b}"
    );
    let _ = PERIOD;
}

#[test]
fn start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let tone = make_sample(&mut store, "sc-tone", RATE as usize, |_| 0.5);
    let mut z = Zone::new(
        Region {
            sample: tone,
            start: 0,
            end: RATE as u64,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        60,
        RATE,
    );
    z.start = vec![(ir::Join::And, kontra_engine::Atom::Cc(1, 64..=127))];

    let script = compile_ksp(
        r#"
        on init
            declare $r_mode
            declare $r_vg
            declare $r_clink
            declare $r_ctype
            declare $r_hq
            set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, $START_CRITERIA_ON_CONTROLLER, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_NEXT_CRIT, $START_CRITERIA_AND_NEXT, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_CONTROLLER, 1, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_CC_MIN, 64, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_CC_MAX, 127, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_KEY_MIN, 0, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_KEY_MAX, 127, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_CYCLE_CLASS, 0, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_SLICE_IDX, 0, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_ZONE_IDX, -1, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_SEQ_ONLY, 1, 0, 0, -1)

            set_engine_par($ENGINE_PAR_VOICE_GROUP, 0, 0, -1, -1)
            set_engine_par($ENGINE_PAR_COMP_LINK, 1, -1, 0, 1)
            set_engine_par($ENGINE_PAR_COMP_TYPE, $NI_COMP_TYPE_PRO, -1, 0, 1)
            set_engine_par($ENGINE_PAR_FILTER_LADDER_HQ, 1, -1, 1, 1)

            $r_mode := get_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 0, 0, -1)
            $r_vg := get_engine_par($ENGINE_PAR_VOICE_GROUP, 0, -1, -1)
            $r_clink := get_engine_par($ENGINE_PAR_COMP_LINK, -1, 0, 1)
            $r_ctype := get_engine_par($ENGINE_PAR_COMP_TYPE, -1, 0, 1)
            $r_hq := get_engine_par($ENGINE_PAR_FILTER_LADDER_HQ, -1, 1, 1)
        end on
        "#,
    );

    let mut plan = Plan::new(vec![z], 8);
    plan.groups[0].held = vec![(0, held_key("$ENGINE_PAR_START_CRITERIA_MODE"), 2)];
    plan.voice_groups = vec![ir::VoiceGroup {
        voices: 1,
        per_key: None,
        per_note: false,
        exclusive: None,
        prefer_released: false,
        steal: ir::Steal::Oldest,
        release: false,
        fade_ms: 5.0,
        quieter_only: false,
        legato: false,
        returns: false,
    }];
    plan.inserts = vec![
        Some(ir::Effect {
            bypass: false,
            output: 1.0,
            dry: 0.0,
            kind: ir::EffectKind::Compressor(ir::Compressor {
                threshold_db: -12.0,
                ratio: 4.0,
                knee_db: 0.0,
                attack_ms: 5.0,
                release_ms: 50.0,
                makeup_db: 0.0,
                makeup_slope: 0.0,
                link: false,
                link_mode: ir::CompLinkMode::Unlinked,
                mix: 1.0,
                sidechain_hz: None,
                sidechain_bus: None,
                detector: ir::Detector::Input,
            }),
        }),
        Some(ir::Effect {
            bypass: false,
            output: 1.0,
            dry: 0.0,
            kind: ir::EffectKind::Filter(Filter {
                pass: Pass::Low,
                hz: 2000.0,
                stages: 4,
                ladder: None,
                damping: [0.5; 3],
                gain: 1.0,
                octaves: 0.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
        }),
    ];
    plan.scripts = vec![script];

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(engine.stats().actions_unhandled, 0);
    assert_eq!(engine.script_cell_in(0, 0), Some(2));
    assert_eq!(engine.script_cell_in(0, 1), Some(0));
    assert_eq!(engine.script_cell_in(0, 2), Some(1));
    assert_eq!(engine.script_cell_in(0, 3), Some(2));
    assert_eq!(engine.script_cell_in(0, 4), Some(1));

    let mut out = vec![[0.0f32; 2]; 512];
    engine.process(&mut out, &[note_on_ch(0, 0, 60)]);
    assert_eq!(engine.active_voices(), 0);

    engine.set_transport(Play::Running, 0.0, (4, 4));
    let cc1 = Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, 1, 100),
    };
    engine.process(&mut out, &[cc1, note_on_ch(64, 0, 60)]);
    assert_eq!(engine.active_voices(), 1);
}

#[test]
fn multi_script_player_routing_channel_gate_and_sample_offset_waits() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let tone = make_sample(&mut store, "ms-tone", RATE as usize, |_| 0.5);
    let mut zone = Zone::new(
        Region {
            sample: tone,
            start: 0,
            end: RATE as u64,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        62,
        RATE,
    );
    zone.keys = 62..=62;

    let player_a = compile_ksp(
        r#"
        on note
            ignore_event($EVENT_ID)
            wait_ticks(240)
            play_note(62, 100, 0, 0)
        end on
        "#,
    );
    let player_b = compile_ksp(
        r#"
        on init
            declare $seen := 0
        end on
        on note
            inc($seen)
        end on
        "#,
    );

    let mut plan = Plan::new(vec![zone], 8);
    plan.scripts = vec![player_a, player_b];
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    engine.set_script_channel(0, Some(0));
    engine.set_tempo(150.0);

    let mut block = vec![[0.0f32; 2]; 256];
    engine.process(&mut block, &[note_on_ch(0, 1, 60)]);
    assert_eq!(engine.script_cell_in(1, 0), Some(1));
    assert_eq!(engine.active_voices(), 0);

    let mut big = vec![[0.0f32; 2]; 6000];
    engine.process(&mut big, &[note_on_ch(256 + 100, 0, 60)]);
    assert_eq!(engine.script_cell_in(1, 0), Some(2));
    assert!(
        big[4850][0].abs() < 1e-6 && big[4950][0].abs() > 0.1,
        "Sample-offset wait_ticks must fire at exact frame 4900: pre={}, post={}",
        big[4850][0],
        big[4950][0]
    );
}
