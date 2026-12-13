//! Wave 1 KSP P0 & P1 semantic parity behavioral proofs.
#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_engine::{
    Callbacks, Controls, Engine, EnginePar, EnginePars, Event, Group, GroupStart, HostNote, Plan,
    Play, Recall, Region, RoundRobin, RrCounter, SampleTime, ScriptPlan, Timed, Zone, ir,
};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;

fn tone_zone(store: &mut Store, group: u16, freq_hz: f32) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 96_000u64;
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|i| {
            let s = (std::f32::consts::TAU * freq_hz * i as f32 / RATE as f32).sin() * 0.5;
            s.to_le_bytes()
        })
        .collect();
    let key = BlobKey {
        file: format!("w1_tone_{group}_{freq_hz:.0}").into(),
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
    let by_id: Box<[Option<EnginePar>]> = script
        .symbols
        .iter()
        .map(|sym| {
            sym.eq_ignore_ascii_case("$ENGINE_PAR_VOLUME")
                .then_some(EnginePar::Volume)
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

fn note_on(key: u8) -> Event {
    Event::NoteOn {
        note: HostNote {
            port: 0,
            channel: 0,
            key,
            id: i32::from(key),
            clap: false,
        },
        velocity: 100.0 / 127.0,
        tune: 0.0,
    }
}

fn cc(controller: u8, value: u8) -> Event {
    Event::midi1(0xB0, controller, value)
}

fn render(engine: &mut Engine, events: &[Timed<Event>], frames: usize) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0f32; 2]; frames];
    engine.process(&mut out, events);
    out
}

fn rms(buf: &[[f32; 2]]) -> f64 {
    let sum: f64 = buf.iter().map(|f| f64::from(f[0]).powi(2)).sum();
    (sum / buf.len().max(1) as f64).sqrt()
}

fn build_multi_slot_engine(scripts: &[&str], groups: usize) -> (Store, Engine) {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zones: Vec<Zone> = (0..groups)
        .map(|g| tone_zone(&mut store, g as u16, 220.0 * (g as f32 + 1.0)))
        .collect();
    let mut plan = Plan::new(zones, 32);
    if groups > 0 {
        plan.groups = (0..groups)
            .map(|i| {
                let mut g = Group::standard();
                g.name = format!("G{i}");
                g
            })
            .collect();
    }
    plan.scripts = scripts.iter().map(|s| compile_plan(s)).collect();
    let engine = Engine::new(Arc::new(plan), store.client(), RATE);
    (store, engine)
}

#[test]
fn ksp1_invalid_group_index_is_noop_not_all_groups() {
    let src = r#"
on note
    if ($EVENT_NOTE = 60)
        disallow_group($NI_NOT_FOUND)
        disallow_group(99)
    end if
    if ($EVENT_NOTE = 62)
        disallow_group($ALL_GROUPS)
        allow_group($NI_NOT_FOUND)
        allow_group(99)
    end if
    if ($EVENT_NOTE = 64)
        disallow_group($ALL_GROUPS)
        allow_group(0)
    end if
end on
"#;
    // Key 60: invalid disallow_group must NOT silence all groups.
    let (_s, mut eng) = build_multi_slot_engine(&[src], 2);
    let out_60 = render(
        &mut eng,
        &[Timed {
            at: SampleTime(0),
            body: note_on(60),
        }],
        2048,
    );
    assert!(rms(&out_60) > 0.1, "invalid disallow_group must be a no-op");

    // Key 62: invalid allow_group after $ALL_GROUPS must NOT re-enable all groups.
    let (_s, mut eng) = build_multi_slot_engine(&[src], 2);
    let out_62 = render(
        &mut eng,
        &[Timed {
            at: SampleTime(0),
            body: note_on(62),
        }],
        2048,
    );
    assert!(rms(&out_62) < 1e-6, "invalid allow_group must be a no-op");

    // Key 64: valid allow_group(0) after $ALL_GROUPS plays group 0.
    let (_s, mut eng) = build_multi_slot_engine(&[src], 2);
    let out_64 = render(
        &mut eng,
        &[Timed {
            at: SampleTime(0),
            body: note_on(64),
        }],
        2048,
    );
    assert!(rms(&out_64) > 0.1, "valid allow_group(0) must sound");
}

