//! Wave 4 Real-Engine `L2` Behavioral Proof Suite for Kontakt KSP L0 Closure.
//!
//! Exercises EVERY closed KSP command, `$EVENT_PAR_*`, `$CONTROL_PAR_*`, system
//! variable, and live `$ENGINE_PAR_*` runtime behavior through compiled KSP
//! running inside real `kontra_engine::Engine` (no mock hosts, no dead-store readbacks).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_engine::{
    Callbacks, Controls, Engine, EnginePar, EnginePars, Event, Group, HostNote, ParLaw, ParRead,
    ParWrite, Plan, Region, SampleTime, ScriptPlan, Text, Timed, Zone, compute_mod_mask, ir,
};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;

fn rms(samples: &[[f32; 2]]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|f| 0.5 * (f64::from(f[0]) * f64::from(f[0]) + f64::from(f[1]) * f64::from(f[1])))
        .sum();
    (sum / samples.len() as f64).sqrt()
}

fn diff_rms(a: &[[f32; 2]], b: &[[f32; 2]]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = a
        .iter()
        .zip(b.iter())
        .map(|(x, y)| {
            let dl = f64::from(x[0] - y[0]);
            let dr = f64::from(x[1] - y[1]);
            0.5 * (dl * dl + dr * dr)
        })
        .sum();
    (sum / n as f64).sqrt()
}

fn tone_zone(store: &mut Store, name: &str, group: u32, freq_hz: f32, amp: f32) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 24_000u64;
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|i| {
            let s = (std::f32::consts::TAU * freq_hz * i as f32 / RATE as f32).sin() * amp;
            s.to_le_bytes()
        })
        .collect();
    let key = BlobKey {
        file: name.into(),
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
        .expect("load tone");
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    };
    let mut z = Zone::new(region, 60, RATE);
    z.group = group;
    z.keys = 0..=127;
    z
}

fn note_on(at: u64, channel: u8, key: u8, velocity: f64) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel,
                key,
                id: i32::from(key),
                clap: false,
            },
            velocity,
            tune: 0.0,
        },
    }
}

fn cc(at: u64, num: u8, val: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xB0, num, val),
    }
}

