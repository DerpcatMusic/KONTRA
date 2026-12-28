//! KSP script runtime, callbacks, event/control/engine parameters,
//! multi-script bridges, timers, async/arrays, and Kontakt 8 parity proofs.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "integration tests assert loudly on fixture setup"
)]

mod common;

mod behavioral {
    use std::sync::Arc;

    use crate::common::{
        RATE,
        ksp::{build_multi_slot_engine, compile_plan as script_plan},
        off_at as note_off, on_at, pitch_bend, tone_zone,
    };
    use kontra_engine::{Engine, Event, Plan, Play, Timed, Zone};
    use kontra_stream::{Store, StoreConfig};

    fn sine_zone(store: &mut Store, group: u16) -> Zone {
        tone_zone(store, group, 440.0 + group as f32 * 220.0, 0.5)
    }

    fn build_engine(src: &str, groups: usize) -> (Store, Engine) {
        build_multi_slot_engine(&[src], groups)
    }

    fn note_on(at: u64, key: u8) -> Timed<Event> {
        on_at(at, key, 1.0)
    }

    fn render_rms(engine: &mut Engine, events: &[Timed<Event>], blocks: usize) -> f32 {
        let mut buf = vec![[0.0f32; 2]; 128];
        let mut sum_sq = 0.0f64;
        let mut count = 0usize;
        for b in 0..blocks {
            let evs = if b == 0 { events } else { &[] };
            engine.process(&mut buf, evs);
            for [l, r] in &buf {
                sum_sq += f64::from(*l) * f64::from(*l) + f64::from(*r) * f64::from(*r);
                count += 2;
            }
        }
        (sum_sq / count.max(1) as f64).sqrt() as f32
    }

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
    ///   to emit ordered D Major pitch classes and `get_scale_name(-1, 1)` to emit `"Maj"`;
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
    message(@long_n & "|" & @short_n & "|" & @glob_short & "|" & %c_maj[0] & %c_maj[1] & %c_maj[2] & %c_maj[4] & %c_maj[7] & "|" & %d_maj[0] & %d_maj[1] & %d_maj[2] & %d_maj[6] & %d_maj[11])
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
        // Both get_scale(1) and get_scale(-1) return root-relative intervals [0,2,4,5,7,9,11], then -1.
        assert_eq!(
            eng.last_message(),
            "Major|Maj|Maj|0247-1|02411-1",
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
        let (_s2, mut muted_group) =
            build_engine("on note\n  disallow_group($ALL_GROUPS)\nend on", 1);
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

    /// `play_note(.., -1)` from `on note` after a wait, once the parent key is
    /// already up, is refused (Kontakt returns 0) so it cannot sound to the end
    /// of the sample. With the key still held, the same note sounds.
    #[test]
    fn ksp_play_note_minus_one_after_key_up_plays_nothing() {
        let src = "on note\n  if ($EVENT_NOTE = 60)\n    ignore_event($EVENT_ID)\n    wait(100000)\n    play_note(72, 100, 0, -1)\n  end if\nend on";
        // Key up at 50 ms, before the 100 ms wait ends.
        let (_s0, mut released) = build_engine(src, 1);
        let r_released = render_rms(
            &mut released,
            &[note_on(0, 60), note_off(2400, 60)],
            240,
        );
        let (_s1, mut held) = build_engine(src, 1);
        let r_held = render_rms(&mut held, &[note_on(0, 60)], 240);
        assert!(
            r_held > 0.05,
            "held key: play_note(.., -1) must sound: {r_held}"
        );
        assert!(
            r_released < 1e-6,
            "play_note(.., -1) after key up must play nothing: {r_released}"
        );
    }
}

mod mir_mpe_and_meters {
    use std::f32::consts::TAU;
    use std::sync::Arc;

    use crate::common::{
        RATE, estimate_freq_hz, ksp::compile_plan_held_drop as compile_ksp, make_sample, on_ch,
    };
    use kontra_behaviour::mir;
    use kontra_engine::{
        Engine, Event, Group, Plan, Play, SampleTime, SavedZoneDesc, Timed, Zone,
        ir::{self, Filter, Pass, held_key},
    };
    use kontra_ksp::FIRST_UI_ID;
    use kontra_stream::{Store, StoreConfig};
    use kontra_voice::{Inharmonic, ModOsc, PERIOD, Quality, Read, Region, SIZE, Table, Warp};

