//! Phase B Lane 3 (`pb-kontakt-ksp-modes`): non-circular real-Engine `L2`
//! behavioral proofs verifying every fixed Kontakt sampler-mode, KSP VM/callback,
//! coroutine, file I/O, routing, constant, and multi-script bridge bug.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_behaviour::engine_pars as ep;
use kontra_engine::{
    Atom, Callbacks, Controls, Engine, EnginePar, EnginePars, Event, Group, HostNote, HostPattern,
    MultiBridge, Plan, Play, Region, SampleTime, ScriptPlan, Text, Timed, Zone, files, ir,
};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;

fn tone_zone(store: &mut Store, group: u16, freq_hz: f32, amp: f32) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 48_000u64;
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|i| {
            let s = (std::f32::consts::TAU * freq_hz * i as f32 / RATE as f32).sin() * amp;
            s.to_le_bytes()
        })
        .collect();
    let key = BlobKey {
        file: format!("pb_tone_{group}_{freq_hz:.0}_{amp:.2}").into(),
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
    z.group = u32::from(group);
    z.keys = 0..=127;
    z
}

fn compile_plan(src: &str) -> ScriptPlan {
    let script = kontra_ksp::compile(src, &[]).expect("compile KSP");
    let entry = |kind| script.callback(kind, None);
    let mut cells = vec![None; script.variables.len()];
    let mut arrays = Vec::new();
    for (idx, v) in script.variables.iter().enumerate() {
        match v.cells {
            Cells::Int { base, len } if len > 1 => {
                arrays.push((base, false, v.name.trim_start_matches('%').into()));
            }
            Cells::Text { base, len } if len > 1 => {
                arrays.push((base, true, v.name.trim_start_matches('!').into()));
            }
            _ => {}
        }
        let _ = idx;
    }
    for c in &script.controls {
        let base = match script.variables.get(c.variable as usize).map(|v| v.cells) {
            Some(Cells::Int { base, .. } | Cells::Real { base, .. }) => Some(base),
            _ => None,
        };
        if let Some(slot) = cells.get_mut(c.variable as usize) {
            *slot = base;
        }
    }
    let sym_id = |name: &str| {
        script
            .symbols
            .iter()
            .position(|s| s.eq_ignore_ascii_case(name))
            .map_or(0, |i| SYMBOL_BASE + i as i32)
    };
    let by_id: Box<[Option<EnginePar>]> = script
        .symbols
        .iter()
        .map(|sym| {
            let up = sym.to_ascii_uppercase();
            match up.as_str() {
                "$ENGINE_PAR_VOLUME" => Some(EnginePar::Volume),
                "$ENGINE_PAR_PAN" => Some(EnginePar::Pan),
                "$ENGINE_PAR_INTMOD_FREQUENCY" => Some(EnginePar::Knob(0)),
                "$ENGINE_PAR_START_CRITERIA_MODE"
                | "$ENGINE_PAR_START_CRITERIA_KEY_MIN"
                | "$ENGINE_PAR_START_CRITERIA_KEY_MAX" => Some(EnginePar::GroupHeld {
                    key: ir::held_key(&up),
                    set: ir::HeldSet::Drop,
                }),
                "$ENGINE_PAR_MIDI_CHANNEL" => Some(EnginePar::Opaque(ep::PAR_MIDI_CHANNEL)),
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
        coroutines: 64,
        hears_own_releases: true,
        held_release_ends_children: true,
        controls: Controls {
            first: FIRST_UI_ID,
            value_par: sym_id("$CONTROL_PAR_VALUE"),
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
        knobs: vec![(
            ir::KnobTarget::LfoRate,
            ir::Law::Exp {
                lo: 0.01,
                hi: 213.1,
            },
        )],
        foreign: None,
        files: None,
        arrays,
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

fn note_on(at: u64, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: i32::from(key),
                clap: false,
            },
            velocity: 1.0,
            tune: 0.0,
        },
    }
}

fn note_off(at: u64, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOff(HostPattern {
            port: 0,
            channel: 0,
            key: i32::from(key),
            id: -1,
            clap: false,
        }),
    }
}

fn cc(at: u64, num: u8, val: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xB0, num, val),
    }
}

fn rms(buf: &[[f32; 2]]) -> f32 {
    let sum: f64 = buf
        .iter()
        .map(|&[l, r]| f64::from(l * l) + f64::from(r * r))
        .sum();
    (sum / (2 * buf.len().max(1)) as f64).sqrt() as f32
}