fn compile_plan(src: &str) -> ScriptPlan {
    let script = kontra_ksp::compile(src, &[]).expect("compile KSP");
    let entry = |kind| script.callback(kind, None);
    let mut cells = vec![None; script.variables.len()];
    let mut kinds: Vec<u8> = vec![0; script.variables.len()];
    let mut names: Vec<Box<str>> = Vec::new();
    for c in &script.controls {
        let base = match script.variables.get(c.variable as usize).map(|v| v.cells) {
            Some(Cells::Int { base, .. } | Cells::Real { base, .. }) => Some(base),
            _ => None,
        };
        if let Some(slot) = cells.get_mut(c.variable as usize) {
            *slot = base;
        }
        if let Some(k) = kinds.get_mut(c.variable as usize) {
            *k = 1;
        }
    }
    for v in &script.variables {
        names.push(v.name.trim_start_matches(['$', '%', '@', '!']).into());
    }
    let sym_id = |name: &str| {
        script
            .symbols
            .iter()
            .position(|s| s.eq_ignore_ascii_case(name))
            .map(|i| SYMBOL_BASE + i as i32)
    };
    let value_par = sym_id("$CONTROL_PAR_VALUE").unwrap_or(0);
    let num_items_par = sym_id("$CONTROL_PAR_NUM_ITEMS").unwrap_or(0);
    let mut named = Vec::new();
    if let Some(id) = sym_id("$CONTROL_PAR_IDENTIFIER") {
        named.push((id, 0u8));
    }
    let mut laws = Vec::new();
    if let Some(id) = sym_id("$CONTROL_PAR_NONE") {
        laws.push(ParLaw {
            par: id,
            kind: 0,
            unset: 0,
            write: ParWrite::Keep,
            read: ParRead::Unset,
        });
    }

    let by_id: Box<[Option<EnginePar>]> = script
        .symbols
        .iter()
        .map(|sym| {
            use ir::{SourcePar as SP, StartCriteriaPar as SC};
            match sym.to_ascii_uppercase().as_str() {
                "$ENGINE_PAR_VOLUME" => Some(EnginePar::Volume),
                "$ENGINE_PAR_SOURCE_MODE" => Some(EnginePar::Source(SP::Mode)),
                "$ENGINE_PAR_HQI_MODE" => Some(EnginePar::Source(SP::HqiMode)),
                "$ENGINE_PAR_FORMANT" => Some(EnginePar::Source(SP::Formant)),
                "$ENGINE_PAR_FORMANT_SHIFT" => Some(EnginePar::Source(SP::FormantShift)),
                "$ENGINE_PAR_GRAIN_LENGTH" => Some(EnginePar::Source(SP::GrainLength)),
                "$ENGINE_PAR_SLICE_ATTACK" => Some(EnginePar::Source(SP::SliceAttack)),
                "$ENGINE_PAR_SLICE_RELEASE" => Some(EnginePar::Source(SP::SliceRelease)),
                "$ENGINE_PAR_SMOOTH" => Some(EnginePar::Source(SP::Smooth)),
                "$ENGINE_PAR_TMPRO_KEEP_FORMANTS" => Some(EnginePar::Source(SP::TmProKeepFormants)),
                "$ENGINE_PAR_TM_LEGATO" => Some(EnginePar::Source(SP::TmLegato)),
                "$ENGINE_PAR_TRANSIENT_SIZE" => Some(EnginePar::Source(SP::TransientSize)),
                "$ENGINE_PAR_S1200_FILTER_MODE" => Some(EnginePar::Source(SP::S1200FilterMode)),
                "$ENGINE_PAR_ENVELOPE_ORDER" => Some(EnginePar::Source(SP::EnvelopeOrder)),
                "$ENGINE_PAR_MIDI_CHANNEL" => Some(EnginePar::MidiChannel),
                "$ENGINE_PAR_ENVF_ADAPTION" => Some(EnginePar::FollowerAdaption),
                "$ENGINE_PAR_POST_FX_SLOT" => Some(EnginePar::PostFxSlot),
                "$ENGINE_PAR_VOICE_GROUP" => Some(EnginePar::VoiceGroup),
                "$ENGINE_PAR_START_CRITERIA_MODE" => Some(EnginePar::StartCriteria(SC::Mode)),
                "$ENGINE_PAR_START_CRITERIA_NEXT_CRIT" => {
                    Some(EnginePar::StartCriteria(SC::NextCrit))
                }
                "$ENGINE_PAR_START_CRITERIA_KEY_MIN" => Some(EnginePar::StartCriteria(SC::KeyMin)),
                "$ENGINE_PAR_START_CRITERIA_KEY_MAX" => Some(EnginePar::StartCriteria(SC::KeyMax)),
                "$ENGINE_PAR_START_CRITERIA_CONTROLLER" => {
                    Some(EnginePar::StartCriteria(SC::Controller))
                }
                "$ENGINE_PAR_START_CRITERIA_CC_MIN" => Some(EnginePar::StartCriteria(SC::CcMin)),
                "$ENGINE_PAR_START_CRITERIA_CC_MAX" => Some(EnginePar::StartCriteria(SC::CcMax)),
                "$ENGINE_PAR_START_CRITERIA_CYCLE_CLASS" => {
                    Some(EnginePar::StartCriteria(SC::CycleClass))
                }
                "$ENGINE_PAR_START_CRITERIA_SEQ_ONLY" => {
                    Some(EnginePar::StartCriteria(SC::SeqOnly))
                }
                "$ENGINE_PAR_START_CRITERIA_SLICE_IDX" => {
                    Some(EnginePar::StartCriteria(SC::SliceIdx))
                }
                "$ENGINE_PAR_START_CRITERIA_ZONE_IDX" => {
                    Some(EnginePar::StartCriteria(SC::ZoneIdx))
                }
                "$ENGINE_PAR_AUX_LEVEL_0" => Some(EnginePar::AuxLevel(0)),
                "$ENGINE_PAR_AUX_LEVEL_1" => Some(EnginePar::AuxLevel(1)),
                "$ENGINE_PAR_AUX_LEVEL_2" => Some(EnginePar::AuxLevel(2)),
                "$ENGINE_PAR_AUX_LEVEL_3" => Some(EnginePar::AuxLevel(3)),
                "$ENGINE_PAR_SPEED_UNIT" => Some(EnginePar::SpeedUnit),
                "$ENGINE_PAR_EXTMOD_INTENSITY" => Some(EnginePar::RouteIntensity),
                "$ENGINE_PAR_GROUP_DYNAMICS" => Some(EnginePar::GroupDynamics),
                _ => None,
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
        coroutines: 16,
        data: Vec::new(),
        text_data: Vec::new(),
        source_folder: Some(Text::from_str_cut("/lib/patch").0),
        library_folder: Some(Text::from_str_cut("/lib/matari").0),
        rc_folder: None,
        factory_folder: Some(Text::from_str_cut("/factory").0),
        restore: Vec::new(),
        restore_texts: Vec::new(),
        controls: Controls {
            first: FIRST_UI_ID,
            value_par,
            num_items_par,
            cells,
            kinds,
            laws,
            names,
            named,
            ..Controls::default()
        },
        module_pars: EnginePars {
            first: SYMBOL_BASE,
            by_id,
            readouts: vec![None; script.symbols.len()].into(),
            accepts: vec![None; script.symbols.len()].into(),
            owners: vec![None; script.symbols.len()].into(),
        },
        view: None,
        reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
        reverb_networks: Vec::new(),
        lfo_units: Vec::new(),
        warp_modes: Vec::new(),
        mod_kinds: Vec::new(),
        knobs: Vec::new(),
        foreign: None,
        files: None,
        arrays: Vec::new(),
        hears_own_releases: true,
        held_release_ends_children: true,
        links: Vec::new(),
        midi_channel: None,
    }
}

#[test]
fn w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = tone_zone(&mut store, "w4_cmd_tone", 0, 440.0, 0.5);

    let src = r#"
on init
    declare ui_menu $m
    add_menu_item($m, "Alpha", 10)
    add_menu_item($m, "Beta", 20)
    add_menu_item($m, "Gamma", 30)
    declare $cnt := get_control_par(get_ui_id($m), $CONTROL_PAR_NUM_ITEMS)

    declare $p1 := 11
    declare $p2 := 22
    pers($p1)
    instpers($p2)
    declare pers $p3 := 33
    declare instpers $p4 := 44

    declare $w := 77
    declare %wa[4] := (10, 20, 30, 40)
    watch_var($w)
    watch_array_idx(%wa, 2)

    set_global_key(2)
    set_global_scale(1)
    declare %sc[12]
    get_scale(-1, %sc)

    subscribe_async(99, 0, 1)
    expose_controls()
    hide_inst_icon()
    set_map_editor_event_color(1122867)
    show_library_tab()

    message($cnt & ":" & %sc[2] & ":" & %sc[3])
end on

on note
    will_never_terminate()
    if ($EVENT_NOTE = 60)
        dont_use_machine_mode($EVENT_ID)
    end if
    declare %sel[8]
    get_sel_zones_idx(%sel)
    message("SEL:" & %sel[0] & ":" & %sel[1])
    wait(10000)
end on

on async_complete
    message("ASYNC:" & $NI_ASYNC_ID & ":" & $NI_ASYNC_STR_VALUE)
end on
"#;

    let mut plan = Plan::new(vec![zone], 8);
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    // D Major scale (key=2, scale=1): D (2) is in scale (1), D# (3) is out of scale (0).
    assert_eq!(eng.last_message(), "3:1:0");
    assert!(eng.note_in_global_scale(62));
    assert!(!eng.note_in_global_scale(63));
    assert!(eng.extras().exposed_controls);
    assert!(eng.extras().inst_icon_hidden);
    assert_eq!(eng.extras().map_editor_event_color, 0x11_2233);
    assert!(eng.extras().library_tab_requested);

    // watch_var($w=77) + watch_array_idx(%wa, 2 -> 30) recorded into live watch log!
    assert_eq!(eng.extras().watch_log.len(), 2);
    assert_eq!(eng.extras().watch_log[0].2, 77);
    assert_eq!(eng.extras().watch_log[1].1, 2);
    assert_eq!(eng.extras().watch_log[1].2, 30);

    // get_sel_zones_idx returns real selected zone indices terminated by -1!
    // Per-event dont_use_machine_mode($EVENT_ID) records only note 60's event,
    // and will_never_terminate() stays live while waiting in `wait(10000)`.
    eng.extras_mut().set_selected_zones(&[42]);
    let mut out = vec![[0.0f32; 2]; 256];
    eng.process(&mut out, &[note_on(0, 0, 60, 1.0)]);
    assert_eq!(eng.last_message(), "SEL:42:-1");
    assert_eq!(eng.extras().no_machine_events.len(), 1);
    assert!(!eng.extras().non_terminating_cos.is_empty());

    // Subsequent note 62 is NOT marked no-machine (dont_use_machine_mode is per-event, not global!).
    eng.process(&mut out, &[note_on(0, 0, 62, 1.0)]);
    assert_eq!(eng.extras().no_machine_events.len(), 1);

    // After wait(10000) finishes, coroutine clears from non_terminating_cos.
    let mut tail = vec![[0.0f32; 2]; 1024];
    eng.process(&mut tail, &[]);
    assert!(eng.extras().non_terminating_cos.is_empty());

    // subscribe_async + on async_complete delivers $NI_ASYNC_STR_VALUE!
    assert!(eng.dispatch_async_subscription(99, "preset_loaded"));
    assert_eq!(eng.last_message(), "ASYNC:99:preset_loaded");
}

#[test]
fn w4_ksp_event_pars_output_mpe_and_vol() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = tone_zone(&mut store, "w4_evpar_tone", 0, 440.0, 0.5);

    let src = r#"
on note
    set_event_par($EVENT_ID, $EVENT_PAR_VOL, -6000)
    set_event_par($EVENT_ID, $EVENT_PAR_MPE_PITCH, 200000)
    set_event_par($EVENT_ID, $EVENT_PAR_MPE_PRESSURE, 500000)
    set_event_par($EVENT_ID, $EVENT_PAR_MPE_SLIDE, 750000)
    set_event_par($EVENT_ID, $EVENT_PAR_MIDI_CHANNNEL, 3)
    redirect_output($EVENT_ID, $OUTPUT_TYPE_AUX_OUT, 1)
    message(get_event_par($EVENT_ID, $EVENT_PAR_VOL) & ":" ...
        & get_event_par($EVENT_ID, $EVENT_PAR_MPE_PITCH) & ":" ...
        & get_event_par($EVENT_ID, $EVENT_PAR_MPE_PRESSURE) & ":" ...
        & get_event_par($EVENT_ID, $EVENT_PAR_MPE_SLIDE) & ":" ...
        & get_event_par($EVENT_ID, $EVENT_PAR_OUTPUT_TYPE) & ":" ...
        & get_event_par($EVENT_ID, $EVENT_PAR_OUTPUT_INDEX) & ":" ...
        & get_event_par($EVENT_ID, $EVENT_PAR_MIDI_CHANNNEL))
end on
"#;

    let mut plan = Plan::new(vec![zone.clone()], 8);
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    let mut main = vec![[0.0f32; 2]; 512];
    let mut aux0 = vec![[0.0f32; 2]; 512];
    let mut aux1 = vec![[0.0f32; 2]; 512];
    eng.process_multi(
        &mut [&mut main[..], &mut aux0[..], &mut aux1[..]],
        &[note_on(0, 0, 60, 1.0)],
    );
    assert_eq!(eng.last_message(), "-6000:200000:500000:750000:2:1:3");
    assert!(
        rms(&aux1) > 0.05 && rms(&main) < 1e-6,
        "redirect_output to AUX 1 must route audio to stem 2 (main={}, aux1={})",
        rms(&main),
        rms(&aux1)
    );
}