    fn note_on_ch(at: u64, channel: u8, key: u8) -> Timed<Event> {
        on_ch(at, channel, key, 1.0)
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
        let tmp_path =
            std::env::temp_dir().join(format!("kontra_mir_kick_{}.raw", std::process::id()));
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
        assert_eq!(engine.komplete_ui_request(), Some("custom.qml"));
        assert_eq!(engine.komplete_ui_generation(), 1);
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
    fn load_komplete_ui_updates_generation_and_load_array_mode2_text_works_in_callbacks() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut script = compile_ksp(
            r#"
        on init
            declare !names[2]
            load_komplete_ui("init.qml")
            load_native_ui("entry.lua")
            load_array(!names, 2)
            message(!names[0] & ":" & !names[1])
        end on
        on note
            load_komplete_ui("note.qml")
            !names[0] := "dirty"
            load_array(!names, 2)
            message(!names[0] & ":" & !names[1])
        end on
        "#,
        );
        script.text_data = vec![(
            0,
            vec![
                kontra_vm::Text::from_str_cut("alpha").0,
                kontra_vm::Text::from_str_cut("beta").0,
            ],
        )];
        let mut plan = Plan::new(vec![], 4);
        plan.scripts = vec![script];
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(engine.stats().actions_unhandled, 0);
        assert_eq!(engine.komplete_ui_request(), Some("init.qml"));
        assert_eq!(engine.komplete_ui_generation(), 1);
        assert_eq!(engine.native_ui_request(), Some("entry.lua"));
        assert_eq!(engine.native_ui_generation(), 1);
        assert_eq!(engine.last_message(), "alpha:beta");

        let mut out = vec![[0.0f32; 2]; 128];
        engine.process(&mut out, &[note_on_ch(0, 0, 60)]);
        assert_eq!(engine.stats().actions_unhandled, 0);
        assert_eq!(engine.komplete_ui_request(), Some("note.qml"));
        assert_eq!(engine.komplete_ui_generation(), 2);
        assert_eq!(engine.last_message(), "alpha:beta");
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
}

mod callbacks_and_events {
    use std::sync::Arc;

    use crate::common::{RATE, ksp::build_multi_slot_engine, render, rms_f64 as rms, tone_zone};
    use kontra_engine::{
        Engine, Event, Group, GroupStart, HostNote, Plan, Play, Recall, RoundRobin, RrCounter,
        SampleTime, Timed,
    };
    use kontra_stream::{Store, StoreConfig};

    fn note_on(key: u8) -> Event {
        Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        }
    }

    fn cc(controller: u8, value: u8) -> Event {
        Event::midi1(0xB0, controller, value)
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
        let mut z0 = tone_zone(&mut store, 0, 440.0, 0.5);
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
        let mut z1 = tone_zone(&mut store, 1, 880.0, 0.5);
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
}

mod runtime_and_bridge {
    use std::sync::Arc;

    use crate::common::{
        RATE, cc_at as cc, ksp::compile_plan_held_drop as compile_plan, off_at as note_off, on_at,
        rms, tone_zone,
    };
    use kontra_engine::{
        Atom, Engine, EnginePar, Event, Group, MultiBridge, Plan, Play, ScriptPlan, Timed, files,
        ir,
    };
    use kontra_ksp::FIRST_UI_ID;
    use kontra_stream::{Store, StoreConfig};
    use kontra_vm::Text;

    fn note_on(at: u64, key: u8) -> Timed<Event> {
        on_at(at, key, 1.0)
    }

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
                route: ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Pitch, 1.0)
                    .span(12.0),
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
}

mod kontakt8_parity {
    use std::sync::Arc;