/// Deliverable 3: NKI-loaded `zone.start` criteria gate real audio playback while
/// `$ENGINE_PAR_START_CRITERIA_*` `set_engine_par` writes are dropped (`HeldSet::Drop`),
/// matching empirical Kontakt 8.13 (`engine_par_clamp.tsv`).
#[test]
fn start_criteria_zone_rules_gate_audio_and_ksp_writes_drop_per_kontakt8() {
    let src = r#"
on init
    set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_KEY_MIN, 48, 0, 0, -1)
    declare $mode_back := get_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 0, 0, -1)
    declare $kmin_back := get_engine_par($ENGINE_PAR_START_CRITERIA_KEY_MIN, 0, 0, -1)
    message($mode_back & ":" & $kmin_back)
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = tone_zone(&mut store, 0, 440.0, 0.5);
    z.keys = 48..=84;
    z.start = vec![(ir::Join::And, Atom::Switch(0))];
    let mut plan = Plan::new(vec![z], 16);
    plan.switches.push(36..=36);
    let mut g = Group::standard();
    g.held = vec![
        (0, ir::held_key("$ENGINE_PAR_START_CRITERIA_MODE"), 1),
        (0, ir::held_key("$ENGINE_PAR_START_CRITERIA_KEY_MIN"), 36),
    ];
    plan.groups = vec![g];
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    assert_eq!(
        eng.last_message(),
        "1:36",
        "NKI-loaded START_CRITERIA values must be read-only under HeldSet::Drop (Kontakt 8.13)"
    );

    // Without keyswitch C2 (36) latched, playing C4 (60) must be silent.
    let mut buf = vec![[0.0f32; 2]; 512];
    eng.process(&mut buf, &[note_on(0, 60)]);
    let silent = rms(&buf);
    assert!(
        silent < 1e-6,
        "group gated by NKI zone.start Switch(36) must stay silent without key 36: {silent}"
    );
    eng.process(&mut buf, &[note_off(512, 60)]);

    // With keyswitch C2 (36) latched, playing C4 (60) must sound loudly!
    eng.process(&mut buf, &[note_on(1024, 36), note_on(1025, 60)]);
    let active = rms(&buf);
    assert!(
        active > 0.1,
        "group gated by NKI zone.start Switch(36) must sound when key 36 is latched: {active}"
    );
}

/// Deliverable 3: `set_voice_limit` MUST enforce simultaneous voice admission / stealing.
#[test]
fn set_voice_limit_enforces_real_simultaneous_voice_cap() {
    let src = r#"
on init
    set_voice_limit($NI_VL_TMPRO_STANDARD, 3)
    message(get_voice_limit($NI_VL_TMPRO_STANDARD))
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = tone_zone(&mut store, 0, 440.0, 0.3);
    let mut plan = Plan::new(vec![z], 32);
    plan.groups = vec![Group::standard()];
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(eng.last_message(), "3");

    let mut buf = vec![[0.0f32; 2]; 128];
    let events: Vec<_> = (0u8..8)
        .map(|i| note_on(u64::from(i) * 4, 60 + i))
        .collect();
    eng.process(&mut buf, &events);
    // Let stolen voices finish their 10ms fade-out (480 frames).
    for _ in 0..8 {
        eng.process(&mut buf, &[]);
    }
    assert!(
        eng.active_voices() <= 3,
        "set_voice_limit(3) must cap simultaneous voices to <= 3, got {}",
        eng.active_voices()
    );
    assert!(
        eng.active_voices() > 0,
        "at least 1 voice must remain sounding"
    );
}

/// Deliverable 5: `on ui_update` MUST fire when host automation / external engine
/// parameter writes (`set_param`, `set_bus_gain`) mutate engine state.
#[test]
fn on_ui_update_fires_on_external_engine_param_mutations() {
    let src = r#"
on init
    declare $updates := 0
end on
on ui_update
    inc($updates)
    message("ui_update:" & $updates)
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = tone_zone(&mut store, 0, 440.0, 0.5);
    let mut plan = Plan::new(vec![z], 8);
    plan.groups = vec![Group::standard()];
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    assert_eq!(eng.last_message(), "", "no ui_update during init");
    assert!(eng.set_param(ir::Scope::Instrument, ir::ParamAddr::Volume, 0.5));
    assert_eq!(
        eng.last_message(),
        "ui_update:1",
        "external set_param(Volume) must fire on ui_update"
    );
    eng.set_bus_gain(0, 0.75);
    assert_eq!(
        eng.last_message(),
        "ui_update:2",
        "external set_bus_gain must fire on ui_update"
    );
}