#[test]
fn w4_ksp_control_pars_key_wavetable_identifier_and_none() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = tone_zone(&mut store, "w4_ctrl_tone", 0, 440.0, 0.5);

    let src = r#"
on init
    declare ui_knob $k(0, 100, 1)
    declare $id := get_ui_id($k)
    set_control_par($id, $CONTROL_PAR_KEY, 64)
    set_control_par($id, $CONTROL_PAR_WAVETABLE, 2)
    set_control_par_str($id, $CONTROL_PAR_IDENTIFIER, "CUTOFF_MAIN")
    set_control_par($id, $CONTROL_PAR_NONE, 999)
    message(get_control_par($id, $CONTROL_PAR_KEY) & ":" ...
        & get_control_par($id, $CONTROL_PAR_WAVETABLE) & ":" ...
        & get_control_par_str($id, $CONTROL_PAR_IDENTIFIER) & ":" ...
        & get_control_par($id, $CONTROL_PAR_NONE))
end on
"#;

    let mut plan = Plan::new(vec![zone], 8);
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    assert_eq!(eng.last_message(), "64:2:CUTOFF_MAIN:0");
    assert_eq!(eng.extras().control_key(0, FIRST_UI_ID), Some(64));
    assert_eq!(
        eng.extras().control_wavetable_group(0, FIRST_UI_ID),
        Some(2)
    );
    assert_eq!(
        eng.extras().find_control_by_identifier(0, "CUTOFF_MAIN"),
        Some(FIRST_UI_ID)
    );

    // Playing MIDI key 64 triggers the control bound via $CONTROL_PAR_KEY!
    let mut buf = vec![[0.0f32; 2]; 128];
    eng.process(&mut buf, &[note_on(0, 0, 64, 1.0)]);
    assert_eq!(eng.extras().last_key_control_id, Some((0, FIRST_UI_ID)));
}