#[test]
fn ksp2_note_controller_preserves_midi2_cc_512_and_dispatches_downstream_only() {
    let slot0 = r#"
on init
    declare @log0
end on
on note_controller
    @log0 := @log0 & "S0:" & $NC_NUM & ";"
    message(@log0)
end on
"#;
    let slot1 = r#"
on init
    set_note_controller($VNC_PITCH_BEND, 60, 1)
end on
on note
    set_note_controller($VNC_PITCH_BEND, 60, 12345)
    set_note_controller(300, 62, 6789)
end on
"#;
    let slot2 = r#"
on init
    declare @log2
end on
on note_controller
    @log2 := @log2 & "S2:" & $NC_NUM & ":" & $NC_NOTE & ":" & $NC_VALUE & ";"
    message(@log2)
end on
"#;
    let (_s, mut eng) = build_multi_slot_engine(&[slot0, slot1, slot2], 1);
    assert_eq!(
        eng.last_message(),
        "",
        "set_note_controller in on init must be rejected"
    );

    render(
        &mut eng,
        &[Timed {
            at: SampleTime(0),
            body: note_on(60),
        }],
        128,
    );
    let msg = eng.last_message();
    assert!(
        !msg.contains("S0:"),
        "earlier slot 0 must NOT receive note_controller from slot 1: {msg}"
    );
    assert_eq!(
        msg, "S2:512:60:12345;S2:300:62:6789;",
        "downstream slot 2 must receive $VNC_PITCH_BEND (512) & assignable CC 300 untruncated"
    );
}

#[test]
fn ksp3_note_off_honors_time_offset_and_cancels_play_note_duration() {
    let src = r#"
on controller
    if ($CC_NUM = 1)
        declare $id
        $id := play_note(60, 100, 0, 50000)
        note_off($id, 150000)
    end if
end on
on release
    message("REL")
end on
"#;
    let (_s, mut eng) = build_multi_slot_engine(&[src], 1);
    // Trigger CC 1 at t=0; render 90 ms (4320 frames) -> 50 ms duration MUST be cancelled!
    render(
        &mut eng,
        &[Timed {
            at: SampleTime(0),
            body: cc(1, 127),
        }],
        4320,
    );
    assert_eq!(
        eng.last_message(),
        "",
        "50 ms play_note duration should have been cancelled by 150 ms note_off"
    );
    assert!(
        eng.active_voices() > 0,
        "note must still be sounding at 90 ms"
    );

    // Render another 100 ms (to 190 ms total) -> 150 ms delayed note_off must have fired!
    render(&mut eng, &[], 4800);
    assert_eq!(
        eng.last_message(),
        "REL",
        "150 ms delayed note_off must fire on release"
    );
}

#[test]
fn ksp4_multi_script_set_midi_chains_through_downstream_slots() {
    let slot0 = r#"
on midi_in
    if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON and $MIDI_BYTE_1 = 60)
        ignore_event($EVENT_ID)
        set_midi(0, $MIDI_COMMAND_NOTE_ON, 60, 100)
    end if
end on
"#;
    let slot1 = r#"
on midi_in
    if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON)
        set_event_par($EVENT_ID, $EVENT_PAR_MIDI_BYTE_1, $MIDI_BYTE_1 + 7)
    end if
end on
"#;
    let slot2 = r#"
on midi_in
    if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON)
        message("S2:" & $MIDI_BYTE_1)
    end if
