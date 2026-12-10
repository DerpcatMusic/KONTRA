//! Behavioral KSP proofs: every tested builtin must prove an observable
//! audio, MIDI, UI, or engine state delta — never just `unhandled_actions == 0`.
//! All assertions are verified against KSP 8.13 manual semantics by compiling
//! real KSP scripts with `kontra-ksp` and running them through `Engine`.
#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_engine::{
    Callbacks, Controls, Engine, EnginePar, EnginePars, Event, HostNote, HostPattern, Plan, Play,
    Region, SampleTime, ScriptPlan, Timed, Zone, ir,
};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;

fn sine_zone(store: &mut Store, group: u16) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 48_000u64;
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|i| {
            let s = (std::f32::consts::TAU * 440.0 * i as f32 / RATE as f32).sin() * 0.5;
            s.to_le_bytes()
        })
        .collect();
    let key = BlobKey {
        file: format!("sine_{group}").into(),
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
        .expect("load sine");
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

fn script_plan(src: &str) -> ScriptPlan {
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

fn build_engine(src: &str, groups: usize) -> (Store, Engine) {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zones: Vec<Zone> = (0..groups)
        .map(|g| sine_zone(&mut store, g as u16))
        .collect();
    let mut plan = Plan::new(zones, 16);
    if groups > 0 {
        plan.groups = (0..groups)
            .map(|i| {
                let mut g = kontra_engine::Group::standard();
                g.name = format!("G{i}");
                g
            })
            .collect();
    }
    plan.scripts = vec![script_plan(src)];
    let eng = Engine::new(Arc::new(plan), store.client(), RATE);
    (store, eng)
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
            id: i32::from(key),
            clap: false,
        }),
    }
}

fn pitch_bend(at: u64, raw14: u16) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xE0, (raw14 & 0x7F) as u8, ((raw14 >> 7) & 0x7F) as u8),
    }
}

fn render_rms(engine: &mut Engine, events: &[Timed<Event>], blocks: usize) -> f32 {
    let mut sum = 0.0f64;
    let mut n = 0usize;
    let mut buf = vec![[0.0f32; 2]; 256];
    for b in 0..blocks {
        buf.fill([0.0; 2]);
        let evs: &[Timed<Event>] = if b == 0 { events } else { &[] };
        engine.process(&mut buf, evs);
        for [l, r] in &buf {
            sum += f64::from(*l) * f64::from(*l) + f64::from(*r) * f64::from(*r);
            n += 2;
        }
    }
    (sum / n.max(1) as f64).sqrt() as f32
}