/// Deliverable 5: `allow_group` / `disallow_group` MUST work inside `on controller`,
/// `on listener`, `on ui_control`, and `on pgs_changed` so subsequent `play_note` respects them.
#[test]
fn allow_disallow_group_respected_in_non_note_callbacks() {
    // Group 0 = loud 440 Hz (amp 0.8), Group 1 = soft 880 Hz (amp 0.1).
    // Each callback disallows all groups, allows ONLY group 1, and triggers `play_note`.
    let src = r#"
on init
    declare ui_button $trig
    set_listener($NI_SIGNAL_TIMER_MS, 2000)
    pgs_create_key(TRIGGER_KEY, 1)
end on
on controller
    if ($CC_NUM = 64 and %CC[64] = 127)
        disallow_group($ALL_GROUPS)
        allow_group(1)
        play_note(60, 127, 0, 20000)
    end if
    if ($CC_NUM = 65 and %CC[65] = 127)
        pgs_set_key_val(TRIGGER_KEY, 0, 1)
    end if
end on
on ui_control($trig)
    disallow_group($ALL_GROUPS)
    allow_group(1)
    play_note(62, 127, 0, 20000)
end on
on pgs_changed
    if (pgs_get_key_val(TRIGGER_KEY, 0) = 1)
        disallow_group($ALL_GROUPS)
        allow_group(1)
        play_note(64, 127, 0, 20000)
    end if
end on
on listener
    if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TIMER_MS)
        change_listener_par($NI_SIGNAL_TIMER_MS, 0)
        disallow_group($ALL_GROUPS)
        allow_group(1)
        play_note(67, 127, 0, 20000)
    end if
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z0 = tone_zone(&mut store, 0, 440.0, 0.8);
    let z1 = tone_zone(&mut store, 1, 880.0, 0.1);
    let mut plan = Plan::new(vec![z0, z1], 16);
    plan.groups = vec![Group::standard(), Group::standard()];
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    let mut buf = vec![[0.0f32; 2]; 512];

    // 1. on listener (fires after 2 ms = 96 frames): must play ONLY group 1 (RMS ~0.07, NOT ~0.56).
    eng.process(&mut buf, &[]);
    let r_listener = rms(&buf[128..]);
    assert!(
        r_listener > 0.02 && r_listener < 0.15,
        "on listener play_note must play ONLY group 1 (amp 0.1), not group 0 (amp 0.8): rms={r_listener}"
    );
    // Let note finish (20 ms = 960 frames).
    for _ in 0..4 {
        eng.process(&mut buf, &[]);
    }

    // 2. on controller (CC 64 = 127): must play ONLY group 1.
    let now = eng.now().0;
    eng.process(&mut buf, &[cc(now, 64, 127)]);
    let r_cc = rms(&buf[32..]);
    assert!(
        r_cc > 0.02 && r_cc < 0.15,
        "on controller play_note must play ONLY group 1: rms={r_cc}"
    );
    for _ in 0..4 {
        eng.process(&mut buf, &[]);
    }

    // 3. on ui_control($trig): must play ONLY group 1.
    eng.set_control(0, FIRST_UI_ID, 1);
    eng.process(&mut buf, &[]);
    let r_ui = rms(&buf[32..]);
    assert!(
        r_ui > 0.02 && r_ui < 0.15,
        "on ui_control play_note must play ONLY group 1: rms={r_ui}"
    );
    for _ in 0..4 {
        eng.process(&mut buf, &[]);
    }

    // 4. on pgs_changed (triggered via CC 65): must play ONLY group 1.
    let now = eng.now().0;
    eng.process(&mut buf, &[cc(now, 65, 127)]);
    let r_pgs = rms(&buf[32..]);
    assert!(
        r_pgs > 0.02 && r_pgs < 0.15,
        "on pgs_changed play_note must play ONLY group 1: rms={r_pgs}"
    );
}

/// Deliverable 5: `redirect_output($EVENT_ID, $OUTPUT_TYPE_AUX_OUT, aux)` MUST route
/// audio to dedicated aux stem `outputs[1 + aux]` instead of collapsing onto main bus 0.
#[test]
fn redirect_output_aux_out_routes_to_aux_stem_not_main_bus() {
    let src = r#"
on note
    if ($EVENT_NOTE = 60)
        redirect_output($EVENT_ID, $OUTPUT_TYPE_AUX_OUT, 1)
    end if
    if ($EVENT_NOTE = 62)
        redirect_output($EVENT_ID, $OUTPUT_TYPE_AUX_OUT, 0)
    end if
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = tone_zone(&mut store, 0, 440.0, 0.5);
    let mut plan = Plan::new(vec![z], 16);
    plan.groups = vec![Group::standard()];
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    let mut main_out = vec![[0.0f32; 2]; 512];
    let mut aux0_out = vec![[0.0f32; 2]; 512];
    let mut aux1_out = vec![[0.0f32; 2]; 512];

    // Note 60 -> AUX 1 (`outputs[2]`).
    eng.process_multi(
        &mut [&mut main_out, &mut aux0_out, &mut aux1_out],
        &[note_on(0, 60)],
    );
    assert!(
        rms(&main_out) < 1e-6,
        "AUX_OUT 1 must NOT collapse onto Main bus 0: main={}",
        rms(&main_out)
    );
    assert!(
        rms(&aux0_out) < 1e-6,
        "AUX_OUT 1 must NOT bleed into Aux 0: aux0={}",
        rms(&aux0_out)
    );
    assert!(
        rms(&aux1_out) > 0.1,
        "AUX_OUT 1 must carry audio on outputs[2]: aux1={}",
        rms(&aux1_out)
    );
    let peak_aux1 = eng.take_aux_peak(1);
    assert!(
        peak_aux1[0] > 0.1,
        "take_aux_peak(1) must report redirected aux 1 level"
    );

    // Release note 60, trigger note 62 -> AUX 0 (`outputs[1]`).
    eng.process_multi(
        &mut [&mut main_out, &mut aux0_out, &mut aux1_out],
        &[note_off(512, 60)],
    );
    for _ in 0..4 {
        eng.process_multi(&mut [&mut main_out, &mut aux0_out, &mut aux1_out], &[]);
    }
    let t = eng.now().0;
    eng.process_multi(
        &mut [&mut main_out, &mut aux0_out, &mut aux1_out],
        &[note_on(t, 62)],
    );
    assert!(rms(&main_out) < 1e-6, "AUX_OUT 0 must stay off Main bus 0");
    assert!(rms(&aux0_out) > 0.1, "AUX_OUT 0 must sound on outputs[1]");
}