end on
"#;
    let (_s, mut eng) = build_multi_slot_engine(&[slot0, slot1, slot2], 0);
    let mut emitted = Vec::new();
    eng.midi_in(note_on(60), &mut |e| emitted.push(e));
    assert_eq!(emitted.len(), 1);
    match emitted[0] {
        Event::NoteOn { note, .. } => assert_eq!(
            note.key, 67,
            "slot 0 set_midi(60) must be transposed +7 by downstream slot 1"
        ),
        other => panic!("expected NoteOn, got {other:?}"),
    }
    assert_eq!(eng.last_message(), "S2:67");
}

#[test]
fn ksp5_mir_key_constants_and_dynamic_bar_start_position() {
    let src = r#"
on init
    message("KEYS:" & $NI_DETECT_KEY_C_MAJOR & ":" & $NI_DETECT_KEY_CSHARP_MAJOR & ":" & $NI_DETECT_KEY_FSHARP_MAJOR & ":" & $NI_DETECT_KEY_INVALID)
end on
on controller
    message("BAR:" & $NI_BAR_START_POSITION)
end on
"#;
    let (_s, mut eng) = build_multi_slot_engine(&[src], 1);
    assert_eq!(eng.last_message(), "KEYS:0:1:6:-1");

    // 4/4 at 5.5 quarters -> bar 2 starts at 4 * 960 = 3840 ticks.
    eng.set_transport(Play::Running, 5.5, (4, 4));
    render(
        &mut eng,
        &[Timed {
            at: SampleTime(0),
            body: cc(1, 64),
        }],
        64,
    );
    assert_eq!(eng.last_message(), "BAR:3840");

    // 3/4 at 4.0 quarters -> bar 2 starts at 3 * 960 = 2880 ticks.
    eng.set_transport(Play::Running, 4.0, (3, 4));
    render(
        &mut eng,
        &[Timed {
            at: SampleTime(0),
            body: cc(1, 65),
        }],
        64,
    );
    assert_eq!(eng.last_message(), "BAR:2880");
}

#[test]
fn ksp6_wait_ticks_tempo_slowdown_does_not_wake_early() {
    let src = r#"
on controller
    if ($CC_NUM = 1)
        wait_ticks(960)
        message("WOKE")
    end if
end on
"#;
    let (_s, mut eng) = build_multi_slot_engine(&[src], 1);
    eng.set_tempo(120.0); // 960 ticks = 500 ms = 24,000 frames

    // Start wait_ticks(960) and advance 100 ms (4,800 frames -> ~192 ticks elapsed, ~768 remaining).
    render(
        &mut eng,
        &[Timed {
            at: SampleTime(0),
            body: cc(1, 127),
        }],
        4_800,
    );
    // Slow tempo to 60 BPM: remaining 768 ticks now take 800 ms (38,400 frames -> wakes around 900 ms total).
    eng.set_tempo(60.0);

    // Advance 500 ms (to 600 ms total, well past the old 500 ms wake time!)
    render(&mut eng, &[], 24_000);
    assert_eq!(
        eng.last_message(),
        "",
        "wait_ticks must NOT wake at old 500 ms time after tempo slowed down"
    );

    // Advance another 400 ms (to 1000 ms total) -> must have woken now.
    render(&mut eng, &[], 19_200);
    assert_eq!(eng.last_message(), "WOKE");
}

#[test]
fn ksp6_non_note_group_mask_preserved_across_wait() {
    let src = r#"
on controller
    if ($CC_NUM = 1)
        disallow_group($ALL_GROUPS)
        allow_group(1)
        wait(20000)
        message("AFFECTED:" & num_elements(%GROUPS_AFFECTED) & ":" & %GROUPS_AFFECTED[0])
    end if
    if ($CC_NUM = 2)
        allow_group($ALL_GROUPS)
    end if
end on
"#;
    let (_s, mut eng) = build_multi_slot_engine(&[src], 2);
    // CC 1 disallows all except group 1, then waits 20 ms (960 frames).
    // At 5 ms (240 frames), CC 2 runs another non-note callback that allows all groups.
    render(
        &mut eng,
        &[
            Timed {
                at: SampleTime(0),
                body: cc(1, 127),
            },
            Timed {
                at: SampleTime(240),
                body: cc(2, 127),
            },
        ],
        2048,
    );
    assert_eq!(
        eng.last_message(),
        "AFFECTED:1:1",
        "CC 2 must not clobber CC 1's per-coroutine group mask across wait()"
    );
}

