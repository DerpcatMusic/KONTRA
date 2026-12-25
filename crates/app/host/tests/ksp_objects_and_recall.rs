//! KSP MIDI objects, sample detections, user zones, file selector, runtime context, and snapshot recall tests.
#![cfg(test)]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

mod support;

mod objects_and_zones {
    use std::sync::Arc;

    use kontra_engine::{Engine, Event, Plan, SampleTime, Timed};
    use kontra_stream::{Store, StoreConfig};

    use super::support::{
        RATE, dc_zone as zone, engine_level as level, ksp_engine as engine, ksp_engine_plan,
        ksp_engine_with_files as engine_with_files, timed_bend as bend, timed_cc as cc,
        timed_off as off, timed_on as on, timed_pressure as pressure, wav_mono_i16_bytes,
    };

    /// `and` / `or` skip their right side once the left decides (Kontakt 8.13,
    /// tools/kontakt-oracle/probes/ksp/short_circuit.kspp): the guards here never
    /// read `%a[-1]`, and the right side runs when the left leaves it open.
    /// KSP manual (MIDI object): `mf_insert_file` in `on init` reads at once, a
    /// note off becomes the note's length, and the position marker walks the
    /// events in time order across tracks.
    #[test]
    fn a_midi_file_loads_in_init_and_the_marker_walks_its_events() {
        use kontra_engine::midi_file::{Area, Event, Smf, write};
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
        let note = |pos, key, length| Event {
            track: 0,
            pos,
            command: 0x90,
            byte1: key,
            byte2: 100,
            length,
            ..Event::default()
        };
        let cc = Event {
            track: 1,
            pos: 10,
            command: 0xB0,
            byte1: 7,
            byte2: 90,
            ..Event::default()
        };
        let smf = Smf {
            events: vec![note(0, 60, 240), note(480, 62, 120), cc],
            division: 480,
            tracks: 2,
            area: Area::WHOLE,
        };
        std::fs::write(dir.join("t.mid"), write(&smf).unwrap()).unwrap();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = format!(
        "on init
            declare $a
            declare $b
            declare $c
            $a := mf_insert_file(\"{}/t.mid\", 0, 0, 0)
            mf_get_first(-1)
            $b := mf_get_id()
            mf_get_next(-1)
            $c := mf_get_pos()
            message(mf_get_num_tracks() & \" \" & $b & \" \" & $c & \" \" & mf_get_length() & \" \" & mf_get_byte_one() & \" \" & mf_get_last_filename())
        end on",
        dir.display()
    );
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine_with_files(&store, zones, &source);
        level(&mut e, &[]);
        // `t.mid` has division 480; `mf_insert_file` rescales ticks to 960 PPQ (10 -> 20).
        assert_eq!(e.last_message(), "2 2 20 0 7 t.mid");
        assert!(
            e.unhandled_actions().is_empty(),
            "{:?}",
            e.unhandled_actions()
        );
    }
    /// A load's `on persistence_changed` that loads a MIDI file, waits for it
    /// and works through loops between waits (a MIDI player reloading its
    /// patterns) is done before the first block: the note it gates sounds at
    /// once, not seconds later at a few loop turns a block.
    #[test]
    fn a_load_time_wait_chain_is_done_before_the_first_note() {
        use kontra_engine::midi_file::{Area, Event, Smf, write};
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
        let smf = Smf {
            events: vec![Event {
                command: 0x90,
                byte1: 60,
                byte2: 100,
                length: 240,
                ..Event::default()
            }],
            division: 480,
            tracks: 1,
            area: Area::WHOLE,
        };
        std::fs::write(dir.join("chain.mid"), write(&smf).unwrap()).unwrap();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = format!(
            "on init
            declare $ready
            declare $id := -1
            declare $i
            declare $j
        end on
        on persistence_changed
            $i := 0
            while ($i < 20)
                $id := mf_insert_file(\"{}/chain.mid\", 0, 0, 0)
                while ($id # -1)
                    wait(100)
                end while
                $j := 0
                while ($j < 50)
                    inc($j)
                end while
                inc($i)
            end while
            $ready := 1
        end on
        on async_complete
            if ($NI_ASYNC_ID = $id)
                $id := -1
            end if
        end on
        on note
            if ($ready = 0)
                ignore_event($EVENT_ID)
            end if
        end on",
            dir.display()
        );
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine_with_files(&store, zones, &source);
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    }
    /// Measured (Kontakt 8.13, probes/ksp/mf_at_edges.kspp): `mf_get_next_at`
    /// and `mf_get_prev_at` land on an event exactly at the position, so a
    /// player walking beats from tick 0 plays a chord on the beat.
    #[test]
    fn the_midi_marker_at_a_position_includes_an_event_there() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $a
            declare $b
            declare $n0
            declare $n50
            declare $p100
            mf_set_buffer_size(10)
            $a := mf_insert_event(0, 0, $MIDI_COMMAND_NOTE_ON, 60, 100)
            $b := mf_insert_event(0, 100, $MIDI_COMMAND_NOTE_ON, 62, 100)
            mf_get_next_at(0, 0)
            $n0 := mf_get_id()
            mf_get_next_at(0, 50)
            $n50 := mf_get_id()
            mf_get_prev_at(0, 100)
            $p100 := mf_get_id()
            mf_get_prev_at(0, 0)
            message($n0 & \" \" & $n50 & \" \" & $p100 & \" \" & mf_get_id())
        end on",
        );
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "2 3 3 2");
    }
    /// KSP manual: events are inserted into a buffer of inactive ones (a full
    /// buffer inserts nothing), inserting lowers the buffer size and removing
    /// raises it.
    #[test]
    fn the_midi_object_inserts_into_its_buffer() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
        &store,
        zones,
        "on init
            declare $a
            declare $b
            declare $c
            declare $d
            $a := mf_insert_event(0, 5, $MIDI_COMMAND_CC, 7, 100)
            mf_set_buffer_size(2)
            $a := mf_insert_event(0, 5, $MIDI_COMMAND_CC, 7, 100)
            $b := mf_insert_event(0, 6, $MIDI_COMMAND_CC, 7, 99)
            $c := mf_insert_event(0, 7, $MIDI_COMMAND_CC, 7, 98)
            mf_set_event_par($b, $EVENT_PAR_0, 42)
            mf_remove_event($a)
            $d := mf_get_buffer_size()
            message($a & \" \" & $b & \" \" & $c & \" \" & $d & \" \" & mf_get_event_par($b, $EVENT_PAR_0) & \" \" & mf_get_event_par($ALL_EVENTS, $EVENT_PAR_POS) & \" \" & mf_get_num_tracks())
        end on",
    );
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "2 3 0 1 42 6 1");
        assert!(
            e.unhandled_actions().is_empty(),
            "{:?}",
            e.unhandled_actions()
        );
    }
    /// A zone whose facts carry a one-second 440 Hz mono WAV, for the zone and
    /// detection commands.
    fn engine_with_tone_zone(store: &mut Store, source: &str) -> Engine {
        let tone: Vec<i16> = (0..44_100)
            .map(|i| (f64::from(i) * 440.0 * std::f64::consts::TAU / 44_100.0).sin() * 16_000.0)
            .map(|v| v as i16)
            .collect();
        engine_with_sample_zone(store, source, "tone440", &tone)
    }
    /// An engine whose one zone (all keys, root 69) plays `pcm`, 16-bit mono at
    /// 44.1 kHz, written to `<name>.wav`.
    fn engine_with_sample_zone(store: &mut Store, source: &str, name: &str, pcm: &[i16]) -> Engine {
        use kontra_engine::{SavedZoneDesc, ir};
        let (rate, frames) = (44_100u32, pcm.len() as u32);
        let wav = wav_mono_i16_bytes(rate, pcm, &[]);
        let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.wav"));
        // Tests run in parallel (threads and processes) and share this file: each writes its own
        // copy and renames it over, so no test reads one half-rewritten by another.
        let part = file.with_extension(format!(
            "wav.{}.{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&part, wav).unwrap();
        std::fs::rename(&part, &file).unwrap();
        let sample = ir::Sample {
            name: name.into(),
            file,
            offset: 0,
            len: None,
            channels: 1,
            frames: u64::from(frames),
            rate,
            keystream: None,
            raw: None,
        };
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let mut plan = Plan::new(vec![zone(store, 0.5, 0)], 16);
        plan.groups = vec![kontra_engine::Group::standard()];
        plan.push_saved_zone(
            SavedZoneDesc {
                id: 0,
                group: 0,
                keys: 0..=127,
                velocities: 1..=127,
                root: 69,
                start: 0,
                end: u64::from(frames),
                start_mod: 0,
                sample_rate: rate,
                volume_db: 0.0,
                pan: 0.0,
                tune_semitones: 0.0,
                key_fade: (0, 0),
                velocity_fade: (0, 0),
                sample_idx: None,
                custom_name: None,
                loops: &[ir::Loop {
                    start: 100,
                    end: 600,
                    crossfade: 20,
                    count: 3,
                    ..Default::default()
                }],
            },
            Some(Arc::new(sample)),
        );
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        Engine::new(Arc::new(plan), store.client(), RATE)
    }
    /// KSP manual (Zone Commands): `get_sample` names a zone's file, `get_zone_status`
    /// its state and `get_loop_par` a loop's numbers.
    #[test]
    fn a_script_reads_a_zones_sample_status_and_loop() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = engine_with_tone_zone(
        &mut store,
        "on init
            message(get_sample(0, $NI_FILE_NAME) & \" \" & get_sample(0, $NI_FILE_EXTENSION) & \" \" & get_zone_status(0) & \" \" & get_zone_status(9) & \" \" & get_loop_par(0, 0, $LOOP_PAR_LENGTH) & \" \" & get_loop_par(0, 0, $LOOP_PAR_COUNT) & \" \" & get_loop_par(0, 1, $LOOP_PAR_START))
        end on",
    );
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "tone440 wav 1 2 500 3 0");
        assert!(
            e.unhandled_actions().is_empty(),
            "{:?}",
            e.unhandled_actions()
        );
    }
    /// KSP manual (Music Information Retrieval): in `on init` a detection sets its
    /// variable at once; the pitch of a 440 Hz tone is MIDI note 69 and its peak is its level.
    #[test]
    fn detections_measure_a_zones_sample_in_init() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = engine_with_tone_zone(
            &mut store,
            "on init
            declare ~pitch
            declare ~peak
            declare $key
            declare $kind
            detect_pitch(0, ~pitch)
            detect_peak(0, ~peak)
            detect_key(0, $key)
            detect_sample_type(0, $kind)
            message(real_to_int(~pitch * 10.0) & \" \" & real_to_int(~peak) & \" \" & $kind)
        end on",
        );
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "690 -6 0");
    }
    /// Measured (Kontakt 8.13, probes/ksp/detect_tone.kspp, the same 1 s 440 Hz
    /// tone): in `on init` RMS -9.237 dB, BS.1770 loudness -9.961 LUFS (a mono
    /// sample counts once), peak -6.227 dB, pitch 69; a zone with no sample
    /// leaves the variable as it was; key 14 and tempo 120.
    #[test]
    fn detections_read_what_kontakt_reads_of_a_tone() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = engine_with_tone_zone(
            &mut store,
            "on init
            declare ~v := 5.0
            declare @out
            detect_rms(-1, ~v)
            @out := real_to_int(~v * 1000.0)
            detect_rms(0, ~v)
            @out := @out & \" \" & real_to_int(~v * 1000.0)
            detect_peak(0, ~v)
            @out := @out & \" \" & real_to_int(~v * 1000.0)
            detect_pitch(0, ~v)
            @out := @out & \" \" & real_to_int(~v * 1000.0)
            detect_tempo(0, ~v)
            @out := @out & \" \" & real_to_int(~v * 1000.0)
            declare $k
            detect_key(0, $k)
            @out := @out & \" \" & $k
            detect_loudness(0, ~v)
            message(@out & \" \" & real_to_int(~v * 1000.0))
        end on",
        );
        level(&mut e, &[]);
        let got = e.last_message();
        let (head, loudness) = got.rsplit_once(' ').unwrap();
        // Tempo 120 from the 1 s length, key 14 (D minor) from Kontakt's chroma
        // (docs/re/MIR.md).
        assert_eq!(head, "5000 -9237 -6227 69000 120000 14");
        // ponytail: within 0.1 LU; Kontakt's K-weighting at 44.1 kHz is one point off ours (-9.916).
        let loudness: i32 = loudness.parse().unwrap();
        assert!((loudness + 9961).abs() < 100, "{loudness}");
    }
    /// Kontakt 8.13.1 (probes/ksp/detect_laws.kspp, signals of detect_signals.py):
    /// detect_key reads the key's index, -1 under the level gate; detect_tempo
    /// follows the sample's length (2.5 s: 96; 0.75 s: 159.995), silent or not.
    #[test]
    fn detections_follow_kontakts_laws() {
        let chord = |freqs: &[f64], seconds: f64, amp: f64| -> Vec<i16> {
            (0..(seconds * 44_100.0) as usize)
                .map(|i| {
                    let t = i as f64 / 44_100.0;
                    let x: f64 = freqs
                        .iter()
                        .map(|f| (std::f64::consts::TAU * f * t).sin())
                        .sum();
                    (x * amp / freqs.len() as f64 * 32_767.0)
                        .round()
                        .clamp(-32_767.0, 32_767.0) as i16
                })
                .collect()
        };
        let signals = [
            (
                "c_major",
                chord(&[261.63, 329.63, 392.0], 4.0, 0.8),
                "0 120000",
            ),
            (
                "a_minor",
                chord(&[220.0, 261.63, 329.63], 4.0, 0.8),
                "21 120000",
            ),
            (
                "e_major",
                chord(&[329.63, 415.30, 493.88], 2.5, 0.8),
                "4 96000",
            ),
            ("quiet", chord(&[440.0], 1.0, 0.0005), "-1 120000"),
            ("tone_750ms", chord(&[440.0], 0.75, 0.5), "14 159995"),
        ];
        for (name, pcm, want) in signals {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let e = engine_with_sample_zone(
                &mut store,
                "on init
                declare ~v
                declare $k
                detect_key(0, $k)
                detect_tempo(0, ~v)
                message($k & \" \" & real_to_int(~v * 1000.0))
            end on",
                name,
                &pcm,
            );
            assert_eq!(e.last_message(), want, "{name}");
        }
    }
    /// The path of the tone `engine_with_tone_zone` writes, for a script to load.
    fn tone_path() -> String {
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("tone440.wav")
            .to_string_lossy()
            .replace('\\', "/")
    }
    /// Puts the engine's user zones' samples in, as the host does between ticks.
    fn attach_user_zones(e: &mut Engine, store: &mut Store, edits: &[kontra_engine::ZoneEdit]) {
        let mut plan = Plan::clone(e.plan());
        let done: Vec<_> = edits.iter().map(|x| (*x, x.apply(&mut plan))).collect();
        if let Some((grown, _)) =
            kontra_prepare::user_zones(&plan, store, &|s| kontra_stream::open(s))
        {
            plan = grown;
        }
        e.swap_plan(&mut Arc::new(plan), &done);
    }
    /// KSP manual (Zone Commands, user zones): `set_num_user_zones` makes zones
    /// after the saved ones (ids in `%NI_USER_ZONE_IDS`), `set_zone_par` clamps as
    /// Kontakt does, `set_sample` in `on init` loads at once and the zone plays.
    #[test]
    fn a_user_zone_takes_parameters_a_sample_and_a_loop_in_init() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = engine_with_tone_zone(
        &mut store,
        &format!(
            "on init
                declare $z
                declare $y
                set_num_user_zones(2)
                $z := %NI_USER_ZONE_IDS[0]
                $y := %NI_USER_ZONE_IDS[1]
                message(get_zone_status($z) & \" \" & get_zone_par($z, $ZONE_PAR_ROOT_KEY))
                set_zone_par($z, $ZONE_PAR_HIGH_KEY, 127)
                set_zone_par($z, $ZONE_PAR_LOW_VELO, 1)
                set_zone_par($z, $ZONE_PAR_HIGH_VELO, 127)
                set_zone_par($z, $ZONE_PAR_VOLUME, 99999)
                set_zone_par($z, $ZONE_PAR_PAN, -99999)
                set_zone_par($z, $ZONE_PAR_ROOT_KEY, 69)
                set_zone_par($z, $ZONE_PAR_TUNE, 150)
                set_sample($z, \"{path}\")
                set_loop_par($z, 0, $LOOP_PAR_MODE, 1)
                set_loop_par($z, 0, $LOOP_PAR_START, 1000)
                set_loop_par($z, 0, $LOOP_PAR_LENGTH, 99999999)
                set_loop_par($z, 3, $LOOP_PAR_MODE, 1)
                message($z & \" \" & $y & \" \" & get_num_zones() & \" \" & get_zone_status($z) & \" \" & get_zone_status($y) & \" \" & get_zone_par($z, $ZONE_PAR_VOLUME) & \" \" & get_zone_par($z, $ZONE_PAR_PAN) & \" \" & get_zone_par($z, $ZONE_PAR_TUNE) & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_END) & \" \" & get_loop_par($z, 0, $LOOP_PAR_LENGTH) & \" \" & get_loop_par($z, 1, $LOOP_PAR_MODE) & \" \" & get_loop_par($z, 8, $LOOP_PAR_MODE) & \" \" & get_sample_length($z) & \" \" & get_sample($z, $NI_FILE_NAME) & \" \" & num_elements(%NI_USER_ZONE_IDS))
                set_sample(0, \"{path}\")
                set_loop_par(0, 0, $LOOP_PAR_MODE, 5)
            end on",
            path = tone_path()
        ),
    );
        assert_eq!(
            e.last_message(),
            "1 2 3 1 0 3600 -1000 150 44100 43100 0 -1 1000000 tone440 2"
        );
        assert_eq!(e.plan().user_zone_ids().collect::<Vec<_>>(), [1, 2]);
        // The saved zone is not a user zone: set_sample and set_loop_par leave it be.
        assert_eq!(e.plan().zone_table.loops_at(0).len(), 1);
        // The host builds the zone that plays the sample.
        attach_user_zones(&mut e, &mut store, &[]);
        assert!(e.plan().zones.iter().any(|z| z.id == 1));
    }
    /// Measured (Kontakt 8.13, `user_zones_sample`, `user_zones_pars`, `user_zones_fades`,
    /// `user_zones_readonly`): user zone sample rate/tempo/start bounds, meeting edges, and
    /// shared fade widths.
    #[test]
    fn ksp_user_zone_bounds_and_fades_cases() {
        let path = tone_path();
        let cases: [(&str, String, &str); 3] = [
            (
                "sample_rate_tempo_and_bounded_start",
                format!(
                    "on init
                        declare $z
                        declare @out
                        set_num_user_zones(1)
                        $z := %NI_USER_ZONE_IDS[0]
                        set_sample($z, \"{path}\")
                        @out := get_zone_par($z, $ZONE_PAR_SAMPLE_RATE) & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_MOD_RANGE) & \" \" & get_zone_par($z, $ZONE_PAR_BPM)
                        set_zone_par($z, $ZONE_PAR_SAMPLE_START, 1000)
                        @out := @out & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_START)
                        set_zone_par($z, $ZONE_PAR_SAMPLE_END, 20000)
                        set_zone_par($z, $ZONE_PAR_SAMPLE_START, 30000)
                        message(@out & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_START) & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_END))
                    end on"
                ),
                "44100 0 240000 1000 19996 20000",
            ),
            (
                "edges_meet_and_fades_clamp_to_width",
                "on init
                    declare $y
                    set_num_user_zones(2)
                    $y := %NI_USER_ZONE_IDS[1]
                    set_zone_par($y, $ZONE_PAR_HIGH_KEY, 127)
                    set_zone_par($y, $ZONE_PAR_LOW_KEY, 100)
                    set_zone_par($y, $ZONE_PAR_HIGH_KEY, 50)
                    set_zone_par($y, $ZONE_PAR_LOW_VELO, 100)
                    set_zone_par($y, $ZONE_PAR_HIGH_VELO, 50)
                    set_zone_par($y, $ZONE_PAR_FADE_LOW_KEY, 5000)
                    set_zone_par($y, $ZONE_PAR_FADE_HIGH_VELO, 7)
                    message(get_zone_par($y, $ZONE_PAR_LOW_KEY) & \" \" & get_zone_par($y, $ZONE_PAR_HIGH_KEY) & \" \" & get_zone_par($y, $ZONE_PAR_LOW_VELO) & \" \" & get_zone_par($y, $ZONE_PAR_HIGH_VELO) & \" \" & get_zone_par($y, $ZONE_PAR_FADE_LOW_KEY) & \" \" & get_zone_par($y, $ZONE_PAR_FADE_HIGH_VELO))
                end on"
                    .to_string(),
                "50 50 50 50 1 1",
            ),
            (
                "fades_share_width_and_readonly_pars",
                format!(
                    "on init
                        declare $z
                        declare @o
                        set_num_user_zones(1)
                        $z := %NI_USER_ZONE_IDS[0]
                        set_sample($z, \"{path}\")
                        set_zone_par($z, $ZONE_PAR_LOW_KEY, 60)
                        set_zone_par($z, $ZONE_PAR_HIGH_KEY, 71)
                        set_zone_par($z, $ZONE_PAR_LOW_VELO, 1)
                        set_zone_par($z, $ZONE_PAR_HIGH_VELO, 100)
                        set_zone_par($z, $ZONE_PAR_FADE_LOW_KEY, 5000)
                        @o := get_zone_par($z, $ZONE_PAR_FADE_LOW_KEY)
                        set_zone_par($z, $ZONE_PAR_FADE_HIGH_KEY, 4)
                        @o := @o & \" \" & get_zone_par($z, $ZONE_PAR_FADE_HIGH_KEY) & \" \" & get_zone_par($z, $ZONE_PAR_FADE_LOW_KEY)
                        set_zone_par($z, $ZONE_PAR_FADE_LOW_VELO, -5)
                        @o := @o & \" \" & get_zone_par($z, $ZONE_PAR_FADE_LOW_VELO)
                        set_zone_par($z, $ZONE_PAR_FADE_HIGH_VELO, 500)
                        @o := @o & \" \" & get_zone_par($z, $ZONE_PAR_FADE_HIGH_VELO)
                        set_zone_par($z, $ZONE_PAR_FADE_LOW_VELO, 30)
                        @o := @o & \" \" & get_zone_par($z, $ZONE_PAR_FADE_LOW_VELO) & \" \" & get_zone_par($z, $ZONE_PAR_FADE_HIGH_VELO)
                        set_zone_par($z, $ZONE_PAR_SAMPLE_START, -5)
                        @o := @o & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_START)
                        set_zone_par($z, $ZONE_PAR_SELECTED, 1)
                        set_zone_par($z, $ZONE_PAR_SAMPLE_RATE, 22050)
                        message(@o & \" \" & get_zone_par($z, $ZONE_PAR_SELECTED) & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_RATE))
                    end on"
                ),
                "12 4 8 0 100 30 70 0 0 44100",
            ),
        ];
        for (name, source, want) in cases {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let e = engine_with_tone_zone(&mut store, &source);
            assert_eq!(e.last_message(), want, "{name}");
        }
    }
    /// KSP manual (`set_sample`): outside `on init` it returns an async id; the
    /// host loads the file and `on async_complete` follows.
    #[test]
    fn set_sample_outside_init_completes_when_the_host_loads_it() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = engine_with_tone_zone(
        &mut store,
        &format!(
            "on init
                declare $id
                declare $z
                set_num_user_zones(1)
                $z := %NI_USER_ZONE_IDS[0]
                set_zone_par($z, $ZONE_PAR_HIGH_KEY, 127)
                set_zone_par($z, $ZONE_PAR_LOW_VELO, 1)
                set_zone_par($z, $ZONE_PAR_HIGH_VELO, 127)
            end on
            on note
                if ($EVENT_NOTE = 61)
                    ignore_event($EVENT_ID)
                    $id := set_sample($z, \"{path}\")
                end if
            end on
            on async_complete
                message(\"done \" & ($NI_ASYNC_ID = $id) & \" \" & $NI_ASYNC_EXIT_STATUS & \" \" & get_zone_status($z) & \" \" & get_sample_length($z))
            end on",
            path = tone_path()
        ),
    );
        level(&mut e, &[on(61)]);
        let mut edits = Vec::new();
        e.drain_zone_edits(|edit| {
            edits.push(edit);
            true
        });
        assert_eq!(edits.len(), 1);
        attach_user_zones(&mut e, &mut store, &edits);
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "done 1 1 1 1000000");
        assert!(e.plan().zones.iter().any(|z| z.id == 1));
    }
    /// KSP manual (`redirect_output`): a note's output follows its own redirect,
    /// not its group's; it compiles and runs without an unhandled action.
    #[test]
    fn a_note_can_be_redirected_to_a_bus() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on note
            redirect_output($EVENT_ID, $OUTPUT_TYPE_BUS_OUT, 0)
            redirect_output($EVENT_ID, $OUTPUT_TYPE_DEFAULT)
        end on",
        );
        level(&mut e, &[on(60)]);
        assert!(
            e.unhandled_actions().is_empty(),
            "{:?}",
            e.unhandled_actions()
        );
    }
    /// KSP manual (Zone Commands): `get_zone_id` maps an index to the zone's id,
    /// `get_sample_length` reads the sample's microseconds, `get_num_zones` counts
    /// every zone saved; `make_instr_persistent` compiles beside `make_persistent`.
    #[test]
    fn a_script_maps_zone_indices_to_ids_and_reads_lengths() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = engine_with_tone_zone(
        &mut store,
        "on init
            declare $kept
            declare $both
            make_instr_persistent($kept)
            make_persistent($both)
            message(get_zone_id(0) & \" \" & get_zone_id(1) & \" \" & get_sample_length(0) & \" \" & get_num_zones())
        end on",
    );
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "0 -1 1000000 1");
    }
    /// KSP manual (`by_track`, `by_marks`): both name a group of the MIDI object's
    /// events for `mf_set_event_par` and `mf_get_event_par`.
    #[test]
    fn midi_events_are_addressed_by_track_and_by_mark() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
        &store,
        zones,
        "on init
            declare $a
            declare $b
            mf_set_buffer_size(4)
            $a := mf_insert_event(0, 100, $MIDI_COMMAND_NOTE_ON, 60, 100)
            $b := mf_insert_event(2, 50, $MIDI_COMMAND_CC, 7, 90)
            mf_set_mark($a, $MARK_1, 1)
            mf_set_event_par(by_marks($MARK_1), $EVENT_PAR_POS, 123)
            mf_set_event_par(by_track(2), $EVENT_PAR_POS, 321)
            message(mf_get_event_par($a, $EVENT_PAR_POS) & \" \" & mf_get_event_par($b, $EVENT_PAR_POS) & \" \" & mf_get_event_par($a, $EVENT_PAR_NOTE_LENGTH))
        end on",
    );
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "123 321 -1");
        assert!(
            e.unhandled_actions().is_empty(),
            "{:?}",
            e.unhandled_actions()
        );
    }
    /// A file a selector picks runs its callback, where `fs_get_filename`
    /// reads its name, its name with extension and its whole path (KSP
    /// manual; Kontakt 8 oracle probe fs4.ksp: a double-click on a.mid read
    /// "a" and ".../fs2/a.mid").
    #[test]
    fn a_picked_file_runs_the_selector_callback_with_its_names() {
        let source = "on init
            declare ui_file_selector $f
            message(get_ui_id($f))
        end on
        on ui_control($f)
            declare $id
            $id := get_ui_id($f)
            message(fs_get_filename($id, 0) & \"|\" & fs_get_filename($id, 1) & \"|\" & fs_get_filename($id, 2))
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[]);
        let id: i32 = e.last_message().parse().unwrap();
        e.set_picked(
            0,
            id,
            kontra_engine::Text::from_str_cut("/lib/midi/a.mid").0,
        );
        e.set_click(0, id, [false; 3], 0);
        e.set_control(0, id, 0);
        assert_eq!(e.last_message(), "a|a.mid|/lib/midi/a.mid");
    }
    /// `fs_navigate` in the selector's callback (script manual: the file
    /// before or after the selected one, then its callback) asks the control
    /// side to step from the file it picked, with the files it lists; the
    /// stepping itself is `kontra_library::selector::step`.
    #[test]
    fn fs_navigate_asks_to_step_from_the_picked_file() {
        let source = "on init
            declare ui_file_selector $f
            set_control_par(get_ui_id($f), $CONTROL_PAR_FILE_TYPE, $NI_FILE_TYPE_AUDIO)
            message(get_ui_id($f))
        end on
        on ui_control($f)
            fs_navigate(get_ui_id($f), 1)
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[]);
        let id: i32 = e.last_message().parse().unwrap();
        e.set_picked(0, id, kontra_engine::Text::from_str_cut("/lib/a.wav").0);
        e.set_click(0, id, [false; 3], 0);
        e.set_control(0, id, 0);
        let mut asked = Vec::new();
        e.drain_files(|r| {
            asked.push((r.path.as_str().to_owned(), r.navigate));
            true
        });
        let go = kontra_engine::files::Navigate {
            control: id,
            next: true,
            files: 4,
        };
        assert_eq!(asked, [("/lib/a.wav".to_owned(), Some(go))]);
    }

    #[test]
    fn pgs_init_is_sized_for_every_key_and_shared_between_slots() {
        use std::fmt::Write;
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut first = String::from("on init\n");
        let mut second = String::from("on init\n declare $errors\n");
        for i in 0..420 {
            let len = i % 7 + 1;
            writeln!(first, "pgs_create_key(K{i}, {len})\npgs_set_key_val(K{i}, {}, {})\npgs_create_str_key(S{i})\npgs_set_str_key_val(S{i}, \"value{i}\")", len - 1, i + 1).unwrap();
            // Kontakt has no string comparison (conformance `str_cond_note`): the
            // string keys are read back by the message on note.
            writeln!(
                second,
                "if (pgs_get_key_val(K{i}, {}) # {})\n inc($errors)\nend if",
                len - 1,
                i + 1
            )
            .unwrap();
        }
        first.push_str(
        "pgs_create_key(K0, 256)\npgs_set_key_val(K0, 1, 123)\npgs_create_str_key(S0)\nend on\n",
    );
        second.push_str("if (pgs_get_key_val(K0, 1) # 0)\n inc($errors)\nend if\n");
        second.push_str("message($errors)\nend on\non note\n message(pgs_get_key_val(K419, 6) & \" \" & pgs_get_str_key_val(S419) & \" \" & pgs_get_str_key_val(S1))\nend on\n");
        let slot = |source: &str| {
            kontra_host::script::plan(&kontra_ksp::compile(source, &[]).unwrap(), &[], &[])
        };
        let mut plan = Plan::new(vec![], 0);
        plan.scripts = vec![slot(&first), slot(&second)];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(e.last_message(), "0");
        assert_eq!(e.pgs_budget().integer_keys, 484);
        assert_eq!(e.pgs_budget().string_keys, 484);
        assert!(e.unhandled_actions().is_empty());
        e.reset();
        assert_eq!(e.pgs_budget().integer_keys, 484);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "420 value419 value1");
    }
    #[test]
    fn pgs_creation_in_note_controller_and_ui_callbacks_is_shared() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = engine(
            &store,
            vec![],
            "on init
        declare ui_knob $k (0, 100, 1)
        message(get_ui_id($k))
    end on
    on note
        pgs_create_key(NOTEKEY, 2)
        pgs_set_key_val(NOTEKEY, 1, 42)
    end on
    on controller
        pgs_create_str_key(CCTEXT)
        pgs_set_str_key_val(CCTEXT, \"controller\")
    end on
    on ui_control ($k)
        pgs_create_key(UIKEY, 1)
        pgs_set_key_val(UIKEY, 0, pgs_get_key_val(NOTEKEY, 1))
        if (pgs_str_key_exists(CCTEXT) and not pgs_str_key_exists(NOTEXT))
            message(pgs_get_key_val(UIKEY, 0) & \" \" & pgs_get_str_key_val(CCTEXT))
        end if
    end on",
        );
        let id = e.last_message().parse().unwrap();
        level(&mut e, &[on(60)]);
        let now = e.now();
        level(
            &mut e,
            &[Timed {
                at: now,
                body: Event::midi1(0xb0, 1, 1),
            }],
        );
        e.set_control(0, id, 1);
        assert_eq!(e.last_message(), "42 controller");
        assert!(e.unhandled_actions().is_empty());
    }
    #[test]
    #[ignore = "representative timing measurement; run with --release --ignored --nocapture"]
    fn pgs_callback_timing() {
        use std::{fmt::Write, time::Instant};
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut source =
            String::from("on init\n declare ui_knob $k (0, 100, 1)\n message(get_ui_id($k))\n");
        for i in 0..420 {
            writeln!(source, "pgs_create_key(K{i}, 4)\npgs_create_str_key(S{i})").unwrap();
        }
        source.push_str("end on\non ui_control ($k)\n pgs_create_key(NEWKEY, 256)\n pgs_create_str_key(NEWSTRING)\n pgs_set_key_val(K419, 3, 42)\n pgs_set_str_key_val(S419, \"value\")\nend on\n");
        let mut e = engine(&store, vec![], &source);
        let id = e.last_message().parse().unwrap();
        let budget = e.pgs_budget();
        let start = Instant::now();
        e.set_control(0, id, 1);
        let first = start.elapsed().as_nanos();
        let mut times = Vec::with_capacity(10_000);
        for i in 0..10_000 {
            let start = Instant::now();
            e.set_control(0, id, 1 + i % 2);
            times.push(start.elapsed().as_nanos());
        }
        times.sort_unstable();
        println!(
            "budget={budget:?}; first={first}ns p50={}ns p95={}ns p99={}ns max={}ns",
            times[5000], times[9500], times[9900], times[9999]
        );
    }
    /// A callback that plays more notes than the note table holds: the table
    /// steals the oldest of them before any starts, and the last note played
    /// still sounds (it was dropped once a full start list held the stolen ones).
    #[test]
    fn a_callback_playing_past_the_note_table_still_starts_its_last_note() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut filler = zone(&mut store, 0.0, 0);
        filler.keys = 72..=72;
        let mut last = zone(&mut store, 0.5, 0);
        last.keys = 84..=84;
        let mut e = engine(
            &store,
            vec![filler, last],
            "on init
            declare $i
        end on
        on note
            ignore_event($EVENT_ID)
            $i := 0
            while ($i < 199)
                play_note(72, $EVENT_VELOCITY, 0, -1)
                inc($i)
            end while
            play_note(84, $EVENT_VELOCITY, 0, -1)
        end on",
        );
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        assert_eq!(e.stats().notes_refused, 0);
    }
    /// `load_performance_view` loads the view the host prepared, by its file
    /// name in any case; another name has no view to load.
    #[test]
    fn a_script_loads_only_the_performance_view_it_has() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let data = [(
            "performance_view/Main.nckp".to_owned(),
            br#"{"value":{"performanceView":{}}}"#.to_vec(),
        )];
        let run = |name: &str| {
            let source = format!("on init\n load_performance_view(\"{name}\")\nend on");
            let script = kontra_ksp::compile(&source, &[]).unwrap();
            let mut plan = Plan::new(vec![], 16);
            plan.scripts = vec![kontra_host::script::plan(&script, &[], &data)];
            Engine::new(Arc::new(plan), store.client(), RATE).unhandled_actions()
        };
        assert_eq!(run("main"), vec![]);
        assert_eq!(
            run("Other"),
            vec![(kontra_engine::Action::LoadPerformanceView, 1)]
        );
    }
    /// A knob's declared range reads back as its min and max, a performance
    /// view knob's too (Conflux loops its wavetables up to `$WTSelect`'s max).
    #[test]
    fn a_knobs_declared_range_reads_back() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = "on init
        load_performance_view(\"v\")
        declare ui_knob $k(-5, 40, 1)
        message(get_control_par(get_ui_id($k), $CONTROL_PAR_MIN_VALUE) & \" \" & ...
            get_control_par(get_ui_id($k), $CONTROL_PAR_MAX_VALUE) & \" \" & ...
            get_control_par(get_ui_id($wt), $CONTROL_PAR_MAX_VALUE))
    end on";
        let script = kontra_ksp::compile_with_view(
            source,
            &[],
            &[("$wt", kontra_ksp::ControlKind::Knob, &[0, 99, 1])],
        )
        .unwrap();
        let mut plan = Plan::new(vec![], 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(e.last_message(), "-5 40 99");
    }
    /// `$NI_DATE_*` and `$NI_TIME_*` read the clock in the manual's ranges, and
    /// `$NUM_GROUPS` the groups.
    #[test]
    fn the_date_and_time_variables_read_the_clock() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let e = ksp_engine_plan(
            &store,
            plan,
            "on init
            declare @t
            @t := $NI_DATE_YEAR & \"|\" & $NI_DATE_MONTH & \"|\" & $NI_DATE_DAY
            @t := @t & \"|\" & $NI_TIME_HOUR & \"|\" & $NI_TIME_MINUTE & \"|\" & $NI_TIME_SECOND
            @t := @t & \"|\" & $NUM_GROUPS
            message(@t)
        end on",
        );
        assert_eq!(e.unhandled_actions(), vec![]);
        let m = e.last_message();
        let v: Vec<i32> = m.split('|').map(|n| n.parse().unwrap()).collect();
        assert!(v[0] >= 2026, "{m}");
        assert!((1..=12).contains(&v[1]) && (1..=31).contains(&v[2]), "{m}");
        assert!(v[3] < 24 && v[4] < 60 && v[5] < 60, "{m}");
        assert_eq!(v[6], 1);
    }
    /// The end-of-init restore skips what `read_persistent_var` already
    /// reloaded, so the script's later writes stand; the rest lands after
    /// `on init`. A menu read before its entries reads 0 and selects its saved
    /// entry as it gets it. Kontakt 8.13.1 reloading the same script and saved
    /// values (probes/b2/reload.lua): read `k70 a5,6,7 m0 p9 q0`, saved
    /// `k10 a5,0,7 m2 p1 q4`.
    #[test]
    fn a_reloaded_variable_keeps_what_init_wrote_after_reading_it() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let script = kontra_ksp::compile(
        "on init
            declare ui_knob $k (0, 100, 1)
            declare ui_menu $m
            declare %a[3]
            declare $p
            declare $q
            declare @t
            make_persistent($k)
            make_persistent($m)
            make_persistent(%a)
            make_persistent($p)
            make_persistent($q)
            read_persistent_var($k)
            read_persistent_var(%a)
            read_persistent_var($m)
            read_persistent_var($p)
            @t := \"k\" & $k & \" a\" & %a[0] & \",\" & %a[1] & \",\" & %a[2] & \" m\" & $m & \" p\" & $p & \" q\" & $q
            $k := 10
            %a[1] := 0
            $p := 1
            $q := 3
            add_menu_item($m, \"a\", 0)
            add_menu_item($m, \"b\", 1)
            add_menu_item($m, \"c\", 2)
        end on
        on persistence_changed
            message(@t & \" | k\" & $k & \" a\" & %a[0] & \",\" & %a[1] & \",\" & %a[2] & \" m\" & $m & \" p\" & $p & \" q\" & $q)
        end on",
        &[],
    )
    .unwrap();
        let saved = ["$k 70", "$m 2", "%a 5 6 7", "$p 9", "$q 4"].map(String::from);
        plan.scripts = vec![kontra_host::script::plan(&script, &saved, &[])];
        let e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(
            e.last_message(),
            "k70 a5,6,7 m0 p9 q0 | k10 a5,0,7 m2 p1 q4"
        );
    }
    /// `set_zone_par` (KSP manual; Kontakt 8.13.1, probes/zonepar): a callback's
    /// edits wait for the host and go in together; the voice sounding in the
    /// zone that changed group fades out, the async ids complete after the
    /// swap, and the next note-on plays the zone through its new group.
    #[test]
    fn a_zone_moved_to_another_group_and_keys_plays_there_from_the_next_note() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut moved = zone(&mut store, 0.5, 0);
        (moved.id, moved.keys) = (0, 60..=60);
        let mut other = zone(&mut store, 0.25, 1);
        (other.id, other.keys) = (1, 100..=100);
        let script = kontra_ksp::compile(
            "on init
            declare $a
            declare $b
            declare $c
        end on
        on note
            if ($EVENT_NOTE = 61)
                ignore_event($EVENT_ID)
                $a := set_zone_par(0, $ZONE_PAR_GROUP, 1)
                $b := set_zone_par(0, $ZONE_PAR_LOW_KEY, 72)
                $c := set_zone_par(0, $ZONE_PAR_HIGH_KEY, 72)
            end if
        end on
        on async_complete
            message(\"done \" & $NI_ASYNC_ID & \" of \" & $a & \" \" & $b & \" \" & $c)
        end on",
            &[],
        )
        .unwrap();
        let mut plan = Plan::new(vec![moved, other], 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.groups[1].level.gain = 2.0;
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        level(&mut e, &[on(61)]);
        let mut edits = Vec::new();
        e.drain_zone_edits(|edit| {
            edits.push(edit);
            true
        });
        assert_eq!(edits.len(), 3);
        assert!(!e.last_message().starts_with("done"));
        let mut plan = Plan::clone(e.plan());
        let done: Vec<_> = edits.iter().map(|x| (*x, x.apply(&mut plan))).collect();
        e.swap_plan(&mut Arc::new(plan), &done);
        // The held voice's zone changed group: it fades out.
        assert!(level(&mut e, &[]).abs() < 1e-4);
        assert!(e.last_message().starts_with("done"), "{}", e.last_message());
        assert!((level(&mut e, &[off(60), on(60)])).abs() < 1e-4);
        assert!((level(&mut e, &[on(72)]) - 1.0).abs() < 1e-3);
    }
    /// `set_zone_par` in `on init` lands at once, and the first note starts
    /// from the zones as init left them (Conflux snapshots move a bank zone
    /// into the playing group): zone 0 moved from key 60 to group 1 at 72.
    #[test]
    fn a_zone_init_moves_plays_there_from_the_first_note() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut moved = zone(&mut store, 0.5, 0);
        (moved.id, moved.keys) = (0, 60..=60);
        let mut other = zone(&mut store, 0.25, 1);
        (other.id, other.keys) = (1, 100..=100);
        let script = kontra_ksp::compile(
            "on init
            set_zone_par(0, $ZONE_PAR_GROUP, 1)
            set_zone_par(0, $ZONE_PAR_LOW_KEY, 72)
            set_zone_par(0, $ZONE_PAR_HIGH_KEY, 72)
        end on",
            &[],
        )
        .unwrap();
        let mut plan = Plan::new(vec![moved, other], 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.groups[1].level.gain = 2.0;
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert!(
            level(&mut e, &[on(60)]).abs() < 1e-4,
            "still at its old key"
        );
        assert!((level(&mut e, &[on(72)]) - 1.0).abs() < 1e-3);
    }
    /// `on midi_in` sees a note before the engine: it can drop it (`ignore_midi`),
    /// move it (`set_event_par`) and add notes (`set_midi`), and the engine plays
    /// what is left. Key 60 is dropped, 61 moves up an octave to 73, 62 gets a
    /// second note on 66.
    #[test]
    fn midi_in_drops_moves_and_adds_notes_before_the_engine() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 0..=127;
        let mut e = engine(
            &store,
            vec![z],
            "on midi_in
            if ($MIDI_BYTE_2 > 0 and $MIDI_BYTE_1 = 60)
                ignore_midi
            end if
            if ($MIDI_BYTE_2 > 0 and $MIDI_BYTE_1 = 61)
                set_event_par(0, $EVENT_PAR_MIDI_BYTE_1, 73)
            end if
            if ($MIDI_BYTE_2 > 0 and $MIDI_BYTE_1 = 62)
                set_midi($MIDI_CHANNEL, $MIDI_COMMAND, 66, $MIDI_BYTE_2)
            end if
        end on",
        );
        level(&mut e, &[on(60)]);
        assert_eq!(e.active_voices(), 0, "dropped");
        level(&mut e, &[on(61)]);
        assert_eq!(e.active_voices(), 1, "moved");
        level(&mut e, &[on(62)]);
        assert_eq!(e.active_voices(), 3, "added");
    }
    /// KSP manual, `$MIDI_CHANNEL`: "Since Kontakt can handle four different
    /// MIDI ports, this number is in 0 ... 63 range". A note on port B's
    /// channel 1 reads 16 in `on note` and `on midi_in`, and a `set_midi` on
    /// 16 + 2 leaves on port B's channel 3.
    #[test]
    fn midi_channel_counts_across_ports() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 0..=127;
        let mut e = engine(
            &store,
            vec![z],
            "on midi_in
            if ($MIDI_BYTE_2 > 0 and $MIDI_BYTE_1 = 60)
                set_midi(18, $MIDI_COMMAND, 64, $MIDI_BYTE_2)
            end if
        end on
        on note
            message($MIDI_CHANNEL & \",\" & $EVENT_NOTE)
        end on",
        );
        let mut b = on(60);
        if let Event::NoteOn { note, .. } = &mut b.body {
            note.port = 1;
        }
        level(&mut e, &[b]);
        // The note itself (B1) and the one `set_midi` sent on 18 (B3), in
        // either order: both read across ports.
        let said = e.last_message();
        assert!(["16,60", "18,64"].contains(&said), "{said}");
        assert_eq!(e.active_voices(), 2);
    }
    /// `set_note_controller` runs `on note_controller` in the other script slots
    /// only, with the controller, note and value.
    #[test]
    fn note_controller_reaches_the_other_slots_only() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = zone(&mut store, 0.5, 0);
        let sender = kontra_ksp::compile(
            "on note
            set_note_controller(1, $EVENT_NOTE, 77)
        end on
        on note_controller
            message(\"self\")
        end on",
            &[],
        )
        .unwrap();
        let receiver = kontra_ksp::compile(
            "on note_controller
            message($NC_NUM & \",\" & $NC_NOTE & \",\" & $NC_VALUE)
        end on",
            &[],
        )
        .unwrap();
        let mut plan = Plan::new(vec![z], 16);
        plan.scripts = vec![
            kontra_host::script::plan(&sender, &[], &[]),
            kontra_host::script::plan(&receiver, &[], &[]),
        ];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "1,60,77");
    }
    #[test]
    fn kontakt_hears_pitch_bend_and_channel_pressure_in_on_controller() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        // The manual: `on controller` runs for CC, pitch bend and channel
        // pressure, which it reads at %CC[$VCC_PITCH_BEND] and %CC[$VCC_MONO_AT].
        let mut e = engine(
            &store,
            zones,
            "on controller
            if ($CC_NUM = $VCC_PITCH_BEND and %CC[$VCC_PITCH_BEND] > 4000)
                play_note(60, 100, 0, -1)
            end if
            if ($CC_NUM = $VCC_MONO_AT and %CC[$VCC_MONO_AT] = 99)
                play_note(64, 100, 0, -1)
            end if
        end on",
        );
        assert_eq!(level(&mut e, &[]), 0.0);
        let bent = level(&mut e, &[bend(0.75)]);
        assert!(bent > 0.1, "on controller did not hear the bend: {bent}");
        let pressed = level(
            &mut e,
            &[Timed {
                at: SampleTime(0),
                body: Event::midi1(0xD0, 99, 0),
            }],
        );
        assert!(
            pressed > bent + 0.1,
            "on controller did not hear the pressure: {pressed}"
        );
    }
    /// KSP manual: `set_controller` sends `$VCC_PITCH_BEND` and `$VCC_MONO_AT`
    /// too, and `ignore_controller` with it transforms what arrived.
    #[test]
    fn kontakt_sets_pitch_bend_and_pressure_and_transforms_a_controller() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on controller
            if ($CC_NUM = $VCC_MONO_AT)
                ignore_controller
                set_controller($VCC_MONO_AT, 127 - %CC[$VCC_MONO_AT])
            end if
            if ($CC_NUM = 1)
                set_controller($VCC_PITCH_BEND, 4096)
            end if
            if ($CC_NUM = 2 and %CC[$VCC_PITCH_BEND] = 4096)
                play_note(60, 100, 0, -1)
            end if
        end on",
        );
        level(&mut e, &[pressure(100)]);
        assert_eq!(e.controller(129), Some(27));
        assert_eq!(level(&mut e, &[cc(1, 1)]), 0.0);
        assert!(
            level(&mut e, &[cc(2, 1)]) > 0.1,
            "the script's bend did not stand"
        );
    }
}