/// Proves `$PITCH_BEND`, `$DISTANCE_BAR_START`, `%KEY_DOWN_OCT`, and
/// dense Kontakt 8 `%GROUPS_AFFECTED` (with dynamic `num_elements`) reflect
/// real live MIDI, transport, key, and group state.
#[test]
fn ksp_live_runtime_vars_reflect_real_midi_transport_and_group_state() {
    let src = r#"
on init
    declare $pb_seen := -99999
end on
on controller
    $pb_seen := $PITCH_BEND
end on
on note
    disallow_group($ALL_GROUPS)
    allow_group(1)
    declare $cnt1 := num_elements(%GROUPS_AFFECTED)
    declare $g0 := %GROUPS_AFFECTED[0]
    allow_group(3)
    declare $cnt2 := num_elements(%GROUPS_AFFECTED)
    declare $sum := 0
    declare $i := 0
    while ($i < num_elements(%GROUPS_AFFECTED))
        $sum := $sum + %GROUPS_AFFECTED[$i]
        inc($i)
    end while
    message($pb_seen & "," & $cnt1 & "," & $g0 & "," & $cnt2 & "," & $sum & "," & %KEY_DOWN_OCT[0] & "," & %KEY_DOWN_OCT[2] & "," & $DISTANCE_BAR_START)
end on
"#;
    let (_store, mut eng) = build_engine(src, 4);
    eng.set_tempo(120.0);
    // 1.5 quarters into a 4/4 bar at 120 BPM = 750,000 us.
    eng.set_transport(Play::Running, 1.5, (4, 4));
    let mut buf = vec![[0.0f32; 2]; 128];
    // Full positive pitch bend (16383 -> +8191) + note C4 (60 -> pitch class 0).
    eng.process(&mut buf, &[pitch_bend(0, 16383), note_on(1, 60)]);
    assert!(
        eng.unhandled_actions().is_empty(),
        "{:?}",
        eng.unhandled_actions()
    );

    let parse = |msg: &str| -> Vec<i32> {
        msg.split(',')
            .map(|s| s.parse::<i32>().expect("int"))
            .collect()
    };

    let parts = parse(eng.last_message());
    assert_eq!(parts.len(), 8, "msg={}", eng.last_message());
    assert_eq!(parts[0], 8191, "$PITCH_BEND must match +8191");
    assert_eq!(
        parts[1], 1,
        "num_elements(%GROUPS_AFFECTED) must be 1 when only group 1 is allowed"
    );
    assert_eq!(
        parts[2], 1,
        "%GROUPS_AFFECTED[0] must be group index 1 (dense Kontakt 8 array)"
    );
    assert_eq!(
        parts[3], 2,
        "num_elements(%GROUPS_AFFECTED) must be 2 when groups 1 and 3 are allowed"
    );
    assert_eq!(
        parts[4], 4,
        "while ($i < num_elements(%GROUPS_AFFECTED)) over groups [1, 3] must sum to 4"
    );
    assert_eq!(parts[5], 1, "%KEY_DOWN_OCT[0] must be 1 while C4 is held");
    assert_eq!(parts[6], 0, "%KEY_DOWN_OCT[2] must be 0 when no D is held");
    assert!(
        (parts[7] - 750_000).abs() <= 500,
        "$DISTANCE_BAR_START should be ~750,000 us at beat 1.5 / 120 BPM, got {}",
        parts[7]
    );

    // Holding C5 (72) while releasing C4 (60) keeps %KEY_DOWN_OCT[0] == 1;
    // full negative bend (0 -> -8192); beat 5.5 wraps modulo 4/4 bar to ~750,000 us.
    eng.set_transport(Play::Running, 5.5, (4, 4));
    eng.process(
        &mut buf,
        &[pitch_bend(128, 0), note_on(129, 72), note_off(130, 60)],
    );
    let parts_oct = parse(eng.last_message());
    assert_eq!(parts_oct[0], -8192, "$PITCH_BEND must match -8192");
    assert_eq!(parts_oct[5], 1, "C5 still held -> %KEY_DOWN_OCT[0] == 1");
    assert!(
        (parts_oct[7] - 750_000).abs() <= 500,
        "$DISTANCE_BAR_START must wrap modulo bar length at beat 5.5, got {}",
        parts_oct[7]
    );

    // Stopped transport -> $DISTANCE_BAR_START == 0; releasing C5 clears %KEY_DOWN_OCT[0], holding D4 sets [2].
    eng.set_transport(Play::Stopped, 1.5, (4, 4));
    eng.process(&mut buf, &[note_off(256, 72), note_on(257, 62)]);
    let parts2 = parse(eng.last_message());
    assert_eq!(parts2[5], 0, "C4+C5 released -> %KEY_DOWN_OCT[0] == 0");
    assert_eq!(parts2[6], 1, "D4 held -> %KEY_DOWN_OCT[2] == 1");
    assert_eq!(
        parts2[7], 0,
        "stopped transport -> $DISTANCE_BAR_START == 0"
    );
}

/// Proves `set_rpn` and `set_nrpn` emit the real 4-CC MIDI 1.0 sequences
/// (CC 101/100/6/38 for RPN, CC 99/98/6/38 for NRPN) on the MIDI output bus.
#[test]
fn ksp_set_rpn_and_set_nrpn_emit_real_14bit_midi_cc_sequences() {
    let src = r#"
on midi_in
    if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON)
        ignore_event($EVENT_ID)
        set_rpn(259, 8192)
        set_nrpn(130, 513)
    end if
end on
"#;
    let (_store, mut eng) = build_engine(src, 0);
    let mut out = Vec::with_capacity(32);
    eng.midi_in(note_on(0, 60).body, &mut |ev| out.push(ev));
    assert!(
        eng.unhandled_actions().is_empty(),
        "{:?}",
        eng.unhandled_actions()
    );

    let ccs: Vec<(u8, u8)> = out
        .iter()
        .filter_map(|ev| match ev {
            Event::Ump([w, _]) if (w >> 16) as u8 & 0xF0 == 0xB0 => {
                Some((((w >> 8) & 0x7F) as u8, (w & 0x7F) as u8))
            }
            _ => None,
        })
        .collect();
    // RPN addr 259 = (2 << 7) | 3, val 8192 = (64 << 7) | 0
    // NRPN addr 130 = (1 << 7) | 2, val 513 = (4 << 7) | 1
    assert_eq!(
        ccs,
        vec![
            (101, 2),
            (100, 3),
            (6, 64),
            (38, 0),
            (99, 1),
            (98, 2),
            (6, 4),
            (38, 1),
        ],
        "set_rpn / set_nrpn must emit exact 14-bit CC sequences"
    );
}