/// Deliverable 5: `wait_ticks` MUST dynamically track live BPM changes (not freeze tempo at call time),
/// and `wait(0)` MUST NOT sleep an extra sample.
#[test]
fn wait_ticks_tracks_live_bpm_changes_and_wait_zero_does_not_sleep() {
    let src = r#"
on note
    if ($EVENT_NOTE = 60)
        declare $t0 := $ENGINE_UPTIME
        wait(0)
        declare $t1 := $ENGINE_UPTIME
        message("w0:" & ($t1 - $t0))
    end if
    if ($EVENT_NOTE = 62)
        wait_ticks(960)
        message("waked:" & $ENGINE_UPTIME)
    end if
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = tone_zone(&mut store, 0, 440.0, 0.5);
    let mut plan = Plan::new(vec![z], 8);
    plan.groups = vec![Group::standard()];
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    // 1. Verify `wait(0)` finishes immediately on the exact same sample (0 extra frames).
    let mut buf = vec![[0.0f32; 2]; 1];
    eng.process(&mut buf, &[note_on(0, 60)]);
    assert_eq!(
        eng.last_message(),
        "w0:0",
        "wait(0) must complete synchronously on the same sample without sleeping 1 extra frame"
    );

    // 2. Verify `wait_ticks(960)` responds dynamically when BPM doubles mid-wait:
    //    Start at 120 BPM (960 ticks = 500 ms = 24,000 frames).
    //    Advance 12,000 frames (250 ms = 480 ticks elapsed, 480 ticks left).
    //    Jump to 240 BPM -> remaining 480 ticks must take 125 ms = 6,000 frames (wake at ~375 ms, NOT 500 ms!).
    eng.set_tempo(120.0);
    let start_frame = eng.now().0;
    let mut chunk = vec![[0.0f32; 2]; 1000];
    eng.process(&mut chunk, &[note_on(start_frame, 62)]);
    for _ in 0..11 {
        eng.process(&mut chunk, &[]);
    }
    assert!(
        !eng.last_message().starts_with("waked:"),
        "must still be waiting after 480 ticks"
    );
    eng.set_tempo(240.0);
    let mut wake_elapsed_frames = None;
    for _ in 0..12 {
        eng.process(&mut chunk, &[]);
        if eng.last_message().starts_with("waked:") && wake_elapsed_frames.is_none() {
            wake_elapsed_frames = Some(eng.now().0 - start_frame);
        }
    }
    let elapsed = wake_elapsed_frames.expect("wait_ticks(960) must wake after tempo increase");
    // Expected: 12,000 + 6,000 = 18,000 frames (within 1 block = 1000 frames).
    assert!(
        (17_000..=19_000).contains(&elapsed),
        "wait_ticks(960) with 120->240 BPM jump at half-beat must wake at ~18,000 frames (NOT frozen 24,000), got {elapsed}"
    );
}