mod runtime_correctness {
    use std::sync::Arc;

    use kontra_engine::{Engine, Event, Plan, Timed};
    use kontra_stream::{Store, StoreConfig};

    use super::support::{RATE, dc_zone, ksp_engine_multi, timed_cc as cc, timed_off, timed_on};

    fn zone(store: &mut Store) -> kontra_engine::Zone {
        dc_zone(store, 0.5, 0)
    }

    fn engine(sources: &[&str]) -> (Store, Engine) {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = zone(&mut store);
        let e = ksp_engine_multi(&store, vec![z], sources);
        (store, e)
    }

    /// One block per event, then one more for the waits to end.
    fn blocks(e: &mut Engine, input: &[Timed<Event>]) {
        let mut out = vec![[0.0; 2]; 4096];
        for event in input {
            e.process(&mut out, std::slice::from_ref(event));
        }
        e.process(&mut out, &[]);
    }

    /// Each callback waits, then reports what it is and what it was called for.
    #[test]
    fn every_callback_keeps_its_context_across_a_wait() {
        let report = "message($NI_CALLBACK_TYPE";
        type Case<'a> = (&'a str, &'a [&'a str], Vec<Timed<Event>>, &'a str);
        let cases: [Case; 7] = [
            (
                "init",
                &["on init\n wait(1)\n message($NI_CALLBACK_TYPE)\n end on"],
                vec![],
                "5",
            ),
            (
                "persistence_changed",
                &["on persistence_changed\n wait(1)\n message($NI_CALLBACK_TYPE)\n end on"],
                vec![],
                "14",
            ),
            (
                "controller",
                &[&format!(
                    "on controller\n wait(1)\n {report} & \",\" & $CC_NUM & \",\" & %CC_TOUCHED[74])\n end on"
                )],
                vec![cc(74, 90)],
                "3,74,1",
            ),
            (
                "release",
                &[&format!(
                    "on release\n wait(1)\n ignore_event($EVENT_ID)\n {report} & \",\" & $EVENT_NOTE)\n end on"
                )],
                vec![timed_on(62), timed_off(62)],
                "2,62",
            ),
            (
                "nrpn",
                &[&format!(
                    "on nrpn\n wait(1)\n {report} & \",\" & $RPN_ADDRESS & \",\" & $RPN_VALUE)\n end on"
                )],
                vec![cc(99, 1), cc(98, 5), cc(6, 3), cc(38, 4)],
                "11,133,388",
            ),
            (
                "midi_in",
                &[&format!(
                    "on midi_in\n wait(1)\n {report} & \",\" & $MIDI_COMMAND & \",\" & $MIDI_BYTE_1)\n end on"
                )],
                vec![timed_on(64)],
                "9,144,64",
            ),
            (
                "note_controller",
                &[
                    "on note\n set_note_controller(7, $EVENT_NOTE, 77)\n end on",
                    "on note_controller\n wait(1)\n message($NC_NUM & \",\" & $NC_NOTE & \",\" & $NC_VALUE)\n end on",
                ],
                vec![timed_on(60)],
                "7,60,77",
            ),
        ];
        for (name, sources, input, want) in cases {
            let (_store, mut e) = engine(sources);
            blocks(&mut e, &input);
            assert_eq!(e.last_message(), want, "{name}");
        }
    }

    /// A routed knob followed at control rate, and a resumed `set_controller`
    /// moving a MIDI-learned slider, allocate nothing on the audio thread. The
    /// host links kontra-lua's global allocator, whose audio scope counts every
    /// allocation made inside it.
    #[test]
    fn knob_routes_and_resumed_links_allocate_nothing() {
        use kontra_engine::ir::{self, Linked};
        let source = "on init
            declare ui_slider $s (0, 1000)
            declare ui_knob $k (0, 100, 1)
        end on
        on controller
            if ($CC_NUM = 74)
                wait(1)
                set_controller(122, %CC[74])
            end if
        end on
        on ui_control ($s)
            message($s)
        end on
        on ui_control ($k)
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store)], 16);
        let mut planned = kontra_host::script::plan(&script, &[], &[]);
        let link = ir::CcLink {
            cc: 122,
            control: Linked::Slider(0),
            from: 0.0,
            to: 1.0,
        };
        planned.links = kontra_host::script::links(&script, &[link]);
        assert_eq!(planned.links.len(), 1);
        plan.scripts = vec![planned];
        plan.knob_mods = vec![kontra_engine::KnobModPlan {
            slot: 0,
            id: 1,
            source: ir::Source::Controller(1),
            scale: false,
        }];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0; 2]; 512];
        let input = |v| [cc(74, v), cc(1, v)];
        // Warm up: first touches size what grows once.
        for v in [10, 20, 30] {
            e.process(&mut out, &input(v));
        }
        let arena = kontra_lua::alloc::Claim::arena();
        kontra_lua::probe::take();
        {
            let _audio = arena.audio();
            for v in [40, 50, 60, 70] {
                e.process(&mut out, &input(v));
            }
        }
        assert_eq!(
            kontra_lua::probe::take().allocs,
            0,
            "audio-thread allocations"
        );
        // The resumed `set_controller` reached the slider through its link.
        assert_eq!(e.last_message(), "551");
    }
}