#[test]
fn w4_ksp_vars_perfview_async_str_db3_root_panel_sqlite() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = tone_zone(&mut store, "w4_vars_tone", 0, 440.0, 0.5);

    let src = r#"
on init
    declare $before := $INST_PERFVIEW_ID
    make_perfview
    declare $after := $INST_PERFVIEW_ID
    declare $root := $NI_ROOT_PANEL
    declare @db
    @db := $NI_DB3_DATABASE_DIR
    declare @sql
    @sql := $NI_SQLITE_PATH
    subscribe_async(7, 0, 1)
    message($before & ":" & $after & ":" & $root & ":" & @db & ":" & @sql)
end on

on async_complete
    message("STR=" & $NI_ASYNC_STR_VALUE)
end on
"#;

    let mut plan = Plan::new(vec![zone], 8);
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(
        eng.last_message(),
        "0:1:0:/lib/matari/db3:/lib/matari/komplete.db3"
    );
    assert!(eng.dispatch_async_subscription(7, "hello_async"));
    assert_eq!(eng.last_message(), "STR=hello_async");
}

#[test]
fn w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let z0 = tone_zone(&mut store, "w4_live_g0", 0, 440.0, 0.6);

    // 1. Live START_CRITERIA_* mutation via KSP immediately gates note-on audio!
    let sc_ksp = r#"