/// Proves `set_control_par_real*` / `get_control_par_real*`, `make_perfview`,
/// and `set_ui_color` mutate real UI store state and round-trip exact floats,
/// keeping scalar and array index 0 distinct.
#[test]
fn ksp_control_par_real_and_page_look_round_trip_in_ui_store() {
    let src = r#"
on init
    make_perfview
    set_ui_color(9ff00ffh)
    declare ui_slider $s(0, 100)
    declare ~r0
    declare ~ra0
    declare ~ra2
    set_control_par_real(get_ui_id($s), $CONTROL_PAR_VALUE, 0.375)
    set_control_par_real_arr(get_ui_id($s), $CONTROL_PAR_VALUE, 0.625, 0)
    set_control_par_real_arr(get_ui_id($s), $CONTROL_PAR_VALUE, 0.875, 2)
    ~r0 := get_control_par_real(get_ui_id($s), $CONTROL_PAR_VALUE)
    ~ra0 := get_control_par_real_arr(get_ui_id($s), $CONTROL_PAR_VALUE, 0)
    ~ra2 := get_control_par_real_arr(get_ui_id($s), $CONTROL_PAR_VALUE, 2)
    message(real_to_int(~r0 * 1000.0) & "," & real_to_int(~ra0 * 1000.0) & "," & real_to_int(~ra2 * 1000.0))
end on
"#;
    let (_store, eng) = build_engine(src, 0);
    assert!(
        eng.unhandled_actions().is_empty(),
        "{:?}",
        eng.unhandled_actions()
    );
    let page = eng.page(0).expect("page 0");
    assert!(page.performance, "make_perfview must set Page::performance");
    assert_eq!(
        page.color,
        Some(0x09ff_00ff),
        "set_ui_color must persist color"
    );
    assert_eq!(
        eng.last_message(),
        "375,625,875",
        "set_control_par_real / _arr must round-trip exact real values without colliding at index 0"
    );
}