/// Deliverable 5: `set_listener($NI_SIGNAL_TIMER_BEAT, ...)` MUST use exact f64 fractional BPM
/// (no `as u64` truncation) AND phase-lock to the DAW transport beat grid.
#[test]
fn timer_beat_uses_fractional_bpm_and_phase_locks_to_daw_grid() {
    let src = r#"
on init
    declare $ticks := 0
    set_listener($NI_SIGNAL_TIMER_BEAT, 1)
end on
on listener
    if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TIMER_BEAT)
        inc($ticks)
        message($ticks & ":" & $ENGINE_UPTIME)
    end if
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = tone_zone(&mut store, 0, 440.0, 0.5);
    let mut plan = Plan::new(vec![z], 8);
    plan.groups = vec![Group::standard()];
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    // 1. Fractional BPM = 127.5 (old code truncated to 127.0 -> 472.44 ms/beat instead of 470.59 ms/beat).
    //    Over 10 beats: exact = 4705.88 ms, truncated 127 BPM = 4724.41 ms (diff = 18.5 ms!).
    eng.set_tempo(127.5);
    let mut buf = vec![[0.0f32; 2]; 480]; // 10 ms blocks
    let mut tenth_ms = None;
    for _ in 0..500 {
        eng.process(&mut buf, &[]);
        if let Some(rest) = eng.last_message().strip_prefix("10:") {
            tenth_ms = rest.parse::<i32>().ok();
            break;
        }
    }
    let tenth = tenth_ms.expect("10 beat ticks must fire");
    assert!(
        (tenth - 4706).abs() <= 4,
        "10 beats at 127.5 BPM must fire at ~4706 ms (not truncated 127 BPM = 4724 ms), got {tenth} ms"
    );

    // 2. DAW transport grid phase-lock: jump transport to beat 0.75 at 120 BPM (500 ms/beat).
    //    Next grid boundary (beat 1.0) is 0.25 beats = 125 ms away (NOT 500 ms away!).
    let before_ms = (eng.now().0 * 1000 / u64::from(RATE)) as i32;
    let prev_msg = eng.last_message().to_owned();
    eng.set_tempo(120.0);
    eng.set_transport(Play::Running, 0.75, (4, 4));
    let mut next_fire_ms = None;
    for _ in 0..30 {
        eng.process(&mut buf, &[]);
        if eng.last_message() != prev_msg {
            next_fire_ms = eng
                .last_message()
                .split_once(':')
                .and_then(|(_, ms)| ms.parse::<i32>().ok());
            break;
        }
    }
    let delta = next_fire_ms.expect("grid-locked beat tick must fire") - before_ms;
    assert!(
        (delta - 125).abs() <= 10,
        "beat timer at transport pos 0.75 / 120 BPM must phase-lock to beat 1.0 (~125 ms), got {delta} ms"
    );
}

/// Deliverable 5: `wait_async` MUST track >32 concurrent async IDs (Morphology fires 51+).
#[test]
fn wait_async_tracks_more_than_32_concurrent_ops() {
    let src = r#"
on init
    declare %ids[60]
    declare $done_count := 0
end on
on async_complete
    inc($done_count)
end on
on note
    declare $i := 0
    while ($i < 60)
        %ids[$i] := set_voice_limit($NI_VL_TMPRO_STANDARD, 16)
        inc($i)
    end while
    wait_async(%ids[59])
    message("waited_all:" & $done_count & ":" & %ids[59])
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = tone_zone(&mut store, 0, 440.0, 0.5);
    let mut plan = Plan::new(vec![z], 16);
    plan.groups = vec![Group::standard()];
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    let mut buf = vec![[0.0f32; 2]; 256];
    eng.process(&mut buf, &[note_on(0, 60)]);
    // The 60th async op's completion runs on the next tick; wait_async(%ids[59]) MUST have
    // suspended until all 60 async completions ran (with old 32-slot cap, %ids[59] was dropped
    // and wait_async returned immediately with $done_count == 0!).
    assert!(
        eng.last_message().starts_with("waited_all:60:"),
        "wait_async must track 60 concurrent async IDs without dropping >32, got: {}",
        eng.last_message()
    );
}