#[test]
fn ksp6_real_mod_polyphonic_init_and_non_note_poly_isolation() {
    let src = r#"
on init
    declare ~a := 4.5 mod 2.0
    declare ~b := -4.5 mod 2.0
    declare polyphonic $pi := -1
    declare polyphonic ~pf := 2.5
    declare @notes
    declare @ccs
    message("MOD:" & real_to_int(~a * 100.0) & ":" & real_to_int(~b * 100.0))
end on
on note
    @notes := @notes & $pi & ":" & real_to_int(~pf * 10.0) & ";"
    $pi := $EVENT_NOTE
    message(@notes)
end on
on controller
    declare polyphonic $tag
    $tag := $CC_NUM
    wait(10000)
    @ccs := @ccs & $CC_NUM & "=" & $tag & ";"
    message(@ccs)
end on
"#;
    let (_s, mut eng) = build_multi_slot_engine(&[src], 1);
    assert_eq!(eng.last_message(), "MOD:50:-50");

    // Two distinct notes both start with initialized polyphonic values (-1 and 2.5).
    render(
        &mut eng,
        &[
            Timed {
                at: SampleTime(0),
                body: note_on(60),
            },
            Timed {
                at: SampleTime(64),
                body: note_on(64),
            },
        ],
        256,
    );
    assert_eq!(
        eng.last_message(),
        "-1:25;-1:25;",
        "both notes must observe polyphonic initializer"
    );

    // Two concurrent waiting non-note callbacks must not alias polyphonic cells.
    render(
        &mut eng,
        &[
            Timed {
                at: SampleTime(0),
                body: cc(10, 100),
            },
            Timed {
                at: SampleTime(100),
                body: cc(20, 100),
            },
        ],
        2048,
    );
    assert_eq!(
        eng.last_message(),
        "10=10;20=20;",
        "concurrent waiting non-note callbacks must have isolated polyphonic cells"
    );
}

#[test]
fn ksp6_get_event_ids_excludes_ignored_and_zero_fills_tail() {
    let src = r#"
on note
    if ($EVENT_NOTE = 60)
        ignore_event($EVENT_ID)
    end if
end on
on controller
    declare %ids[5] := (99, 99, 99, 99, 99)
    get_event_ids(%ids)
    message("IDS:" & %ids[0] & ":" & %ids[1] & ":" & %ids[2] & ":" & %ids[3] & ":" & %ids[4])
end on
"#;
    let (_s, mut eng) = build_multi_slot_engine(&[src], 1);
    render(
        &mut eng,
        &[
            Timed {
                at: SampleTime(0),
                body: note_on(60),
            },
            Timed {
                at: SampleTime(10),
                body: note_on(64),
            },
            Timed {
                at: SampleTime(20),
                body: cc(1, 127),
            },
        ],
        256,
    );
    let msg = eng.last_message();
    let parts: Vec<i32> = msg
        .strip_prefix("IDS:")
        .expect("IDS message")
        .split(':')
        .map(|s| s.parse().unwrap())
        .collect();
    assert!(parts[0] > 0, "live note 64 ID must be in slot 0: {parts:?}");
    assert_eq!(
        &parts[1..],
        &[0, 0, 0, 0],
        "ignored note must be excluded and entire tail must be zero-filled: {parts:?}"
    );
}