    use crate::common::{
        RATE, cc_at as cc, diff_rms, ksp::compile_plan, on_ch as note_on, rms_f64 as rms,
        tone_zone_named,
    };
    use kontra_engine::{Engine, Group, Plan, Zone, compute_mod_mask, ir};
    use kontra_ksp::FIRST_UI_ID;
    use kontra_stream::{Store, StoreConfig};

    fn tone_zone(store: &mut Store, name: &str, group: u32, freq_hz: f32, amp: f32) -> Zone {
        tone_zone_named(store, name, group as u16, freq_hz, amp)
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

        // The ordered D Major list starts with C#, D, E, F#.
        assert_eq!(eng.last_message(), "3:4:6");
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

    #[test]
    fn purge_group_all_groups_unpurges_72_dormant_groups_at_runtime_and_sounds() {
        const GROUPS: usize = 72;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut zones = Vec::with_capacity(GROUPS);
        let mut groups = Vec::with_capacity(GROUPS);
        let mut dormant = Vec::with_capacity(GROUPS);
        for g in 0..GROUPS {
            let mut z = crate::common::dc_zone(&mut store, &format!("grp_{g}"), 0.25, 48_000);
            z.group = g as u32;
            z.keys = (g as u8)..=(g as u8);
            zones.push(z);
            let mut gr = kontra_engine::Group::standard();
            gr.purged = true;
            groups.push(gr);
            dormant.push(kontra_engine::Dormant {
                group: g as u32,
                source: ir::Group::DEFAULT,
                samples: Vec::new(),
            });
        }
        let ksp = r#"
on init
    declare $id
    declare $async_status := -1
end on
on controller
    if ($CC_NUM = 20)
        if (%CC[20] > 63)
            $id := purge_group($ALL_GROUPS, 1)
        else
            $id := purge_group($ALL_GROUPS, 0)
        end if
    end if
end on
on async_complete
    if ($NI_ASYNC_ID = $id)
        $async_status := $NI_ASYNC_EXIT_STATUS
        message(get_purge_state(0) & ":" & get_purge_state(71) & ":" & $async_status)
    end if
end on
"#;
        let mut plan = Plan::new(zones, 128);
        plan.groups = groups;
        plan.dormant = Arc::new(dormant);
        plan.scripts = vec![compile_plan(ksp)];
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);

        // Initially all 72 groups are purged: note on group 71 is silent.
        let mut silent = vec![[0.0f32; 2]; 256];
        engine.process(&mut silent, &[note_on(0, 0, 71, 1.0)]);
        assert!(
            rms(&silent) < 1e-6,
            "purged group 71 must be silent initially"
        );

        // Runtime CC 20 = 127 triggers `purge_group($ALL_GROUPS, 1)` across all 72 dormant groups.
        // Simulate a bounded ring that accepts at most 16 unpurges per drain call so overflow
        // waiters must remain queued and retry cleanly across multiple blocks without Exit::Failed.
        let mut buf = vec![[0.0f32; 2]; 64];
        engine.process(&mut buf, &[crate::common::cc_ch(256, 0, 20, 127)]);
        let mut queued = Vec::new();
        for _ in 0..8 {
            let mut batch = 0usize;
            engine.drain_unpurges(|u| {
                if batch < 16 {
                    batch += 1;
                    queued.push(u);
                    true
                } else {
                    false
                }
            });
            if queued.len() == GROUPS {
                break;
            }
        }
        assert_eq!(
            queued.len(),
            GROUPS,
            "all 72 dormant groups must drain across bounded ring retries without dropping waiters"
        );
        for u in queued {
            engine.unpurged(u, true);
        }
        // Pump one block so `on async_complete` fires.
        engine.process(&mut buf, &[]);
        assert_eq!(
            engine.last_message(),
            "1:1:1",
            "group 0 and group 71 must be unpurged with Exit::Done (1)"
        );

        // Now a note on group 71 must sound!
        let mut sounding = vec![[0.0f32; 2]; 256];
        engine.process(&mut sounding, &[note_on(384, 0, 71, 1.0)]);
        assert!(
            rms(&sounding) > 0.1,
            "group 71 must sound after purge_group($ALL_GROUPS, 1): rms={}",
            rms(&sounding)
        );
    }
}