/// Deliverable 5: `load_array` / `save_array` mode `1` MUST emit direct NKI/Data-folder
/// file requests (`<array_name>.nka`) instead of unconditionally returning `Exit::Failed`.
#[test]
fn load_array_and_save_array_mode_1_emit_direct_nka_file_requests() {
    let src = r#"
on init
    declare %pattern[4] := (10, 20, 30, 40)
    declare $last_status := -1
end on
on async_complete
    $last_status := $NI_ASYNC_EXIT_STATUS
    message("async:" & $last_status & ":" & %pattern[0] & "," & %pattern[1] & "," & %pattern[2] & "," & %pattern[3])
end on
on note
    if ($EVENT_NOTE = 60)
        save_array(%pattern, 1)
    end if
    if ($EVENT_NOTE = 62)
        load_array(%pattern, 1)
    end if
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = tone_zone(&mut store, 0, 440.0, 0.5);
    let mut plan = Plan::new(vec![z], 8);
    plan.groups = vec![Group::standard()];
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    let mut buf = vec![[0.0f32; 2]; 64];
    // 1. save_array(%pattern, 1) -> emits FileRequest { save: true, path: "pattern.nka" }
    eng.process(&mut buf, &[note_on(0, 60)]);
    let mut reqs = Vec::new();
    eng.drain_files(|r| {
        reqs.push(r);
        true
    });
    assert_eq!(reqs.len(), 1, "save_array mode 1 must emit a FileRequest");
    assert!(reqs[0].save);
    assert_eq!(reqs[0].path.as_str(), "pattern.nka");
    // Step 1 of save handshake: engine fills `reply.ints` with the live array cells.
    let mut save_reply = files::FileReply {
        request: reqs[0],
        loaded: None,
        ints: Vec::with_capacity(4),
        texts: Vec::new(),
        written: None,
        midi: None,
        detected: None,
    };
    eng.file_done(&mut save_reply);
    assert_eq!(
        save_reply.ints,
        vec![10, 20, 30, 40],
        "save_array mode 1 must export live array cells"
    );
    // Step 2 of save handshake: host confirms write completed -> on async_complete fires.
    save_reply.written = Some(true);
    eng.file_done(&mut save_reply);
    eng.process(&mut buf, &[]);
    assert_eq!(eng.last_message(), "async:1:10,20,30,40");

    // 2. load_array(%pattern, 1) -> emits FileRequest { save: false, path: "pattern.nka" }
    let t = eng.now().0;
    eng.process(&mut buf, &[note_on(t, 62)]);
    reqs.clear();
    eng.drain_files(|r| {
        reqs.push(r);
        true
    });
    assert_eq!(reqs.len(), 1, "load_array mode 1 must emit a FileRequest");
    assert!(!reqs[0].save);
    assert_eq!(reqs[0].path.as_str(), "pattern.nka");
    let mut load_reply = files::FileReply {
        request: reqs[0],
        loaded: Some((vec![99, 88, 77, 66], vec![])),
        ints: vec![],
        texts: vec![],
        written: None,
        midi: None,
        detected: None,
    };
    eng.file_done(&mut load_reply);
    eng.process(&mut buf, &[]);
    assert_eq!(
        eng.last_message(),
        "async:1:99,88,77,66",
        "load_array mode 1 must populate array cells on host FileReply"
    );
}

/// Deliverable 5: Missing K8.13 constants (`$NI_LEVEL_METER_*`, `$NI_WT_MOD_WAVE_*_NOISE`,
/// `$CONTROL_PAR_NKS_*`, `$NI_NKS_{STYLE,TYPE}_*`) compile to exact Kontakt integers/symbols,
/// and `script-ui` `set_control_par_real_arr` does NOT silently drop entries past 32!
#[test]
fn commercial_k813_constants_and_script_ui_no_silent_drop_past_32() {
    let src = r#"
on init
    declare ui_slider $knob(0, 100)
    set_control_par(get_ui_id($knob), $CONTROL_PAR_NKS_TYPE, $NI_NKS_TYPE_CONTINUOUS_UNI)
    set_control_par(get_ui_id($knob), $CONTROL_PAR_NKS_STYLE, $NI_NKS_STYLE_KNOB)
    set_control_par(get_ui_id($knob), $CONTROL_PAR_NKS_NUM_VALUES, 128)
    set_control_par_str(get_ui_id($knob), $CONTROL_PAR_NKS_STR_VALUES, "Linear")

    declare $i := 0
    while ($i < 48)
        set_control_par_real_arr(get_ui_id($knob), $CONTROL_PAR_VALUE, real($i) * 0.25, $i)
        inc($i)
    end while
    declare ~r0 := get_control_par_real_arr(get_ui_id($knob), $CONTROL_PAR_VALUE, 0)
    declare ~r31 := get_control_par_real_arr(get_ui_id($knob), $CONTROL_PAR_VALUE, 31)
    declare ~r32 := get_control_par_real_arr(get_ui_id($knob), $CONTROL_PAR_VALUE, 32)
    declare ~r47 := get_control_par_real_arr(get_ui_id($knob), $CONTROL_PAR_VALUE, 47)

    message($NI_LEVEL_METER_GROUP & "," & $NI_LEVEL_METER_INSERT & "," & $NI_WT_MOD_WAVE_WHITE_NOISE & "," & $NI_WT_MOD_WAVE_PINK_NOISE & "," & $NI_WT_MOD_WAVE_RED_NOISE & "," & $NI_WT_MOD_WAVE_TUNED_NOISE & "," & $NI_NKS_STYLE_KNOB & "," & $NI_NKS_TYPE_TOGGLE & "|" & int(~r0 * 100.0) & "," & int(~r31 * 100.0) & "," & int(~r32 * 100.0) & "," & int(~r47 * 100.0))
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = tone_zone(&mut store, 0, 440.0, 0.5);
    let mut plan = Plan::new(vec![z], 8);
    plan.groups = vec![Group::standard()];
    plan.scripts = vec![compile_plan(src)];
    let eng = Engine::new(Arc::new(plan), store.client(), RATE);

    assert!(
        eng.unhandled_actions().is_empty(),
        "{:?}",
        eng.unhandled_actions()
    );
    assert_eq!(
        eng.last_message(),
        "0,1,9,10,11,12,1,4|0,775,800,1175",
        "K8.13 constants must resolve to exact Kontakt integers and 48 real control pars must not drop >32"
    );
}