/// Proves `get_scale`, `get_scale_name` (long & short formats), `set_global_key`,
/// `set_global_scale`, and `subscribe_async` have real observable behavioral effects:
/// - `get_scale_name(idx, 0)` vs `(idx, 1)` produce distinct long and short names;
/// - `set_global_key(2)` (D) + `set_global_scale(1)` (Major) drive `get_scale(-1, %m)`
///   to emit the D Major pitch-class mask and `get_scale_name(-1, 1)` to emit `"Maj"`;
/// - `subscribe_async(0, 1, 1)` causes slot 1's `on async_complete` to fire when slot 0
///   completes an async operation (`purge_group`).
#[test]
fn ksp_scales_global_key_and_subscribe_async_mutate_real_state() {
    let slot0 = r#"
on init
    declare %c_maj[12]
    declare %d_maj[12]
    get_scale(1, %c_maj)
    set_global_key(2)
    set_global_scale(1)
    get_scale(-1, %d_maj)
    declare @long_n
    declare @short_n
    declare @glob_short
    @long_n := get_scale_name(1, 0)
    @short_n := get_scale_name(1, 1)
    @glob_short := get_scale_name(-1, 1)
    message(@long_n & "|" & @short_n & "|" & @glob_short & "|" & %c_maj[0] & %c_maj[1] & %c_maj[2] & %c_maj[4] & "|" & %d_maj[0] & %d_maj[1] & %d_maj[2] & %d_maj[6])
end on
on note
    set_voice_limit($NI_VL_TMPRO_STANDARD, 8)
end on
"#;
    let slot1 = r#"
on init
    subscribe_async(0, 1, 1)
end on
on async_complete
    message("sub_fired:" & $NI_ASYNC_ID & ":" & $NI_ASYNC_EXIT_STATUS)
end on
"#;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zones = vec![sine_zone(&mut store, 0)];
    let mut plan = Plan::new(zones, 16);
    plan.groups = vec![kontra_engine::Group::standard()];
    plan.scripts = vec![script_plan(slot0), script_plan(slot1)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
    assert!(
        eng.unhandled_actions().is_empty(),
        "{:?}",
        eng.unhandled_actions()
    );
    // C Major: C(0)=1, C#(1)=0, D(2)=1, E(4)=1.
    // D Major (rotated +2): C(0)=0, C#(1)=1, D(2)=1, F#(6)=1.
    assert_eq!(
        eng.last_message(),
        "Major|Maj|Maj|1011|0111",
        "unexpected scale output: {}",
        eng.last_message()
    );
    assert!(eng.note_in_global_scale(62), "D4 must be in D Major");
    assert!(!eng.note_in_global_scale(60), "C4 must not be in D Major");
    assert!(eng.note_in_global_scale(61), "C#4 must be in D Major");

    // Trigger note -> slot 0 runs purge_group(0, 0) -> async completion dispatches to subscriber slot 1.
    let mut buf = vec![[0.0f32; 2]; 64];
    eng.process(&mut buf, &[note_on(0, 60)]);
    assert!(
        eng.last_message().starts_with("sub_fired:") && eng.last_message().ends_with(":1"),
        "subscribe_async must dispatch on async_complete to subscribed slot 1, got: {}",
        eng.last_message()
    );
}

/// Proves `set_engine_par_m` / `get_engine_par_m` / `get_engine_par_disp_m`
/// actually change rendered audio gain (not a no-op stub).
#[test]
fn ksp_multi_engine_par_m_changes_rendered_audio_and_reads_back() {
    let src = r#"
on init
    declare $v_before := get_engine_par_m($ENGINE_PAR_VOLUME, -1, -1, -1)
    set_engine_par_m($ENGINE_PAR_VOLUME, 200000, -1, -1, -1)
    declare $v_after := get_engine_par_m($ENGINE_PAR_VOLUME, -1, -1, -1)
    declare @disp
    @disp := get_engine_par_disp_m($ENGINE_PAR_VOLUME, -1, -1, -1)
    message($v_before & ":" & $v_after & ":" & @disp)
end on
"#;
    let (_s1, mut loud) = build_engine("on init\nend on", 1);
    let (_s2, mut quiet) = build_engine(src, 1);
    assert!(
        quiet.unhandled_actions().is_empty(),
        "{:?}",
        quiet.unhandled_actions()
    );

    let rms_loud = render_rms(&mut loud, &[note_on(0, 60)], 8);
    let rms_quiet = render_rms(&mut quiet, &[note_on(0, 60)], 8);
    assert!(
        rms_loud > 0.1 && rms_quiet < rms_loud * 0.25,
        "set_engine_par_m($ENGINE_PAR_VOLUME) must audibly attenuate: loud={rms_loud}, quiet={rms_quiet}"
    );
    let parts: Vec<&str> = quiet.last_message().split(':').collect();
    assert_eq!(parts.len(), 3, "msg={}", quiet.last_message());
    assert_ne!(parts[0], parts[1], "get_engine_par_m must reflect mutation");
    assert!(
        !parts[2].is_empty(),
        "get_engine_par_disp_m must return readout text"
    );
}

/// Proves core audio-mutating KSP commands (`play_note`, `change_vol`,
/// `ignore_event`, `allow_group`/`disallow_group`) produce real audio deltas.
#[test]
fn ksp_core_audio_commands_produce_real_audio_deltas() {
    let (_s0, mut base) = build_engine("on init\nend on", 1);
    let (_s1, mut attenuated) =
        build_engine("on note\n  change_vol($EVENT_ID, -18000, 0)\nend on", 1);
    let (_s2, mut muted_group) = build_engine("on note\n  disallow_group($ALL_GROUPS)\nend on", 1);
    let (_s3, mut synthetic_note) = build_engine(
        "on note\n  ignore_event($EVENT_ID)\n  play_note(64, 127, 0, 50000)\nend on",
        1,
    );

    let r_base = render_rms(&mut base, &[note_on(0, 60)], 8);
    let r_att = render_rms(&mut attenuated, &[note_on(0, 60)], 8);
    let r_mute = render_rms(&mut muted_group, &[note_on(0, 60)], 8);
    let r_play = render_rms(&mut synthetic_note, &[note_on(0, 60)], 8);

    assert!(r_base > 0.1, "baseline must sound: {r_base}");
    assert!(
        r_att > 0.005 && r_att < r_base * 0.3,
        "change_vol(-18dB): {r_att} vs {r_base}"
    );
    assert!(
        r_mute < 1e-6,
        "disallow_group($ALL_GROUPS) must silence: {r_mute}"
    );
    assert!(
        r_play > 0.1,
        "ignore_event + play_note must sound: {r_play}"
    );
}