#[test]
fn ksp6_event_par_output_type_index_and_writable_midi_channel() {
    let src = r#"
on note
    set_event_par($EVENT_ID, $EVENT_PAR_MIDI_CHANNEL, 21)
    redirect_output($EVENT_ID, $OUTPUT_TYPE_MASTER_OUT, 2)
    declare $ch := get_event_par($EVENT_ID, $EVENT_PAR_MIDI_CHANNEL)
    declare $ot := get_event_par($EVENT_ID, $EVENT_PAR_OUTPUT_TYPE)
    declare $oi := get_event_par($EVENT_ID, $EVENT_PAR_OUTPUT_INDEX)
    redirect_output($EVENT_ID, $OUTPUT_TYPE_AUX_OUT, 1)
    declare $ot2 := get_event_par($EVENT_ID, $EVENT_PAR_OUTPUT_TYPE)
    declare $oi2 := get_event_par($EVENT_ID, $EVENT_PAR_OUTPUT_INDEX)
    message("EV:" & $ch & ":" & $ot & ":" & $oi & ":" & $ot2 & ":" & $oi2)
end on
"#;
    let (_s, mut eng) = build_multi_slot_engine(&[src], 1);
    render(
        &mut eng,
        &[Timed {
            at: SampleTime(0),
            body: note_on(60),
        }],
        128,
    );
    assert_eq!(eng.last_message(), "EV:21:1:2:2:1");
}

#[test]
fn ksp6_no_sys_script_group_start_bypasses_round_robin() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let mut z0 = tone_zone(&mut store, 0, 440.0);
    z0.start = vec![(
        kontra_engine::ir::Join::And,
        kontra_engine::Atom::RoundRobin(RoundRobin {
            counter: RrCounter::Global,
            position: 0,
            length: 2,
            no_repeat: false,
            random: false,
            release_redraws: false,
        }),
    )];
    let mut z1 = tone_zone(&mut store, 1, 880.0);
    z1.start = vec![(
        kontra_engine::ir::Join::And,
        kontra_engine::Atom::RoundRobin(RoundRobin {
            counter: RrCounter::Global,
            position: 1,
            length: 2,
            no_repeat: false,
            random: false,
            release_redraws: false,
        }),
    )];

    // System mode: only 1 of the 2 RR groups plays on the first note.
    let mut plan_sys = Plan::new(vec![z0.clone(), z1.clone()], 8);
    plan_sys.groups = vec![Group::standard(), Group::standard()];
    let mut eng_sys = Engine::new(Arc::new(plan_sys), store.client(), RATE);
    render(
        &mut eng_sys,
        &[Timed {
            at: SampleTime(0),
            body: note_on(60),
        }],
        256,
    );
    assert_eq!(eng_sys.active_voices(), 1);

    // Scripted mode (SET_CONDITION(NO_SYS_SCRIPT_GROUP_START)): RR is bypassed, both play.
    let mut plan_scr = Plan::new(vec![z0, z1], 8);
    plan_scr.groups = vec![Group::standard(), Group::standard()];
    plan_scr.group_start = GroupStart::Scripted;
    let mut eng_scr = Engine::new(Arc::new(plan_scr), store.client(), RATE);
    render(
        &mut eng_scr,
        &[Timed {
            at: SampleTime(0),
            body: note_on(60),
        }],
        256,
    );
    assert_eq!(eng_scr.active_voices(), 2);
}

#[test]
fn ksp10_set_snapshot_type_preserves_full_0_to_3_range() {
    assert_eq!(Recall::of_type(0), Recall::Restart);
    assert_eq!(Recall::of_type(1), Recall::Keep);
    assert_eq!(Recall::of_type(2), Recall::RestartKspOnly);
    assert_eq!(Recall::of_type(3), Recall::KeepKspOnly);
    assert!(!Recall::of_type(0).keeps_state() && !Recall::of_type(0).ksp_only());
    assert!(Recall::of_type(1).keeps_state() && !Recall::of_type(1).ksp_only());
    assert!(!Recall::of_type(2).keeps_state() && Recall::of_type(2).ksp_only());
    assert!(Recall::of_type(3).keeps_state() && Recall::of_type(3).ksp_only());
}