/// Deliverable 4: Real [`MultiBridge`] routes multi-script `set_engine_par_m` /
/// `get_engine_par_m` / `get_engine_par_disp_m` to separate target engines and changes audio.
#[test]
fn multi_bridge_routes_multi_script_par_m_to_target_part_engines() {
    struct TwoPartBridge<'a> {
        parts: [&'a mut Engine; 2],
    }
    impl MultiBridge for TwoPartBridge<'_> {
        fn set_engine_par_m(
            &mut self,
            script: Option<&ScriptPlan>,
            par: EnginePar,
            value: i32,
            slot: i32,
            generic: i32,
            target: i32,
        ) -> bool {
            self.parts.get_mut(target as usize).is_some_and(|e| {
                e.set_resolved_engine_par_with(script, par, value, -1, slot, generic)
            })
        }
        fn get_engine_par_m(
            &mut self,
            script: Option<&ScriptPlan>,
            par: EnginePar,
            slot: i32,
            generic: i32,
            target: i32,
        ) -> Option<i32> {
            self.parts
                .get_mut(target as usize)?
                .get_resolved_engine_par_with(script, par, -1, slot, generic)
        }
        fn get_engine_par_disp_m(
            &mut self,
            script: Option<&ScriptPlan>,
            par: EnginePar,
            slot: i32,
            generic: i32,
            target: i32,
            out: &mut Text,
        ) -> bool {
            self.parts.get_mut(target as usize).is_some_and(|e| {
                e.format_resolved_engine_par_with(script, par, -1, slot, generic, out)
            })
        }
    }

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let make_part = |s: &mut Store, g: u16| {
        let z = tone_zone(s, g, 440.0, 0.5);
        let mut plan = Plan::new(vec![z], 8);
        plan.groups = vec![Group::standard()];
        Engine::new(Arc::new(plan), s.client(), RATE)
    };
    let mut part0 = make_part(&mut store, 0);
    let mut part1 = make_part(&mut store, 1);

    let multi_src = r#"
on midi_in
    set_engine_par_m($ENGINE_PAR_VOLUME, 150000, -1, -1, 0)
    declare $v0 := get_engine_par_m($ENGINE_PAR_VOLUME, -1, -1, 0)
    declare $v1 := get_engine_par_m($ENGINE_PAR_VOLUME, -1, -1, 1)
    declare @d0
    @d0 := get_engine_par_disp_m($ENGINE_PAR_VOLUME, -1, -1, 0)
    message($v0 & "|" & $v1 & "|" & @d0)
end on
"#;
    let mut multi_plan = Plan::new(vec![], 4);
    multi_plan.scripts = vec![compile_plan(multi_src)];
    let mut multi = Engine::new(Arc::new(multi_plan), store.client(), RATE);

    let mut bridge = TwoPartBridge {
        parts: [&mut part0, &mut part1],
    };
    let mut forwarded = Vec::new();
    multi.midi_in_with_bridge(
        note_on(0, 60).body,
        &mut |ev| forwarded.push(ev),
        &mut bridge,
    );

    assert!(
        multi.last_message().starts_with("150000|") && multi.last_message().contains("dB"),
        "multi bridge readback mismatch: {}",
        multi.last_message()
    );
    assert_eq!(forwarded.len(), 1);

    let mut out0 = vec![[0.0f32; 2]; 512];
    let mut out1 = vec![[0.0f32; 2]; 512];
    part0.process(&mut out0, &[note_on(0, 60)]);
    part1.process(&mut out1, &[note_on(0, 60)]);
    assert!(
        rms(&out1) > 0.1 && rms(&out0) < rms(&out1) * 0.1,
        "set_engine_par_m(..., 0) must attenuate part 0 while leaving part 1 full: p0={}, p1={}",
        rms(&out0),
        rms(&out1)
    );
}