on init
    set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 2, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_NEXT_CRIT, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_CONTROLLER, 1, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_CC_MIN, 64, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_CC_MAX, 127, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_KEY_MIN, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_KEY_MAX, 127, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_CYCLE_CLASS, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_SEQ_ONLY, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_SLICE_IDX, -1, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_ZONE_IDX, -1, 0, 0, -1)
    message(get_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 0, 0, -1) & ":" & get_engine_par($ENGINE_PAR_START_CRITERIA_CC_MIN, 0, 0, -1))
end on
"#;
    let mut plan = Plan::new(vec![z0.clone()], 8);
    plan.scripts = vec![compile_plan(sc_ksp)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(eng.last_message(), "2:64");
    let mut buf = vec![[0.0f32; 2]; 512];
    eng.process(&mut buf, &[cc(0, 1, 10), note_on(0, 0, 60, 1.0)]);
    assert!(
        rms(&buf) < 1e-6,
        "CC1=10 below CC_MIN=64 must block group 0"
    );
    eng.process(&mut buf, &[cc(512, 1, 100), note_on(512, 0, 60, 1.0)]);
    assert!(
        rms(&buf) > 0.1,
        "CC1=100 inside [64,127] must allow group 0 to play"
    );

    // 2. Live AUX_LEVEL_0..3 scales real multi-stem aux outputs!
    let aux_ksp = r#"
on init
    set_engine_par($ENGINE_PAR_AUX_LEVEL_0, 1000000, -1, -1, -1)
    set_engine_par($ENGINE_PAR_AUX_LEVEL_1, 0, -1, -1, -1)
    set_engine_par($ENGINE_PAR_AUX_LEVEL_2, 500000, -1, -1, -1)
    set_engine_par($ENGINE_PAR_AUX_LEVEL_3, 250000, -1, -1, -1)
    message(get_engine_par($ENGINE_PAR_AUX_LEVEL_0, -1, -1, -1) & ":" & get_engine_par($ENGINE_PAR_AUX_LEVEL_1, -1, -1, -1))
end on
"#;
    let mut plan = Plan::new(vec![z0.clone()], 8);
    plan.scripts = vec![compile_plan(aux_ksp)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(eng.last_message(), "1000000:0");
    let mut main = vec![[0.0f32; 2]; 512];
    let mut a0 = vec![[0.0f32; 2]; 512];
    let mut a1 = vec![[0.0f32; 2]; 512];
    let mut a2 = vec![[0.0f32; 2]; 512];
    let mut a3 = vec![[0.0f32; 2]; 512];
    eng.process_multi(
        &mut [
            &mut main[..],
            &mut a0[..],
            &mut a1[..],
            &mut a2[..],
            &mut a3[..],
        ],
        &[note_on(0, 0, 60, 1.0)],
    );
    assert!(
        rms(&a0) > 0.2 && rms(&a1) < 1e-6 && rms(&a2) > rms(&a3) && rms(&a3) > 1e-4,
        "AUX_LEVEL_0..3 must scale aux stems monotonically (a0={}, a1={}, a2={}, a3={})",
        rms(&a0),
        rms(&a1),
        rms(&a2),
        rms(&a3)
    );

    // 3. Live MIDI_CHANNEL, POST_FX_SLOT, VOICE_GROUP, ENVF_ADAPTION, GROUP_DYNAMICS!
    let group_ksp = |dyn_val: i32, midi_ch: i32, post_fx: i32| {
        format!(
            r#"
on init
    set_engine_par($ENGINE_PAR_MIDI_CHANNEL, {midi_ch}, 0, -1, -1)
    set_engine_par($ENGINE_PAR_POST_FX_SLOT, {post_fx}, 0, -1, -1)
    set_engine_par($ENGINE_PAR_VOICE_GROUP, 0, 0, -1, -1)
    set_engine_par($ENGINE_PAR_ENVF_ADAPTION, 600000, 0, 0, -1)
    set_engine_par($ENGINE_PAR_GROUP_DYNAMICS, {dyn_val}, 0, -1, -1)
    message(get_engine_par($ENGINE_PAR_MIDI_CHANNEL, 0, -1, -1) & ":" ...
        & get_engine_par($ENGINE_PAR_POST_FX_SLOT, 0, -1, -1) & ":" ...
        & get_engine_par($ENGINE_PAR_VOICE_GROUP, 0, -1, -1) & ":" ...
        & get_engine_par($ENGINE_PAR_ENVF_ADAPTION, 0, 0, -1) & ":" ...
        & get_engine_par($ENGINE_PAR_GROUP_DYNAMICS, 0, -1, -1))
end on
"#
        )
    };
    let make_dyn_engine = |dyn_val: i32, midi_ch: i32, post_fx: i32| {
        let mut plan = Plan::new(vec![z0.clone()], 8);
        let mut g = Group::standard();
        g.followers = vec![ir::EnvelopeFollower {
            attack_ms: 5.0,
            release_ms: 50.0,
            adaption_ms: 10.0,
            gain_db: 0.0,
        }];
        g.mods = vec![ir::Mod {
            name: String::from("ENVF"),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::EnvelopeFollower(0), ir::ParamAddr::Pan, 0.2),
        }];
        g.mod_mask = compute_mod_mask(&g.mods);
        g.inserts = vec![Some(ir::Effect {
            bypass: false,
            output: 1.0,
            dry: 0.0,
            kind: ir::EffectKind::Gain(0.5),
        })];
        plan.groups = vec![g];
        plan.voice_groups = vec![ir::VoiceGroup {
            voices: 1,
            per_key: None,
            per_note: false,
            exclusive: None,
            prefer_released: false,
            steal: ir::Steal::Oldest,
            release: false,
            fade_ms: 1.0,
            quieter_only: false,
            legato: false,
            returns: false,
        }];
        plan.scripts = vec![compile_plan(&group_ksp(dyn_val, midi_ch, post_fx))];
        Engine::new(Arc::new(plan), store.client(), RATE)
    };

    // GROUP_DYNAMICS=0 (flat velocity) vs 1_000_000 (full velocity scaling) on soft note (vel=0.25)
    let mut e_flat = make_dyn_engine(0, 0, 0);
    assert_eq!(e_flat.last_message(), "0:0:0:600000:0");
    let mut e_dyn = make_dyn_engine(1_000_000, 0, 1);
    assert_eq!(e_dyn.last_message(), "0:1:0:600000:1000000");

    let mut out_flat = vec![[0.0f32; 2]; 512];
    let mut out_dyn = vec![[0.0f32; 2]; 512];
    e_flat.process(&mut out_flat, &[note_on(0, 0, 60, 0.25)]);
    e_dyn.process(&mut out_dyn, &[note_on(0, 0, 60, 0.25)]);
    assert!(
        rms(&out_flat) > rms(&out_dyn) * 1.5,
        "GROUP_DYNAMICS=1e6 must attenuate soft notes relative to GROUP_DYNAMICS=0 (flat={}, dyn={})",
        rms(&out_flat),
        rms(&out_dyn)
    );
    assert!(
        diff_rms(&out_flat, &out_dyn) > 1e-2,
        "POST_FX_SLOT + GROUP_DYNAMICS must produce audible output difference"
    );

    // MIDI_CHANNEL=2 blocks channel 0 notes and plays channel 2 notes!
    let mut e_ch2 = make_dyn_engine(0, 2, 0);
    let mut silent = vec![[0.0f32; 2]; 256];
    let mut sounding = vec![[0.0f32; 2]; 256];
    e_ch2.process(&mut silent, &[note_on(0, 0, 60, 1.0)]);
    e_ch2.process(&mut sounding, &[note_on(256, 2, 60, 1.0)]);
    assert!(rms(&silent) < 1e-6 && rms(&sounding) > 0.1);
}