mod recall_and_midi_objects {
    use std::path::Path;
    use std::sync::Arc;

    use kontra_engine::midi_file::{self, Area, Smf};
    use kontra_engine::{Engine, Event, Plan, SampleTime, Timed, ir};
    use kontra_host::instrument::Preset;
    use kontra_host::rack::Hold;
    use kontra_protocol::edit::EditOp;
    use kontra_stream::{Store, StoreConfig};

    use super::support::{
        BLOCK, RATE, TempDir, new_rack, note_off_ev as note_off, note_on_ev as note_on, pump,
        rms_ch, write_png_header, write_wav_mono_i16,
    };

    fn make_zone(frames: u64) -> ir::Zone {
        ir::Zone {
            id: 0,
            sample: 0,
            keys: 0..=127,
            velocities: 1..=127,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root: 60,
            tune: 0.0,
            volume_db: 0.0,
            pan: 0.0,
            start: 0,
            end: frames,
            start_mod: 0,
            loops: Vec::new(),
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        }
    }

    fn make_sample(wav_path: &Path, frames: u64) -> ir::Sample {
        ir::Sample {
            name: wav_path
                .file_name()
                .map_or_else(|| "s.wav".to_owned(), |n| n.to_string_lossy().into_owned()),
            file: wav_path.to_path_buf(),
            offset: 0,
            len: None,
            frames,
            rate: RATE,
            channels: 1,
            keystream: None,
            raw: None,
        }
    }