/// Phase C Deliverable 4: `get_event_par_arr` reads live per-group `$EVENT_PAR_ALLOW_GROUP`
/// masks (rejecting negative/OOB group indices and dead event IDs), `$EVENT_PAR_CUSTOM`,
/// and `$EVENT_PAR_MOD_VALUE_ID` while gating real audio.
#[test]
fn get_event_par_arr_reads_allow_group_custom_and_mod_value_live() {
    let src = r#"
on note
    disallow_group($ALL_GROUPS)
    allow_group(1)
    set_event_par_arr($EVENT_ID, $EVENT_PAR_CUSTOM, 4242, 3)
    set_event_par_arr($EVENT_ID, $EVENT_PAR_MOD_VALUE_ID, 250000, 1)
    declare $g0 := get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 0)
    declare $g1 := get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 1)
    declare $g_neg := get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, -1)
    declare $g_oob := get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 9)
    declare $dead := get_event_par_arr(999999, $EVENT_PAR_ALLOW_GROUP, 1)
    declare $cust := get_event_par_arr($EVENT_ID, $EVENT_PAR_CUSTOM, 3)
    declare $modv := get_event_par_arr($EVENT_ID, $EVENT_PAR_MOD_VALUE_ID, 1)
    message($g0 & "," & $g1 & "," & $g_neg & "," & $g_oob & "," & $dead & "|" & $cust & "|" & $modv)
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z0 = tone_zone(&mut store, 0, 220.0, 0.5);
    z0.keys = 0..=127;
    let mut z1 = tone_zone(&mut store, 1, 880.0, 0.15);
    z1.keys = 0..=127;
    let mut plan = Plan::new(vec![z0, z1], 16);
    plan.groups = vec![Group::standard(), Group::standard()];
    plan.scripts = vec![compile_plan(src)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);

    let mut buf = vec![[0.0f32; 2]; 512];
    eng.process(&mut buf, &[note_on(0, 60)]);

    assert!(
        eng.unhandled_actions().is_empty(),
        "get_event_par_arr must leave zero unhandled actions: {:?}",
        eng.unhandled_actions()
    );
    assert_eq!(
        eng.last_message(),
        "0,1,0,0,0|4242|250000",
        "get_event_par_arr readback mismatch"
    );
    // Only group 1 (amp 0.15) should sound; group 0 (amp 0.5) was disallowed.
    let level = rms(&buf);
    assert!(
        level > 0.05 && level < 0.20,
        "only group 1 (amp 0.15) should sound when group 0 is disallowed, got rms={level}"
    );
}

/// Phase C Deliverable 4: `$ENGINE_PAR_INTMOD_FREQUENCY` must resolve curved (shaper-wrapped)
/// LFO routes (`Source::Shaped -> Source::Lfo`, as in Shreddage 3.5 vibrato) for set, get,
/// display text, and real audible tremolo rate changes.
#[test]
fn shaped_lfo_route_answers_intmod_frequency_and_changes_audio() {
    let make_engine = |store: &mut Store, freq_raw: i32| {
        let src = format!(
            r#"
on init
    set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, {freq_raw}, 0, 1, -1)
    declare $got := get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 0, 1, -1)
    declare @disp
    @disp := get_engine_par_disp($ENGINE_PAR_INTMOD_FREQUENCY, 0, 1, -1)
    message($got & "|" & @disp)
end on
"#
        );
        let mut z = tone_zone(store, 0, 440.0, 0.5);
        z.keys = 0..=127;
        let mut g = Group::standard();
        g.lfos.push(ir::Lfo {
            wave: ir::Wave::Sine,
            rate: ir::Rate::Hz(1.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        });
        g.shapers.push(ir::Transfer {
            source: ir::Source::Lfo(0),
            table: vec![0.0, 0.5, 1.0],
            stepped: false,
            smooth_s: 0.0,
        });
        g.mods.push(ir::Mod {
            slot: 1,
            name: "VIBRATO".into(),
            route: ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Pitch, 1.0).span(12.0),
            target: 0,
            bypass: false,
        });
        let mut plan = Plan::new(vec![z], 8);
        plan.groups = vec![g];
        plan.scripts = vec![compile_plan(&src)];
        Engine::new(Arc::new(plan), store.client(), RATE)
    };

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut slow = make_engine(&mut store, 100_000);
    let mut fast = make_engine(&mut store, 900_000);

    assert!(
        slow.unhandled_actions().is_empty() && fast.unhandled_actions().is_empty(),
        "curved LFO INTMOD_FREQUENCY must leave zero unhandled actions: slow={:?}, fast={:?}",
        slow.unhandled_actions(),
        fast.unhandled_actions()
    );
    assert!(
        slow.last_message().starts_with("100000|") && !slow.last_message().ends_with('|'),
        "slow curved LFO get/disp readback mismatch: {}",
        slow.last_message()
    );
    assert!(
        fast.last_message().starts_with("900000|") && !fast.last_message().ends_with('|'),
        "fast curved LFO get/disp readback mismatch: {}",
        fast.last_message()
    );

    let mut buf_slow = vec![[0.0f32; 2]; 4096];
    let mut buf_fast = vec![[0.0f32; 2]; 4096];
    slow.process(&mut buf_slow, &[note_on(0, 60)]);
    fast.process(&mut buf_fast, &[note_on(0, 60)]);
    let diff: f32 = buf_slow
        .iter()
        .zip(&buf_fast)
        .map(|(a, b)| (a[0] - b[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(
        diff > 0.05,
        "changing curved LFO INTMOD_FREQUENCY must audibly alter modulation waveform, max diff={diff}"
    );
}