    fn ksp_script(slot: usize, source: &str) -> ir::Script {
        ir::Script {
            name: format!("slot_{slot}"),
            slot,
            dialect: ir::Dialect::Ksp,
            source: source.to_owned(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }
    }

    #[test]
    fn ep_preamps_8_13_constants_compile_and_drive_dsp_modes() {
        let tmp = TempDir::new("epp_consts");
        let wav = tmp.path().join("tone.wav");
        let frames = 24_000usize;
        let pcm: Vec<i16> = (0..frames)
            .map(|i| {
                let phase = (i as f64) * 330.0 * std::f64::consts::TAU / f64::from(RATE);
                (phase.sin() * 18_000.0) as i16
            })
            .collect();
        write_wav_mono_i16(&wav, RATE, &pcm);

        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let model =
            kontra_kontakt_effects::ep_preamps::model(kontra_kontakt_effects::ep_preamps::INIT);
        let effect = super::support::fx(model.build(&model.saved).expect("ep_preamps effect"));
        let src = "on init
        set_engine_par($ENGINE_PAR_EPP_EQ_MODE, $NI_EPP_EQ_MODE_ELECTRIC_C, -1, 0, 1)
        set_engine_par($ENGINE_PAR_EPP_ELECTRIC_C_BRILLIANT, 1000000, -1, 0, 1)
        set_engine_par($ENGINE_PAR_EPP_TREMOLO_MODE, $NI_EPP_TREMOLO_MODE_ELECTRIC_P, -1, 0, 1)
        set_engine_par($ENGINE_PAR_EPP_TREMOLO_AMOUNT, 850000, -1, 0, 1)
        message($NI_EPP_EQ_MODE_ELECTRIC_C & \" \" & $NI_EPP_TREMOLO_MODE_ELECTRIC_P & \" \" & get_engine_par($ENGINE_PAR_EPP_EQ_MODE, -1, 0, 1) & \" \" & get_engine_par($ENGINE_PAR_EPP_TREMOLO_MODE, -1, 0, 1))
    end on";
        let inst = ir::Instrument {
            name: "PhoenixEpp".into(),
            samples: vec![make_sample(&wav, frames as u64)],
            groups: vec![ir::Group {
                zones: vec![make_zone(frames as u64)],
                ..ir::Group::DEFAULT
            }],
            inserts: vec![Some(effect)],
            slot_models: vec![(ir::RackAt::Inserts, 0, model)],
            slot_shapes: ir::SlotShapes {
                saved_types: vec![(ir::RackAt::Inserts, 0, 58)],
                ..ir::SlotShapes::default()
            },
            scripts: vec![ksp_script(0, src)],
            ..ir::Instrument::DEFAULT
        };

        let (mut plan, diags) =
            kontra_prepare::prepare(&inst, RATE, &mut store, &|s| kontra_stream::open(s));
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        let compiled = kontra_ksp::compile(src, &[]).expect("compile EP preamp 8.13 KSP");
        plan.scripts = vec![kontra_host::script::plan(&compiled, &[], &[])];

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(engine.last_message(), "5 6 5 6");
        assert!(
            engine.unhandled_actions().is_empty(),
            "unhandled actions: {:?}",
            engine.unhandled_actions()
        );

        let mut block = [[0.0f32; 2]; BLOCK];
        engine.process(
            &mut block,
            &[Timed {
                at: SampleTime(0),
                body: note_on(60),
            }],
        );
        let energy: f32 = block.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum();
        assert!(
            energy > 1e-3,
            "EP preamp Electric C/P audio must render cleanly: {energy}"
        );
        assert!(block.iter().all(|f| f[0].is_finite() && f[1].is_finite()));
    }

    #[test]
    fn const_real_mod_and_comparisons_fold_and_finite_guard_sanitizes_nan_inf() {
        let src = "on init
        make_perfview
        declare const ~MOD_POS := 2.75 mod 1.0
        declare const ~MOD_NEG := -2.75 mod 1.0
        declare const $OK_CMP := (1.5 > 1.25) and (~MOD_POS = 0.75) and (~MOD_NEG = -0.75) and (2.0 <= 2.0) and (3.0 # 4.0)
        declare const $LEN := 1 + int(real($OK_CMP) * 3.0)
        declare %arr[$LEN]
        declare ui_slider $s (0, 1000)
        set_control_par_real(get_ui_id($s), $CONTROL_PAR_VALUE, 0.625)
        set_control_par_real_arr(get_ui_id($s), $CONTROL_PAR_VALUE, 0.375, 1)
        declare ~zero := 0.0
        declare ~nan_v
        declare ~inf_v
        ~nan_v := ~zero / ~zero
        ~inf_v := 1.0 / ~zero
        set_control_par_real(get_ui_id($s), $CONTROL_PAR_VALUE, ~nan_v)
        set_control_par_real(get_ui_id($s), $CONTROL_PAR_VALUE, ~inf_v)
        set_control_par_real_arr(get_ui_id($s), $CONTROL_PAR_VALUE, ~nan_v, 1)
        message(num_elements(%arr) & \" \" & int(~MOD_POS * 100.0) & \" \" & int(~MOD_NEG * 100.0) & \" \" & int(get_control_par_real(get_ui_id($s), $CONTROL_PAR_VALUE) * 1000.0) & \" \" & int(get_control_par_real_arr(get_ui_id($s), $CONTROL_PAR_VALUE, 1) * 1000.0))
    end on";

        let store = Store::new(StoreConfig::DEFAULT).expect("store");
        let compiled = kontra_ksp::compile(src, &[]).expect("compile const real mod & comparisons");
        let mut plan = Plan::new(Vec::new(), 16);
        plan.scripts = vec![kontra_host::script::plan(&compiled, &[], &[])];
        let engine = Engine::new(Arc::new(plan), store.client(), RATE);

        assert_eq!(
            engine.last_message(),
            "4 75 -75 625 375",
            "const real mod/comparisons must fold and NaN/Inf UI writes must be rejected"
        );
    }

    #[test]
    fn case_insensitive_preprocessor_and_folded_player_sustain_isolation() {
        let tmp = TempDir::new("sustain_iso");
        let wav = tmp.path().join("pad.wav");
        let frames = 48_000usize;
        let pcm = vec![12_000i16; frames];
        write_wav_mono_i16(&wav, RATE, &pcm);

        let player_src = "on init
        set_condition(no_sys_script_pedal)
        use_code_if(NO_SYS_SCRIPT_PEDAL)
            declare $player_armed := 1
        end_use_code
    end on";
        let synth_src = "on init
        set_condition(custom_flag)
        use_code_if(CUSTOM_FLAG)
            declare $ok := 1
        end_use_code
        reset_condition(Custom_Flag)
        use_code_if_not(custom_flag)
            message(\"synth_ready:\" & $ok)
        end_use_code
    end on";

        let mut player_slot = ksp_script(0, player_src);
        player_slot.player = true;
        let synth_slot = ksp_script(1, synth_src);

        // Case A: folded player (player=true, container=None) + sounding instrument script.
        // Case B: folded player + sounding instrument with 0 KSP scripts of its own.
        for scripts in [vec![player_slot.clone(), synth_slot], vec![player_slot]] {
            let has_synth_script = scripts.len() == 2;
            let (mut rack, mut audio) = new_rack();
            let inst = ir::Instrument {
                name: "FoldedSustain".into(),
                samples: vec![make_sample(&wav, frames as u64)],
                groups: vec![ir::Group {
                    envelope: ir::Envelope {
                        attack: 0.0,
                        hold: 0.0,
                        decay: 0.0,
                        sustain: 1.0,
                        release: 0.005,
                        ..ir::Envelope::GATE
                    },
                    zones: vec![make_zone(frames as u64)],
                    ..ir::Group::DEFAULT
                }],
                scripts,
                ..ir::Instrument::DEFAULT
            };
            rack.load_ir(0, inst, Some(tmp.path().join("Folded.nki")))
                .expect("load_ir");
            if has_synth_script {
                pump(&mut rack, &mut audio, 2);
                let msg = &rack.parts()[0]
                    .as_ref()
                    .expect("part")
                    .view
                    .as_ref()
                    .map_or("", |v| v.tree().message.as_str());
                let _ = msg;
            }

            // Engage CC #64 sustain pedal, play note 60, then release key while pedal stays down.
            audio.process(BLOCK, &[(0, Event::midi1(0xB0, 64, 127)), (0, note_on(60))]);
            audio.process(BLOCK, &[(0, note_off(60))]);
            for _ in 0..8 {
                audio.process(BLOCK, &[]);
            }
            let held_rms = rms_ch(audio.output(0, BLOCK), 0);
            assert!(
                held_rms > 0.1,
                "CC64 sustain pedal must keep voice sounding despite folded player NO_SYS_SCRIPT_PEDAL (has_synth_script={has_synth_script}, rms={held_rms})"
            );

            // Release CC #64 sustain pedal -> voice must release quickly.
            audio.process(BLOCK, &[(0, Event::midi1(0xB0, 64, 0))]);
            for _ in 0..8 {
                audio.process(BLOCK, &[]);
            }
            let released_rms = rms_ch(audio.output(0, BLOCK), 0);
            assert!(
                released_rms < 1e-3,
                "releasing CC64 must release sustained voice (rms={released_rms})"
            );
        }
    }

    #[test]
    fn midi_object_rescales_ticks_to_960_ppq_honors_export_area_idx_and_keeps_mf_get_mark_zero() {
        let tmp = TempDir::new("midi_960");
        let saves = tmp.path().join("saves");
        std::fs::create_dir_all(&saves).expect("saves dir");

        // Write a 480-PPQ SMF with two events:
        // - Track 0 note at tick 240 (0.5 beat -> 480 at 960 PPQ), length 120 (-> 240 at 960 PPQ)
        // - Track 0 note at tick 720 (1.5 beats -> 1440 at 960 PPQ), length 240 (-> 480 at 960 PPQ)
        let smf_480 = Smf {
            events: vec![
                midi_file::Event {
                    track: 0,
                    pos: 240,
                    command: 0x90,
                    byte1: 60,
                    byte2: 100,
                    length: 120,
                    ..midi_file::Event::default()
                },
                midi_file::Event {
                    track: 0,
                    pos: 720,
                    command: 0x90,
                    byte1: 67,
                    byte2: 110,
                    length: 240,
                    ..midi_file::Event::default()
                },
            ],
            division: 480,
            tracks: 1,
            area: Area {
                pos: (0, 960),
                ..Area::WHOLE
            },
        };
        let in_mid = tmp.path().join("pattern480.mid");
        std::fs::write(&in_mid, midi_file::write(&smf_480).expect("encode 480 mid"))
            .expect("write pattern480.mid");

        let out_mid = tmp.path().join("area0_out.mid");
        let src = format!(
            "on init
            make_perfview
            declare ui_label $drag (1, 1)
            declare $id
            declare $p0
            declare $l0
            declare $p1
            declare $l1
            declare $mk
            $id := mf_insert_file(\"{in_mid}\", 0, 960, 0)
            mf_get_first(-1)
            $p0 := mf_get_pos()
            $l0 := mf_get_length()
            mf_set_mark(mf_get_id(), $MARK_1, 1)
            $mk := mf_get_mark(mf_get_id(), $MARK_1)
            mf_get_next(-1)
            $p1 := mf_get_pos()
            $l1 := mf_get_length()
            mf_set_num_export_areas(4)
            mf_set_export_area(\"second\", 2000, 3000, 0, 0)
            mf_copy_export_area(2)
            mf_set_export_area(\"first\", 960, 1920, 0, 0)
            set_control_par(get_ui_id($drag), $CONTROL_PAR_MIDI_EXPORT_AREA_IDX, 2)
            message($p0 & \" \" & $l0 & \" \" & $p1 & \" \" & $l1 & \" \" & $mk)
        end on
        on note
            $id := save_midi_file(\"{out_mid}\")
        end on",
            in_mid = in_mid.display(),
            out_mid = out_mid.display(),
        );

        // 1. Direct real Engine check on `on init` message:
        // pos_offset = 960 + (240 @ 480->960 = 480) => 1440, length = 240;
        // second event: 960 + (720 @ 480->960 = 1440) => 2400, length = 480;
        // mf_get_mark golden invariant => 0!
        {
            let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
            let check_inst = ir::Instrument {
                name: "MidiCheck".into(),
                scripts: vec![ksp_script(0, &src)],
                ..ir::Instrument::DEFAULT
            };
            let loaded = kontra_host::instrument::build(check_inst, RATE, &mut store);
            assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
            let engine = Engine::new(Arc::new(loaded.plan), store.client(), RATE);
            assert_eq!(engine.last_message(), "1440 240 2400 480 0");
        }

        // 2. Full Rack + RackAudio proof for `save_midi_file` (area 0: [960..1920] -> key 60)
        //    vs `request_midi_export(0, 2)` (area 2: [2000..3000] -> key 67), both at 960 PPQ!
        let (mut rack, mut audio) = new_rack();
        rack.set_saves(saves.clone());
        let inst = ir::Instrument {
            name: "MidiAreas".into(),
            scripts: vec![ksp_script(0, &src)],
            ..ir::Instrument::DEFAULT
        };
        rack.load_ir(0, inst, Some(tmp.path().join("MidiAreas.nki")))
            .expect("load_ir");

        audio.process(BLOCK, &[(0, note_on(60))]);
        pump(&mut rack, &mut audio, 12);

        let saved_area0 = saves.join(out_mid.strip_prefix("/").unwrap_or(&out_mid));
        let area0_bytes = std::fs::read(&saved_area0).expect("read save_midi_file output");
        let parsed_area0 = midi_file::read(&area0_bytes).expect("parse area0 mid");
        assert_eq!(parsed_area0.division, 960);
        assert_eq!(parsed_area0.events.len(), 1);
        assert_eq!(parsed_area0.events[0].byte1, 60);
        // Relative to area0 start (960): event at 1440 shifts to 480, length 240.
        assert_eq!(
            (parsed_area0.events[0].pos, parsed_area0.events[0].length),
            (480, 240)
        );

        assert!(rack.request_midi_export(0, 2));
        pump(&mut rack, &mut audio, 6);
        let area2_path = rack
            .take_exported_midi()
            .expect("drag-out export for area_idx=2");
        let area2_bytes = std::fs::read(&area2_path).expect("read area2 mid");
        let _ = std::fs::remove_file(&area2_path);
        let parsed_area2 = midi_file::read(&area2_bytes).expect("parse area2 mid");
        assert_eq!(parsed_area2.division, 960);
        assert_eq!(parsed_area2.events.len(), 1);
        assert_eq!(parsed_area2.events[0].byte1, 67);
        // Relative to area2 start (2000): event at 2400 shifts to 400, length 480.
        assert_eq!(
            (parsed_area2.events[0].pos, parsed_area2.events[0].length),
            (400, 480)
        );
    }

    #[test]
    fn snapshot_recall_uses_unmutated_base_plan_applies_snapshot_state_and_resolves_nksn_skins() {
        let tmp = TempDir::new("snapshot_recall");
        let lib_dir = tmp.path().join("ElectricKeysLib");
        let inst_dir = lib_dir.join("Instruments");
        let pic_dir = lib_dir.join("Resources/pictures");
        let user_snaps = tmp.path().join("UserContent/Snapshots/Phoenix");
        std::fs::create_dir_all(&inst_dir).expect("inst dir");
        std::fs::create_dir_all(&pic_dir).expect("pic dir");
        std::fs::create_dir_all(&user_snaps).expect("user snaps dir");

        // Skin resource exists ONLY under base `.nki` library `Resources/pictures/`,
        // NOT near the user `.nksn` snapshot folder!
        write_png_header(&pic_dir.join("phoenix_knob.png"), 48, 240);
        std::fs::write(
            pic_dir.join("phoenix_knob.txt"),
            "Number of Animations: 5\nHorizontal Animation: no\n",
        )
        .expect("write skin txt");

        // Sample has silence for frames [0..24000) and loud DC for frames [24000..48000):
        // Snapshot A shifts zone sample-start to 24000; Snapshot B does NOT touch sample-start
        // and therefore MUST play from frame 0 (silent head) with zero leakage from Snapshot A!
        let wav = lib_dir.join("Samples/tine.wav");
        let mut pcm = vec![0i16; 24_000];
        pcm.extend(std::iter::repeat_n(16_000i16, 24_000));
        write_wav_mono_i16(&wav, RATE, &pcm);

        let base_nki = inst_dir.join("Phoenix.nki");
        std::fs::write(&base_nki, b"").expect("placeholder base nki path");

        let src = "on init
        make_perfview
        set_snapshot_type(0)
        declare ui_knob $mode (0, 10, 1)
        make_persistent($mode)
        declare ui_level_meter $meter
        declare $z_id
    end on
    on persistence_changed
        if ($mode = 1)
            $z_id := set_zone_par(0, $ZONE_PAR_SAMPLE_START, 24000)
        end if
        if ($mode = 2)
            set_control_par_str(get_ui_id($mode), $CONTROL_PAR_PICTURE, \"phoenix_knob\")
        end if
    end on";

        let (mut rack, mut audio) = new_rack();
        let base_inst = ir::Instrument {
            name: "Phoenix".into(),
            source_path: Some(base_nki.clone()),
            library_path: Some(lib_dir.clone()),
            samples: vec![make_sample(&wav, 48_000)],
            groups: vec![ir::Group {
                zones: vec![make_zone(48_000)],
                ..ir::Group::DEFAULT
            }],
            scripts: vec![ksp_script(0, src)],
            ..ir::Instrument::DEFAULT
        };
        rack.load_ir(0, base_inst.clone(), Some(base_nki.clone()))
            .expect("load base_inst");
        pump(&mut rack, &mut audio, 4);

        // 1. Recall Snapshot A (`$mode 1`): mutates zone 0 sample-start to 24000 (loud region).
        let snap_a_path = user_snaps.join("SnapA.nksn");
        let preset_a = Preset {
            name: "SnapA".into(),
            base: base_nki.clone(),
            saved: vec![vec!["$mode 1".into()]],
            effects: false,
        };
        assert!(rack.recall(0, &preset_a, Some(&snap_a_path)));
        pump(&mut rack, &mut audio, 8);
        assert_eq!(
            rack.parts()[0]
                .as_ref()
                .expect("part")
                .plan
                .as_ref()
                .expect("plan")
                .zones[0]
                .region
                .start,
            24_000,
            "Snapshot A must shift zone 0 sample-start to 24000"
        );
        audio.process(BLOCK, &[(0, note_on(60))]);
        audio.process(BLOCK, &[]);
        assert!(
            rms_ch(audio.output(0, BLOCK), 0) > 0.1,
            "Snapshot A must immediately sound the offset region"
        );
        audio.process(BLOCK, &[(0, note_off(60))]);

        // 2. Recall Snapshot B (`$mode 2`) at external user `.nksn` path:
        //    - Must start from clean `base_plan` (`region.start == 0`, NO leakage of 24000 from SnapA!).
        //    - Must resolve `phoenix_knob` skin metadata from `base_nki`'s `Resources/pictures/`
        //      during `View::refresh` even when `p.path` is in `UserContent/Snapshots/.../SnapB.nksn`!
        let snap_b_path = user_snaps.join("SnapB.nksn");
        let preset_b = Preset {
            name: "SnapB".into(),
            base: base_nki.clone(),
            saved: vec![vec!["$mode 2".into()]],
            effects: false,
        };
        assert!(rack.recall(0, &preset_b, Some(&snap_b_path)));
        // Exercise meter sync before `tick()` to prove `set_meters` never poisons `View`'s library cache
        // with the `.nksn` user folder path.
        if let Some(p) = rack.parts()[0].as_ref() {
            assert_eq!(p.path.as_deref(), Some(snap_b_path.as_path()));
            assert_eq!(p.source.as_deref(), Some(base_nki.as_path()));
        }
        let meters = rack.meters();
        rack.update_nui_meters(&meters);
        pump(&mut rack, &mut audio, 8);

        let p = rack.parts()[0].as_ref().expect("part after SnapB");
        assert_eq!(
            p.plan.as_ref().expect("plan").zones[0].region.start,
            0,
            "Snapshot B recall must start from clean unmutated base_plan without Snapshot A leakage"
        );
        let tree = p.view.as_ref().expect("view").tree();
        let skin_asset = tree
            .assets
            .iter()
            .find(|a| a.path.contains("phoenix_knob"))
            .expect("phoenix_knob asset in UI tree after View::refresh");
        let kontra_ui_model::AssetKind::Image(meta) = skin_asset.kind else {
            panic!("expected Image asset kind for phoenix_knob");
        };
        assert_eq!(meta.frames, 5);
        let sz = meta
            .size
            .expect("phoenix_knob PNG frame dimensions resolved from base .nki library");
        assert_eq!((sz.width, sz.height), (48.0, 48.0));

        // 3. Direct proof of `kontra_prepare::apply_snapshot` applying group mute/gain, zone start,
        //    bus gain/mute, and insert FX onto a clean base `Plan` without reloading samples.
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let (base_plan, _) =
            kontra_prepare::prepare(&base_inst, RATE, &mut store, &|s| kontra_stream::open(s));
        let orig_sample_ptr = Arc::as_ptr(&base_plan.zones[0].region.sample);
        let mut snap_ir = base_inst;
        snap_ir.groups[0].muted = true;
        snap_ir.groups[0].volume_db = -6.0;
        snap_ir.groups[0].zones[0].start = 12_000;
        let mut bus0 = ir::Bus::new("Bus 1");
        bus0.volume_db = -3.0;
        bus0.muted = true;
        snap_ir.buses = vec![bus0];

        let mut rebuilt = base_plan;
        let mut snap_diags = Vec::new();
        kontra_prepare::apply_snapshot(
            &mut rebuilt,
            &snap_ir,
            RATE,
            &store.client(),
            &mut snap_diags,
        );
        assert!(snap_diags.is_empty(), "{snap_diags:?}");
        assert!(rebuilt.groups[0].muted);
        assert!((rebuilt.groups[0].level.gain - 0.501_187).abs() < 1e-3);
        assert_eq!(rebuilt.zones[0].region.start, 12_000);
        assert_eq!(
            Arc::as_ptr(&rebuilt.zones[0].region.sample),
            orig_sample_ptr,
            "apply_snapshot must reuse resident sample Arc without re-reading disk"
        );
        assert!(rebuilt.buses[0].muted);
    }

    #[test]
    fn dynamic_auto_align_invalidates_stale_delays_and_holds_on_live_sample_start_edits() {
        let tmp = TempDir::new("auto_align_inval");
        let wav = tmp.path().join("hit.wav");
        let pcm = vec![16_000i16; 24_000];
        write_wav_mono_i16(&wav, RATE, &pcm);

        let src = "on init
        declare $id
    end on
    on controller
        if ($CC_NUM = 20)
            $id := set_zone_par(0, $ZONE_PAR_SAMPLE_START, 128)
        end if
    end on";

        let (mut rack, mut audio) = new_rack();
        let inst = ir::Instrument {
            name: "AlignedHit".into(),
            samples: vec![make_sample(&wav, 24_000)],
            groups: vec![ir::Group {
                zones: vec![make_zone(24_000)],
                ..ir::Group::DEFAULT
            }],
            scripts: vec![ksp_script(0, src)],
            ..ir::Instrument::DEFAULT
        };
        rack.load_ir(0, inst, Some(tmp.path().join("AlignedHit.nki")))
            .expect("load_ir");
        pump(&mut rack, &mut audio, 2);

        // 1. Arm auto-align cached delays + 6-block pre-hold: note-on must stay silent during block 0.
        rack.set_delays(0, vec![(127, Some(32.0), Some(32.0))]);
        rack.set_hold(0, Hold::flat((6 * BLOCK) as u32));
        rack.tick();
        audio.process(BLOCK, &[]);
        assert!(rack.parts()[0].as_ref().expect("part").delays.is_some());

        // Edit-tab live `EditOp::SetZoneSampleStart` must clear `p.delays` and reset Hold to 0!
        let edit = EditOp::SetZoneSampleStart {
            group: 0,
            zone: 0,
            start: 64,
            end: 24_000,
        };
        rack.apply_edit(0, 1, edit.clone(), edit);
        pump(&mut rack, &mut audio, 2);
        assert!(
            rack.parts()[0].as_ref().expect("part").delays.is_none(),
            "EditOp::SetZoneSampleStart must invalidate cached auto-align delays"
        );

        // Note now plays immediately in block 0 (zero stale 6-block hold!).
        audio.process(BLOCK, &[(0, note_on(60))]);
        assert!(
            rms_ch(audio.output(0, BLOCK), 0) > 0.1,
            "after EditOp::SetZoneSampleStart invalidation, note must sound immediately without stale hold"
        );
        audio.process(BLOCK, &[(0, note_off(60))]);
        pump(&mut rack, &mut audio, 4);

        // 2. Re-arm auto-align delays + 6-block pre-hold, then trigger KSP live `set_zone_par`
        //    on `$ZONE_PAR_SAMPLE_START` via CC #20: must also invalidate `p.delays` and clear hold!
        rack.set_delays(0, vec![(127, Some(28.0), Some(28.0))]);
        rack.set_hold(0, Hold::flat((6 * BLOCK) as u32));
        pump(&mut rack, &mut audio, 2);
        assert!(rack.parts()[0].as_ref().expect("part").delays.is_some());

        audio.process(BLOCK, &[(0, Event::midi1(0xB0, 20, 127))]);
        pump(&mut rack, &mut audio, 8);
        assert!(
            rack.parts()[0].as_ref().expect("part").delays.is_none(),
            "KSP live set_zone_par($ZONE_PAR_SAMPLE_START) must invalidate cached auto-align delays"
        );

        audio.process(BLOCK, &[(0, note_on(60))]);
        assert!(
            rms_ch(audio.output(0, BLOCK), 0) > 0.1,
            "after KSP sample-start edit invalidation, note must sound immediately without stale hold"
        );
    }

    #[test]
    fn midi_export_areas_support_1_based_slots_1_through_512_and_clear_on_mf_reset() {
        let tmp = TempDir::new("midi_export_1_to_512");
        let src = r#"on init
        declare $id
        mf_set_buffer_size(32)
        $id := mf_insert_event(0, 0, $MIDI_COMMAND_NOTE_ON, 62, 100)
        mf_set_event_par($id, $EVENT_PAR_NOTE_LENGTH, 240)
        mf_set_num_export_areas(1)
        mf_set_export_area("slot1", 0, 480, 0, 0)
        mf_copy_export_area(1)
    end on
    on controller
        if (%CC[20] = 1)
            $id := mf_insert_event(0, 960, $MIDI_COMMAND_NOTE_ON, 74, 110)
            mf_set_event_par($id, $EVENT_PAR_NOTE_LENGTH, 360)
            mf_set_num_export_areas(512)
            mf_set_export_area("slot512", 960, 1440, 0, 0)
            mf_copy_export_area(512)
        end if
        if (%CC[20] = 2)
            mf_reset()
            mf_set_buffer_size(16)
            $id := mf_insert_event(0, 960, $MIDI_COMMAND_NOTE_ON, 65, 95)
            mf_set_event_par($id, $EVENT_PAR_NOTE_LENGTH, 120)
        end if
    end on"#;

        let (mut rack, mut audio) = new_rack();
        let inst = ir::Instrument {
            name: "MidiSlots512".into(),
            scripts: vec![ksp_script(0, src)],
            ..ir::Instrument::DEFAULT
        };
        rack.load_ir(0, inst, Some(tmp.path().join("MidiSlots512.nki")))
            .expect("load_ir");
        pump(&mut rack, &mut audio, 4);

        // 1. `mf_set_num_export_areas(1)` + `mf_copy_export_area(1)` + `request_midi_export(0, 1)`:
        assert!(rack.request_midi_export(0, 1));
        pump(&mut rack, &mut audio, 6);
        let area1_path = rack
            .take_exported_midi()
            .expect("drag-out export for 1-based area_idx=1");
        let area1_bytes = std::fs::read(&area1_path).expect("read area1 mid");
        let _ = std::fs::remove_file(&area1_path);
        let parsed_area1 = midi_file::read(&area1_bytes).expect("parse area1 mid");
        assert_eq!(parsed_area1.events.len(), 1);
        assert_eq!(parsed_area1.events[0].byte1, 62);
        assert_eq!(
            (parsed_area1.events[0].pos, parsed_area1.events[0].length),
            (0, 240)
        );

        // 2. `mf_set_num_export_areas(512)` + `mf_copy_export_area(512)` + `request_midi_export(0, 512)`:
        audio.process(BLOCK, &[(0, Event::midi1(0xB0, 20, 1))]);
        pump(&mut rack, &mut audio, 4);
        assert!(rack.request_midi_export(0, 512));
        pump(&mut rack, &mut audio, 6);
        let area512_path = rack
            .take_exported_midi()
            .expect("drag-out export for 1-based area_idx=512");
        let area512_bytes = std::fs::read(&area512_path).expect("read area512 mid");
        let _ = std::fs::remove_file(&area512_path);
        let parsed_area512 = midi_file::read(&area512_bytes).expect("parse area512 mid");
        assert_eq!(parsed_area512.events.len(), 1);
        assert_eq!(parsed_area512.events[0].byte1, 74);
        assert_eq!(
            (
                parsed_area512.events[0].pos,
                parsed_area512.events[0].length
            ),
            (0, 360)
        );

        // 3. `mf_reset()` resets `m.areas` back to only edit buffer `areas[0]`, so requesting
        //    stale area `512` returns no exported file while area `0` still exports the fresh event!
        audio.process(BLOCK, &[(0, Event::midi1(0xB0, 20, 2))]);
        pump(&mut rack, &mut audio, 4);
        assert!(rack.request_midi_export(0, 512));
        pump(&mut rack, &mut audio, 6);
        assert!(
            rack.take_exported_midi().is_none(),
            "mf_reset() must clear previously resized export areas 1..=512"
        );
        assert!(rack.request_midi_export(0, 0));
        pump(&mut rack, &mut audio, 6);
        let area0_path = rack
            .take_exported_midi()
            .expect("edit buffer area 0 must remain valid after mf_reset");
        let area0_bytes = std::fs::read(&area0_path).expect("read area0 mid");
        let _ = std::fs::remove_file(&area0_path);
        let parsed_area0 = midi_file::read(&area0_bytes).expect("parse area0 mid");
        assert_eq!(parsed_area0.events.len(), 1);
        assert_eq!(parsed_area0.events[0].byte1, 65);
    }
}
