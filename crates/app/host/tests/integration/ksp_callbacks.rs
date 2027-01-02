//! KSP callback dispatch, note/release/wait/fade/MIDI/PGS/UI control tests.
#![cfg(test)]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use crate::support;

mod callbacks {
    use std::sync::Arc;

    use kontra_engine::{Atom, Engine, Event, Plan, Region, SampleTime, Timed, Zone};
    use kontra_stream::{BlobKey, MemSource, Store, StoreConfig};

    use super::support::{
        MONO_F32 as FMT, RATE, dc_zone as zone, dc_zone_tagged, engine_level as level,
        ksp_engine as engine, ksp_engine_plan, ksp_engine_with_files as engine_with_files,
        timed_cc as cc, timed_off as off, timed_on as on,
    };

    /// The events sent in each block of one case.
    type Blocks = Vec<Vec<Timed<Event>>>;

    /// `and` / `or` skip their right side once the left decides (Kontakt 8.13,
    /// tools/kontakt-oracle/probes/ksp/short_circuit.kspp): the guards here never
    /// read `%a[-1]`, and the right side runs when the left leaves it open.
    #[test]
    fn and_or_skip_their_right_side_once_the_left_decides() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare %a[2] := (0, 1)
            declare $i := -1
        end on
        on note
            disallow_group($ALL_GROUPS)
            if ($i # -1 and %a[$i] = 1)
                allow_group(0)
            end if
            if ($i = -1 or %a[$i] = 0)
                $i := 1
            end if
            if ($i # -1 and %a[$i] = 1)
                allow_group(1)
            end if
        end on",
        );
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        assert_eq!(e.script_faults().first().map(|f| f.out_of_range), Some(0));
    }
    /// Kontakt's `real_to_int` of a NaN is 42 (measured; `kontra_ksp`'s
    /// `NAN_INT`): Dolce's start offset hangs on it.
    #[test]
    fn a_real_zero_over_zero_converts_as_kontakt_does() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $z := 0
        end on
        on note
            disallow_group($ALL_GROUPS)
            allow_group(real_to_int(int_to_real(127) * int_to_real($z) / int_to_real($z)) - 41)
        end on",
        );
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    }
    #[test]
    fn the_script_chooses_the_groups_that_play() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
        let mut e = engine(
            &store,
            zones,
            "on note
            disallow_group($ALL_GROUPS)
            allow_group(1)
        end on",
        );
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    }
    #[test]
    fn an_ignored_note_plays_its_child_until_released() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 72..=72;
        let mut e = engine(
            &store,
            vec![z],
            "on init
            declare $child
        end on
        on note
            ignore_event($EVENT_ID)
            $child := play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, -1)
        end on
        on release
            message(\"released \" & $EVENT_NOTE)
        end on",
        );
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        assert_eq!(level(&mut e, &[off(60)]), 0.0);
        // The child's own note-off runs the release callback too, after its parent's.
        assert_eq!(e.last_message(), "released 72");
        assert_eq!(e.active_voices(), 0);
    }
    /// A multi's MIDI player slot runs in front of the sounding slot's own
    /// script: the note it makes reaches that script as the slot's own note and
    /// plays the zone, while the key it ignored never does.
    #[test]
    fn a_players_note_plays_through_the_script_after_it() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 72..=72;
        let player = kontra_ksp::compile(
            "on note
            ignore_event($EVENT_ID)
            play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, -1)
        end on",
            &[],
        )
        .unwrap();
        let synth = kontra_ksp::compile(
            "on note
            message(\"heard \" & $EVENT_NOTE)
        end on",
            &[],
        )
        .unwrap();
        let mut plan = Plan::new(vec![z], 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.scripts = [player, synth]
            .iter()
            .map(|s| kontra_host::script::plan(s, &[], &[]))
            .collect();
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        assert_eq!(e.last_message(), "heard 72");
        assert_eq!(level(&mut e, &[off(60)]), 0.0);
        assert_eq!(e.active_voices(), 0);
    }
    /// Ignores the note it is handed and sounds its own until that one's release.
    const PORTAMENTO: &str = "on init
            declare $own
        end on
        on note
            ignore_event($EVENT_ID)
            $own := play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, 0)
        end on
        on release
            if ($EVENT_NOTE = 72)
                message(\"released\")
                note_off($own)
            end if
        end on";

    /// `zones` played through `sources`, one script slot each.
    fn scripted(store: &Store, zones: Vec<Zone>, sources: &[&str]) -> Engine {
        Engine::new(
            Arc::new(scripted_plan(zones, sources)),
            store.client(),
            RATE,
        )
    }
    fn scripted_plan(zones: Vec<Zone>, sources: &[&str]) -> Plan {
        let mut plan = Plan::new(zones, 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.scripts = sources
            .iter()
            .map(|s| kontra_host::script::plan(&kontra_ksp::compile(s, &[]).unwrap(), &[], &[]))
            .collect();
        plan
    }
    /// A portamento script after another one ignores the note it is handed and
    /// sounds its own until that note's release: the ignored child has no voice,
    /// yet hears the key go up.
    #[test]
    fn an_ignored_child_still_hears_its_keys_release() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 72..=72;
        let mut e = scripted(
            &store,
            vec![z],
            &[
                "on note
            ignore_event($EVENT_ID)
            play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, -1)
        end on",
                PORTAMENTO,
            ],
        );
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
        assert_eq!(e.last_message(), "");
        assert!((level(&mut e, &[cc(64, 127), off(60)]) - 0.5).abs() < 1e-3);
        assert_eq!(level(&mut e, &[cc(64, 0)]), 0.0);
        assert_eq!(e.last_message(), "released");
        assert_eq!(e.active_voices(), 0);
    }
    /// The ignored child of a note with no set length waits as long as that one
    /// sounds: `end` is what its script does at key-up; its sample is short.
    fn child_of_untimed(end: &str) -> (Engine, usize) {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut parent = dc_zone_tagged(&mut store, "short", 0.5, 0, 12_000);
        (parent.keys, parent.root) = (84..=84, 84);
        let mut own = zone(&mut store, 0.5, 0);
        (own.keys, own.root) = (72..=72, 72);
        let first = format!(
            "on init
            declare $parent
        end on
        on note
            ignore_event($EVENT_ID)
            $parent := play_note(84, $EVENT_VELOCITY, 0, 0)
        end on
        on release
            {end}
        end on"
        );
        let mut e = scripted(
            &store,
            vec![parent, own],
            &[
                &first,
                "on note
            if ($EVENT_NOTE = 84)
                play_note(72, $EVENT_VELOCITY, 0, -1)
            end if
        end on",
                "on init
            declare $own
        end on
        on note
            if ($EVENT_NOTE = 72)
                ignore_event($EVENT_ID)
                $own := play_note(72, $EVENT_VELOCITY, 0, 0)
            end if
        end on
        on release
            if ($EVENT_NOTE = 72)
                message(\"released\")
                note_off($own)
            end if
        end on",
            ],
        );
        assert!((level(&mut e, &[on(60)]) - 1.0).abs() < 1e-3);
        assert!((level(&mut e, &[]) - 1.0).abs() < 1e-3);
        let mut ended = 0;
        for events in [&[off(60)][..], &[], &[]] {
            level(&mut e, events);
            ended += e.ended().len();
        }
        (e, ended)
    }
    #[test]
    fn an_ignored_child_hears_its_untimed_parents_note_off() {
        let (e, _) = child_of_untimed("note_off($parent)");
        assert_eq!(e.last_message(), "released");
        assert_eq!(e.active_voices(), 0);
    }
    #[test]
    fn an_ignored_child_goes_with_a_parent_that_fell_silent() {
        let (e, ended) = child_of_untimed("");
        assert_eq!(e.last_message(), "");
        assert_eq!(e.active_voices(), 1);
        // The key's note, the parent and the child; only `$own` is left.
        assert_eq!(ended, 3);
    }
    /// An arpeggiator's timed note, ignored by the script after it: its length
    /// still ends in `on release`, with the key down.
    #[test]
    fn an_ignored_timed_note_still_hears_its_end() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 72..=72;
        let mut e = scripted(
            &store,
            vec![z],
            &[
                "on note
            ignore_event($EVENT_ID)
            play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, 200000)
        end on",
                PORTAMENTO,
            ],
        );
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
        // 200 ms = 9600 frames: inside the third 4096-frame block.
        level(&mut e, &[]);
        assert_eq!(level(&mut e, &[]), 0.0);
        assert_eq!(e.last_message(), "released");
        assert_eq!(e.active_voices(), 0);
    }
    /// A script's note that is only kept for its release is not a held key:
    /// with the pedal down, the key itself still sounds.
    #[test]
    fn an_ignored_script_note_does_not_stop_its_key() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 60..=60;
        let mut plan = scripted_plan(
            vec![z],
            &[
                "on note
            if ($EVENT_NOTE = 36)
                play_note(60, $EVENT_VELOCITY, 0, 200000)
            end if
        end on",
                "on note
            if (get_event_par($EVENT_ID, $EVENT_PAR_SOURCE) # -1)
                ignore_event($EVENT_ID)
            end if
        end on
        on release
            message(\"released \" & $EVENT_NOTE)
        end on",
            ],
        );
        plan.sustain_pedal = kontra_engine::SustainPedal::SustainNoRetrigger;
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(level(&mut e, &[on(36)]), 0.0);
        assert!((level(&mut e, &[cc(64, 127), on(60)]) - 0.5).abs() < 1e-3);
        level(&mut e, &[]);
        assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
        assert_eq!(e.last_message(), "released 60");
    }
    /// Nor does such a note meet a group's "start on key" condition.
    #[test]
    fn an_ignored_script_note_is_no_held_key_to_a_group() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 60..=60;
        let mut e = scripted(
            &store,
            vec![z],
            &[
                "on note
            if ($EVENT_NOTE = 36)
                play_note(40, $EVENT_VELOCITY, 0, 200000)
            end if
        end on",
                "on init
            set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, $START_CRITERIA_ON_KEY, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_KEY_MIN, 40, 0, 0, -1)
            set_engine_par($ENGINE_PAR_START_CRITERIA_KEY_MAX, 40, 0, 0, -1)
        end on
        on note
            if (get_event_par($EVENT_ID, $EVENT_PAR_SOURCE) # -1)
                ignore_event($EVENT_ID)
            end if
        end on
        on release
        end on",
            ],
        );
        assert_eq!(level(&mut e, &[on(36)]), 0.0);
        assert_eq!(level(&mut e, &[on(60)]), 0.0);
        assert_eq!(level(&mut e, &[off(60), on(40)]), 0.0);
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    }
    /// Una Corda: the script ignores the key's note and plays a child for its
    /// length, then ignores the key's release too (it only tracks its own ids).
    /// The key is up all the same: the child ends (play_note -1). It held at
    /// full level for good before.
    #[test]
    fn a_child_ends_with_its_key_even_when_the_keys_release_is_ignored() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 72..=72;
        let mut e = engine(
            &store,
            vec![z],
            "on init
            declare $child
        end on
        on note
            ignore_event($EVENT_ID)
            $child := play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, -1)
        end on
        on release
            if ($EVENT_ID # $child)
                ignore_event($EVENT_ID)
            else
                message(\"released \" & $EVENT_NOTE)
            end if
        end on",
        );
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        assert_eq!(level(&mut e, &[off(60)]), 0.0);
        assert_eq!(e.last_message(), "released 72");
        assert_eq!(e.active_voices(), 0);
    }
    /// Una Corda's pedal: the child's own release, sent by its key's, is ignored
    /// while the pedal is down and the child rings on (native rings 3 s past the
    /// key-up); the pedal-up `note_off` ends it.
    #[test]
    fn a_child_whose_own_release_is_ignored_rings_until_its_note_off() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 72..=72;
        let mut e = engine(
            &store,
            vec![z],
            "on init
            declare $child
        end on
        on note
            ignore_event($EVENT_ID)
            $child := play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, -1)
        end on
        on release
            ignore_event($EVENT_ID)
        end on
        on controller
            note_off($child)
        end on",
        );
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        assert!((level(&mut e, &[off(60)]) - 0.5).abs() < 1e-3, "held");
        assert_eq!(level(&mut e, &[cc(64, 0)]), 0.0);
        assert_eq!(e.active_voices(), 0);
    }
    /// CHORUS and Dolce: `on release` waits a millisecond, then plays its
    /// release sample on `$EVENT_NOTE` and takes the key out of its legato
    /// buffer. Once the ignored key's note left the ledger (a block boundary
    /// within the wait) `$EVENT_NOTE` read 0: the key stayed in the buffer,
    /// and every release after it played a looped sustain held for good.
    #[test]
    fn a_callback_knows_its_event_after_a_wait() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = zone(&mut store, 0.5, 0);
        let mut e = engine(
            &store,
            vec![z],
            "on note
            ignore_event($EVENT_ID)
        end on
        on release
            wait(100000)
            message($EVENT_NOTE & \",\" & $EVENT_VELOCITY)
        end on",
        );
        level(&mut e, &[on(60)]);
        level(&mut e, &[off(60)]);
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "60,127");
    }
    /// KSP manual: `$EVENT_PAR_ZONE_ID` is the highest zone ID when several
    /// zones sound for one event, not the first voice's.
    #[test]
    fn zone_id_reads_the_highest_sounding_zone() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut high, mut low) = (zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 0));
        (high.id, low.id) = (7, 3);
        let mut e = engine(
            &store,
            vec![low, high],
            "on note
            wait(1000)
            message(get_event_par($EVENT_ID, $EVENT_PAR_ZONE_ID))
        end on",
        );
        level(&mut e, &[on(60)]);
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "7");
    }
    /// Areia: under the sustain pedal the script keeps its own note playing,
    /// and at pedal-up ends each one whose key is up (`%KEY_DOWN` 0: the key,
    /// not its sound, KSP manual). A pedalled key read as still down, and the
    /// note held for good.
    #[test]
    fn at_pedal_up_a_script_sees_the_keys_it_held_as_up() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = zone(&mut store, 0.5, 0);
        let mut e = engine(
            &store,
            vec![z],
            "on init
            declare $id
            declare $pedal
        end on
        on note
            ignore_event($EVENT_ID)
            $id := play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, 0)
        end on
        on release
            if ($pedal = 0)
                note_off($id)
            end if
        end on
        on controller
            if ($CC_NUM = 64)
                $pedal := %CC[64] / 64
                if ($pedal = 0 and %KEY_DOWN[60] = 0)
                    note_off($id)
                end if
            end if
        end on",
        );
        let pedal = |value| Timed {
            at: SampleTime(0),
            body: Event::midi1(0xB0, 64, value),
        };
        assert!((level(&mut e, &[on(60), pedal(127)]) - 0.5).abs() < 1e-3);
        // Key up under the pedal: still sounding.
        assert!((level(&mut e, &[off(60)]) - 0.5).abs() < 1e-3);
        assert_eq!(level(&mut e, &[pedal(0)]), 0.0);
        level(&mut e, &[]);
        assert_eq!(e.active_voices(), 0);
    }
    /// Kontakt runs `on release` at the key-up and again at pedal-up for each
    /// note the pedal held, after `on controller` (oracle, sine probe, Kontakt 8:
    /// "release,60,cc64=127" at the key-up, "release,60,cc64=0" at pedal-up).
    #[test]
    fn pedal_up_runs_on_release_again_for_the_notes_it_held() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = engine(
            &store,
            Vec::new(),
            "on init
            declare $n
        end on
        on release
            inc($n)
            message($n & \",\" & %CC[64])
        end on",
        );
        level(&mut e, &[cc(64, 127), on(60)]);
        level(&mut e, &[off(60)]);
        assert_eq!(e.last_message(), "1,127");
        level(&mut e, &[cc(64, 0)]);
        assert_eq!(e.last_message(), "2,0");
    }
    #[test]
    fn wait_starts_a_note_on_its_exact_sample_at_any_block_size() {
        let source = "on note
        ignore_event($EVENT_ID)
        wait(10000)
        play_note($EVENT_NOTE, 127, 0, -1)
    end on";
        for block in [64, 100, 480, 1024] {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let z = zone(&mut store, 0.5, 0);
            let mut e = engine(&store, vec![z], source);
            let mut rendered = Vec::new();
            let mut input = vec![on(60)];
            while rendered.len() < 2048 {
                let mut out = vec![[0.0; 2]; block];
                e.process(&mut out, &input);
                input.clear();
                rendered.extend(out.iter().map(|f| f[0]));
            }
            let onset = rendered.iter().position(|&v| v != 0.0);
            assert_eq!(onset, Some(480), "block {block}");
        }
    }
    #[test]
    fn the_controller_callback_sees_and_can_swallow_a_controller() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut low = zone(&mut store, 0.25, 0);
        low.start = vec![(kontra_engine::ir::Join::And, Atom::Cc(1, 0..=63))];
        let mut high = zone(&mut store, 0.5, 0);
        high.start = vec![(kontra_engine::ir::Join::And, Atom::Cc(1, 64..=127))];
        let mut e = engine(
            &store,
            vec![low, high],
            "on controller
            message(%CC[$CC_NUM])
            if ($CC_NUM = 1)
                ignore_controller
            end if
        end on",
        );
        let cc = Timed {
            at: SampleTime(0),
            body: Event::midi1(0xB0, 1, 100),
        };
        let got = level(&mut e, &[cc, on(60)]);
        assert!((got - 0.25).abs() < 1e-3);
        assert_eq!(e.last_message(), "100");
    }
    /// Areia's script runs its init and note callbacks on the engine without faults.
    #[test]
    fn areia_runs_on_the_engine() {
        let Some(path) = std::env::var_os("KONTRA_AREIA_SCRIPT") else {
            return;
        };
        let Ok(source) = std::fs::read_to_string(path) else {
            return;
        };
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = engine(&store, Vec::new(), &source);
        for key in [48, 60, 72] {
            level(&mut e, &[on(key)]);
            level(&mut e, &[off(key)]);
        }
        let faults = e.script_faults()[0];
        eprintln!("areia: {faults:?}, stats {:?}", e.stats());
        eprintln!("areia unhandled: {:?}", e.unhandled_actions());
        assert_eq!(faults.bad_code, 0);
        assert_eq!(faults.stack_overflow, 0);
    }
    /// Saved control values are restored after init and read back through the control store.
    #[test]
    fn a_script_reads_its_restored_controls() {
        let source = "on init
            declare ui_switch $on
            declare %ids[1]
            %ids[0] := get_ui_id($on)
            make_persistent($on)
        end on
        on note
            message(get_control_par(%ids[0], $CONTROL_PAR_VALUE))
            set_control_par(%ids[0], $CONTROL_PAR_VALUE, 0)
            message(get_control_par(%ids[0], $CONTROL_PAR_VALUE) & \" \" & $on)
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &["$on 1".into()], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "0 0");
        assert_eq!(e.stats().messages, 2);
    }
    /// A menu saves the index of its entry, not its value: Afflatus' wallpaper
    /// menu (entries valued 1..=7) saves 5 for its sixth entry, Hunter.
    #[test]
    fn a_saved_menu_restores_the_entry_at_its_index() {
        let source = "on init
            declare ui_menu $look
            add_menu_item($look, \"Default\", 1)
            add_menu_item($look, \"Hunter\", 6)
            make_persistent($look)
            declare ui_menu $read
            add_menu_item($read, \"Off\", -1)
            add_menu_item($read, \"Group 0\", 0)
            make_persistent($read)
            read_persistent_var($read)
            declare $at_init
            $at_init := $read
        end on
        on note
            message($look & \" \" & $at_init & \" \" & $read)
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        let saved = ["$look 1".into(), "$read 0".into()];
        plan.scripts = vec![kontra_host::script::plan(&script, &saved, &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "6 -1 -1");
    }
    /// `read_persistent_var` reloads a saved text array at once, mid-init
    /// ("instantly reloads", KSP manual: Areia sets its articulation labels
    /// from one); `get_font_id` numbers pictures past the built-in fonts and
    /// `show_library_tab` does nothing.
    #[test]
    fn a_saved_text_array_reads_back_mid_init_and_fonts_get_ids() {
        let source = "on init
            declare !names[2]
            make_persistent(!names)
            read_persistent_var(!names)
            declare @at_init
            @at_init := !names[1]
            declare $f
            declare $g
            declare $h
            declare $n
            $f := get_font_id(\"font_a\")
            $g := get_font_id(\"font_b\")
            $h := get_font_id(\"font_a\")
            $n := get_font_id(\"7\")
            show_library_tab()
        end on
        on note
            message(@at_init & \" \" & $f & \" \" & $g & \" \" & $h & \" \" & $n)
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        let saved = ["!names Spiccato\nSustained".into()];
        plan.scripts = vec![kontra_host::script::plan(&script, &saved, &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "Sustained 6789 6790 6789 7");
        assert_eq!(e.font(0, 6790), Some("font_b"));
    }
    /// `set_control_par_arr` writes a table's step and `get_control_par_arr`
    /// reads it back (Shreddage draws its velocity curve so); a step past the
    /// table writes nothing.
    #[test]
    fn a_script_draws_a_table_step_by_step() {
        let source = "on init
            declare ui_table %t[4] (2, 2, 100)
            set_control_par_arr(get_ui_id(%t), $CONTROL_PAR_VALUE, 42, 2)
            set_control_par_arr(get_ui_id(%t), $CONTROL_PAR_VALUE, 9, 4)
            declare $back
            $back := get_control_par_arr(get_ui_id(%t), $CONTROL_PAR_VALUE, 2)
        end on
        on note
            message(%t[2] & \" \" & $back & \" \" & %t[3])
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "42 42 0");
    }
    /// The reference 8.13 (disp_sweep.py GET/AT, 2026-11-25): a start criterion
    /// reads what the group holds and drops a set; the voice group keeps a set;
    /// `POST_FX_SLOT` reads 0; an index or group the instrument lacks reads 0;
    /// none shows a text.
    #[test]
    fn a_script_reads_a_groups_start_criteria_and_keeps_only_its_voice_group() {
        use kontra_engine::ir::held_key;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].held = vec![
            (0, held_key("$ENGINE_PAR_START_CRITERIA_MODE"), 3),
            (-1, held_key("$ENGINE_PAR_VOICE_GROUP"), 1),
        ];
        let e = ksp_engine_plan(
            &store,
            plan,
            "on init
            set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 1, 0, 0, -1)
            set_engine_par($ENGINE_PAR_VOICE_GROUP, 2, 0, -1, -1)
            message(get_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 0, 0, -1) & \" \" ...
                & get_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 0, -1, -1) & \" \" ...
                & get_engine_par($ENGINE_PAR_VOICE_GROUP, 0, -1, -1) & \" \" ...
                & get_engine_par($ENGINE_PAR_POST_FX_SLOT, 0, -1, -1) & \" \" ...
                & get_engine_par($ENGINE_PAR_VOICE_GROUP, 9, -1, -1) & \"|\" ...
                & get_engine_par_disp($ENGINE_PAR_VOICE_GROUP, 0, -1, -1))
        end on",
        );
        assert_eq!(e.last_message(), "3 0 2 0 0|");
    }
    #[test]
    fn a_script_sends_a_note_its_modulation_value() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.groups[0].mods = vec![ir::Mod {
            name: "From script".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Script(1), ir::ParamAddr::Volume, 1.0)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        }];
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on note
            set_event_par_arr($EVENT_ID, $EVENT_PAR_MOD_VALUE_ID, 250000, 1)
        end on",
        );
        let l = level(&mut e, &[on(60)]);
        assert!((l - 0.5 * 0.25).abs() < 1e-3, "{l}");
    }
    #[test]
    fn a_note_played_in_one_slot_passes_the_slots_after_it() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
        let mut plan = Plan::new(zones, 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        let slot = |source: &str| {
            kontra_host::script::plan(&kontra_ksp::compile(source, &[]).unwrap(), &[], &[])
        };
        plan.scripts = vec![
            slot(
                "on note
                ignore_event($EVENT_ID)
                play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)
            end on",
            ),
            slot(
                "on note
                if (get_event_par($EVENT_ID, $EVENT_PAR_SOURCE) = $CURRENT_SCRIPT_SLOT - 1)
                    disallow_group($ALL_GROUPS)
                    allow_group(1)
                end if
            end on",
            ),
        ];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        // One note sounds, the played one, in the group the second slot chose.
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    }
    #[test]
    fn a_listener_timer_runs_its_callback() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $played
            set_listener($NI_SIGNAL_TIMER_MS, 20000)
        end on
        on listener
            if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TIMER_MS and $played = 0)
                $played := 1
                play_note(60, 127, 0, 0)
            end if
        end on",
        );
        // 4096 frames is 85 ms: the 20 ms timer has fired and its note sounds.
        assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
    }
    #[test]
    fn millisecond_and_beat_timers_run_side_by_side_and_keep_their_signal() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $ms
            declare $beat
            set_listener($NI_SIGNAL_TIMER_MS, 10000)
            set_listener($NI_SIGNAL_TIMER_BEAT, 24)
            { Changed before the first firing: one schedule, not two. }
            change_listener_par($NI_SIGNAL_TIMER_MS, 10000)
        end on
        on listener
            wait(1)
            if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TIMER_MS)
                inc($ms)
            end if
            if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TIMER_BEAT)
                inc($beat)
            end if
            message($ms & \" \" & $beat)
        end on",
        );
        // 4096 frames is 85 ms: 8 millisecond firings and, at 120 bpm (20.8 ms
        // per 24th of a quarter), 4 beat firings, each signal surviving the wait.
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "8 4");
    }
    #[test]
    fn the_transport_starts_the_listener_and_answers_its_queries() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            set_listener($NI_SIGNAL_TRANSP_START, 1)
        end on
        on listener
            if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TRANSP_START)
                message($NI_TRANSPORT_RUNNING & \" \" & $NI_SONG_POSITION & \" \" ...
                    & ms_to_ticks(500000) & \" \" & ticks_to_ms(480) & \" \" ...
                    & $SIGNATURE_NUM & \"/\" & $SIGNATURE_DENOM & \" \" & $DURATION_BAR)
            end if
        end on
        on note
            message($NI_SONG_POSITION)
        end on",
        );
        // 120 bpm: a quarter is 500 ms and 960 ticks; a 3/4 bar is 1.5 s.
        e.set_transport(kontra_engine::Play::Running, 2.0, (3, 4));
        assert_eq!(e.last_message(), "1 1920 960 250000 3/4 1500000");
        // 4096 frames at 120 bpm move the song on 163.84 ticks.
        level(&mut e, &[]);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "2083");
    }
    #[test]
    fn a_pgs_key_carries_a_value_between_slots() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
        let mut plan = Plan::new(zones, 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        let slot = |source: &str| {
            kontra_host::script::plan(&kontra_ksp::compile(source, &[]).unwrap(), &[], &[])
        };
        plan.scripts = vec![
            slot(
                "on init
                pgs_create_key(GROUP, 1)
                pgs_set_key_val(GROUP, 0, 1)
            end on",
            ),
            slot(
                "on init
                declare $group
            end on
            on pgs_changed
                $group := pgs_get_key_val(GROUP, 0)
            end on
            on note
                disallow_group($ALL_GROUPS)
                allow_group($group)
            end on",
            ),
        ];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        // `on pgs_changed` runs a sample after the write.
        level(&mut e, &[]);
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    }
    /// What a script reads back from its menus, texts and keys (probes/menu_readback.lua).
    #[test]
    fn a_script_reads_back_its_menus_texts_and_keys() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let e = engine(
            &store,
            zones,
            "on init
            declare ui_menu $m
            declare ui_label $l(1, 1)
            declare $id
            add_menu_item($m, \"a\", 10)
            add_menu_item($m, \"bb\", 20)
            add_menu_item($m, \"ccc\", 30)
            $id := get_ui_id($m)
            $m := 20
            set_menu_item_visibility($id, 0, 0)
            set_menu_item_str($id, 2, \"z\")
            set_control_par_str(get_ui_id($l), $CONTROL_PAR_TEXT, \"hello\")
            set_key_color(60, $KEY_COLOR_RED)
            set_key_name(60, \"C\")
            message(get_control_par($id, $CONTROL_PAR_NUM_ITEMS) & \" \" ...
                & get_control_par($id, $CONTROL_PAR_SELECTED_ITEM_IDX) & \" \" ...
                & get_menu_item_visibility($id, 0) & \" \" & get_menu_item_value($id, 2) & \" \" ...
                & get_menu_item_str($id, 2) & \" \" ...
                & get_control_par_str(get_ui_id($l), $CONTROL_PAR_TEXT) & \" \" ...
                & get_key_color(60) & \" \" & get_key_name(60) & \" \" & get_key_color(61))
        end on",
        );
        assert_eq!(e.last_message(), "3 1 0 30 z hello 4 C 0");
        assert_eq!(e.keys()[60].color, 4);
    }
    #[test]
    fn an_ignored_release_still_lifts_the_key() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on note
            message(\"down \" & %KEY_DOWN[60])
        end on
        on release
            ignore_event($EVENT_ID)
        end on",
        );
        level(&mut e, &[on(60)]);
        // The voice plays on past its ignored key-up.
        assert!((level(&mut e, &[off(60)]) - 0.5).abs() < 1e-3);
        level(&mut e, &[on(61)]);
        assert_eq!(e.last_message(), "down 0");
    }
    /// A script hears the end of every note it plays, `note_off` included, but
    /// not one it ends from its own `on release`: there only the slots after
    /// it hear it (Kontakt 8.13, probes/release_callbacks.lua; Pacific's layers
    /// play their release once).
    #[test]
    fn a_script_hears_its_notes_end_except_its_note_offs_from_on_release() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $id := 0
            declare $held := 0
            declare $timed := 0
            declare $off := 0
            declare $inner := 0
        end on
        on note
            if ($EVENT_NOTE = 60)
                play_note(61, 100, 0, 1)
                $id := play_note(62, 100, 0, 0)
                note_off($id)
                $held := play_note(63, 100, 0, 0)
            end if
        end on
        on release
            if ($EVENT_NOTE = 60)
                note_off($held)
            end if
            if ($EVENT_NOTE = 61)
                inc($timed)
            end if
            if ($EVENT_NOTE = 62)
                inc($off)
            end if
            if ($EVENT_NOTE = 63)
                inc($inner)
            end if
            message($timed & \" \" & $off & \" \" & $inner)
        end on",
        );
        level(&mut e, &[on(60)]);
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "1 1 0");
        level(&mut e, &[off(60)]);
        level(&mut e, &[]);
        assert_eq!(
            e.last_message(),
            "1 1 0",
            "63, ended from on release, is not heard"
        );
    }
    /// An `on release` that waits before its `note_off` is still a release: the
    /// player does not hear that note end (a resumed callback keeps its type).
    #[test]
    fn a_note_off_after_a_wait_in_on_release_is_not_heard_by_its_player() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $held := 0
            declare $inner := 0
        end on
        on note
            if ($EVENT_NOTE = 60)
                $held := play_note(63, 100, 0, 0)
            end if
        end on
        on release
            if ($EVENT_NOTE = 60)
                wait(1000)
                note_off($held)
            end if
            if ($EVENT_NOTE = 63)
                inc($inner)
            end if
            message($inner)
        end on",
        );
        level(&mut e, &[on(60)]);
        level(&mut e, &[off(60)]);
        level(&mut e, &[]);
        level(&mut e, &[]);
        assert_eq!(
            e.last_message(),
            "0",
            "63, ended after a wait in on release, is not heard"
        );
    }
    /// A timed note an `on release` plays is that release's own sound: the key's
    /// release sounds the release zones once, and the note neither starts them
    /// nor sounds them again when its time ends (Afflatus's release notes;
    /// native Kontakt plays one release sample, at key-up).
    #[test]
    fn a_timed_note_played_on_release_sounds_no_second_release() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut tail = zone(&mut store, 0.25, 1);
        tail.trigger = kontra_engine::Trigger::Release;
        let zones = vec![zone(&mut store, 0.5, 0), tail];
        let mut e = engine(
            &store,
            zones,
            "on release
            disallow_group($ALL_GROUPS)
            allow_group(1)
            play_note(60, 100, 0, 50000)
        end on",
        );
        level(&mut e, &[on(60)]);
        // 100 ms from key-up, past the timed note's 50 ms end: one release
        // sample throughout, once the held zone's short release has passed.
        let mut out = vec![[0.0; 2]; 4800];
        e.process(&mut out, &[off(60)]);
        for (frame, [left, _]) in out.iter().enumerate().skip(128) {
            assert!((left - 0.25).abs() < 1e-3, "{left} at frame {frame}");
        }
    }
    /// With release triggering left to the script, a release zone is an ordinary
    /// zone of the note the script plays into its group: it starts with that
    /// note and ends with it, and no release sounds it again.
    #[test]
    fn a_release_zone_the_script_plays_ends_with_its_note() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut tail = zone(&mut store, 0.25, 1);
        tail.trigger = kontra_engine::Trigger::Release;
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0), tail], 16);
        plan.release_zones = kontra_engine::ReleaseZones::WithNote;
        for g in &mut plan.groups {
            g.mods.clear();
        }
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on init
            declare $played := 0
        end on
        on note
            disallow_group($ALL_GROUPS)
            allow_group(0)
        end on
        on release
            if ($played = 0)
                $played := 1
                disallow_group($ALL_GROUPS)
                allow_group(1)
                play_note(60, 100, 0, 50000)
            end if
        end on",
        );
        assert!(
            (level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3,
            "only the held zone"
        );
        let mut out = vec![[0.0; 2]; 4800];
        e.process(&mut out, &[off(60)]);
        // The held zone's short release, then the release zone alone until the
        // played note's 50 ms (2400 frames) end and its own short release.
        for (frame, [left, _]) in out.iter().enumerate().take(2400).skip(128) {
            assert!((left - 0.25).abs() < 1e-3, "{left} at frame {frame}");
        }
        assert_eq!(out[4799][0], 0.0, "it ends with its note");
    }
    #[test]
    fn a_release_the_script_plays_reads_how_long_the_key_was_held() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut tail = zone(&mut store, 0.25, 1);
        tail.trigger = kontra_engine::Trigger::Release;
        // The script plays the release itself, as a note of its own.
        let script = kontra_ksp::compile(
            "on note
            disallow_group($ALL_GROUPS)
            allow_group(0)
        end on
        on release
            disallow_group($ALL_GROUPS)
            allow_group(1)
            play_note($EVENT_NOTE, 100, 0, 50000)
        end on",
            &[],
        )
        .unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0), tail], 16);
        plan.release_zones = kontra_engine::ReleaseZones::WithNote;
        for g in &mut plan.groups {
            g.mods.clear();
        }
        // The release group's level falls with the time the key was held: half
        // after 0.5 s of a 1 s span.
        plan.groups[1].mods = vec![ir::Mod {
            name: "held".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(
                ir::Source::HeldTime { span_ms: 1000 },
                ir::ParamAddr::Volume,
                1.0,
            )
            .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        }];
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut held = vec![[0.0; 2]; 24_000];
        e.process(&mut held, &[on(60)]);
        let mut out = vec![[0.0; 2]; 2000];
        e.process(&mut out, &[off(60)]);
        let release = out[1999][0];
        assert!((release - 0.125).abs() < 0.01, "{release}");
    }
    /// Kontakt's MIDI automation (Dolce Legato ties CC 1 to its second slider,
    /// `pts_script_slider_2_40` style): the controller moves the control as an
    /// edit would, over the assignment's range, and its callback runs.
    #[test]
    fn a_controller_tied_to_a_slider_moves_it_and_runs_its_callback() {
        use kontra_engine::ir::{CcLink, Linked};
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = "on init
            declare ui_slider $a (0, 10)
            declare ui_knob $k (0, 5, 1)
            declare ui_slider $dynamics (0, 1000)
        end on
        on ui_control ($dynamics)
            message($dynamics)
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let mut planned = kontra_host::script::plan(&script, &[], &[]);
        let link = CcLink {
            cc: 1,
            control: Linked::Slider(1),
            from: 0.0,
            to: 0.5,
        };
        planned.links = kontra_host::script::links(&script, &[link]);
        plan.scripts = vec![planned];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let cc = |v| Timed {
            at: SampleTime(0),
            body: Event::midi1(0xB0, 1, v),
        };
        level(&mut e, &[cc(127)]);
        assert_eq!(e.last_message(), "500");
        level(&mut e, &[cc(0)]);
        assert_eq!(e.last_message(), "0");
    }
    /// Conflux picks its sample layer by sending CC 122 from its own script;
    /// its MIDI automation ties that controller to the performance view's
    /// first switch, `$Purge`, whose callback unpurges the layer.
    #[test]
    fn a_scripts_own_controller_moves_a_view_switch_linked_to_it() {
        use kontra_engine::ir::{CcLink, Linked};
        use kontra_ksp::ControlKind;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = "on init
            load_performance_view(\"v\")
        end on
        on note
            set_controller(122, 100)
        end on
        on ui_control ($Purge)
            message(\"purge \" & $Purge)
        end on";
        let view: &[(&str, ControlKind, &[i32])] = &[
            ("$Knob", ControlKind::Knob, &[]),
            ("$Purge", ControlKind::Switch, &[]),
        ];
        let script = kontra_ksp::compile_with_view(source, &[], view).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let mut planned = kontra_host::script::plan(&script, &[], &[]);
        let link = CcLink {
            cc: 122,
            control: Linked::Switch(0),
            from: 0.0,
            to: 1.0,
        };
        planned.links = kontra_host::script::links(&script, &[link]);
        plan.scripts = vec![planned];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "purge 1");
    }
    #[test]
    fn moving_a_control_runs_ui_controls_then_its_ui_control() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare ui_knob $k (0, 100, 1)
            declare ui_switch $s
            declare @log
            message(get_ui_id($k) & \" \" & get_ui_id($s))
        end on
        on ui_controls
            @log := @log & \"all \" & $NI_UI_ID & \" \"
            message(@log & $s)
        end on
        on ui_control ($k)
            @log := @log & \"k \" & $k & \" \" & $NI_CALLBACK_TYPE
            message(@log)
        end on",
        );
        let ids = e.last_message();
        let (id, s) = ids.split_once(' ').unwrap();
        let (id, s): (i32, i32) = (id.parse().unwrap(), s.parse().unwrap());
        e.set_control(0, id, 42);
        assert_eq!(e.last_message(), format!("all {id} k 42 6"));
        // Not a control of this script: nothing runs.
        e.set_control(0, id + 100, 1);
        assert_eq!(e.last_message(), format!("all {id} k 42 6"));
        // Without its own callback the switch still stores, and `on ui_controls`
        // runs (KSP manual: on any widget).
        e.set_control(0, s, 1);
        assert_eq!(e.last_message(), format!("all {id} k 42 6all {s} 1"));
    }
    /// KSP manual (`on ui_update`): runs with every GUI change, after the
    /// control's own callbacks.
    #[test]
    fn a_control_change_runs_ui_update_last() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare ui_knob $k (0, 100, 1)
            declare @log
            message(get_ui_id($k))
        end on
        on ui_control ($k)
            @log := @log & \"k \"
        end on
        on ui_update
            @log := @log & \"update \" & $k
            message(@log)
        end on",
        );
        let id: i32 = e.last_message().parse().unwrap();
        e.set_control(0, id, 7);
        assert_eq!(e.last_message(), "k update 7");
    }
    /// Kontakt 8.13 (tools/kontakt-oracle/probes/rpn_audio.py): on rpn / on nrpn
    /// run as the data entry LSB (CC 38) arrives, before its on controller, with
    /// the 14-bit address of the last RPN or NRPN pair and the data entry; a data
    /// entry MSB alone or an increment runs only on controller.
    #[test]
    fn rpn_and_nrpn_run_on_the_data_entry_lsb() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
        &store,
        zones,
        "on init
            declare @log
        end on
        on rpn
            @log := @log & \"rpn \" & $RPN_ADDRESS & \" \" & $RPN_VALUE & \" \" & $NI_CALLBACK_TYPE & \"|\"
        end on
        on nrpn
            @log := @log & \"nrpn \" & $RPN_ADDRESS & \" \" & $RPN_VALUE & \" \" & $NI_CALLBACK_TYPE & \"|\"
        end on
        on controller
            @log := @log & $CC_NUM & \"|\"
            message(@log)
        end on",
    );
        let steps = [
            (101, 0),
            (100, 1),
            (6, 64),
            (38, 10),
            (99, 1),
            (98, 5),
            (6, 3),
            (38, 7),
            (6, 9),
            (96, 0),
        ];
        level(&mut e, &steps.map(|(c, v)| cc(c, v)));
        assert_eq!(
            e.last_message(),
            "101|100|6|rpn 1 8202 10|38|99|98|6|nrpn 133 391 11|38|6|96|"
        );
    }
    /// KSP manual: `group_name` returns a group's name (zero-based index, empty
    /// past the last group); `get_sel_zones_idx` ends its list with -1, and with
    /// no Mapping Editor nothing is selected; `%EVENT_PAR[$EVENT_PAR_n]` reads
    /// `$EVENT_PAR_0..3` and then the custom parameters 4..15.
    #[test]
    fn group_names_selected_zones_and_the_event_par_array() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0), zone(&mut store, 0.5, 1)];
        let script = kontra_ksp::compile(
        "on init
            declare %sel[4] := (5, 5, 5, 5)
            get_sel_zones_idx(%sel)
            message(group_name(0) & \"|\" & group_name(1) & \"|\" & group_name(99) & \"|\" & %sel[0] & \" \" & %sel[1])
        end on
        on note
            set_event_par($EVENT_ID, $EVENT_PAR_2, 42)
            set_event_par_arr($EVENT_ID, $EVENT_PAR_CUSTOM, 7, 9)
            message(%EVENT_PAR[$EVENT_PAR_2] & \" \" & %EVENT_PAR[9] & \" \" & %EVENT_PAR[15])
        end on",
        &[],
    )
    .unwrap();
        let mut plan = Plan::new(zones, 16);
        plan.groups[0].name = "Sustain".into();
        plan.groups[1].name = "Release".into();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "Sustain|Release||-1 5");
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "42 7 0");
    }
    /// KSP manual (`load_array_str`): in `on init` a file named by path loads
    /// at once; `on async_complete` reports 1, or 0 for a file that is missing.
    #[test]
    fn an_array_file_named_by_path_loads_in_init() {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
        std::fs::write(dir.join("names.nka"), "!names\nfirst\nsecond\n").unwrap();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = format!(
            "on init
            declare !names[2]
            declare %ok[2]
            declare $n
            $n := load_array_str(!names, \"{0}/names.nka\")
            $n := load_array_str(%ok, \"{0}/missing.nka\")
        end on
        on async_complete
            %ok[$NI_ASYNC_ID - 1] := $NI_ASYNC_EXIT_STATUS
            message(!names[0] & \" \" & !names[1] & \" \" & %ok[0] & %ok[1])
        end on",
            dir.display()
        );
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine_with_files(&store, zones, &source);
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "first second 10");
    }
    /// KSP manual (`load_array`, `on async_complete`): a mode-1 load from the
    /// user's Data folder that finds no file leaves the array as it was,
    /// answers an async id, and `on async_complete` reports exit status 0.
    #[test]
    fn a_missing_data_folder_array_leaves_it_and_completes_with_failure() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
        &store,
        zones,
        "on init
            declare $id
            declare %preset[2] := (7, 8)
            $id := load_array(%preset, 1)
        end on
        on async_complete
            message($NI_ASYNC_ID & \" \" & $id & \" \" & $NI_ASYNC_EXIT_STATUS & \" \" & %preset[0] & %preset[1])
        end on",
    );
        level(&mut e, &[]);
        assert_eq!(e.last_message(), "1 1 0 78");
        assert!(
            e.unhandled_actions().is_empty(),
            "{:?}",
            e.unhandled_actions()
        );
    }
    /// `stop_wait` as measured in Kontakt (ANALOG, two `wait(10 s)` then
    /// `play_note`, stopped from `on release`): 0 ends only the current wait,
    /// 1 also lets every later wait pass. The first wait's own resume, still
    /// queued, must not end the second wait early.
    #[test]
    fn stop_wait_ends_the_current_wait_or_every_wait() {
        for (rest, sounds_at_release) in [(0, false), (1, true)] {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let z = zone(&mut store, 0.5, 0);
            let source = format!(
                "on init
                declare $waiting
            end on
            on note
                ignore_event($EVENT_ID)
                $waiting := $NI_CALLBACK_ID
                wait(100000)
                wait(100000)
                play_note(60, 127, 0, 0)
            end on
            on release
                stop_wait($waiting, {rest})
            end on"
            );
            let mut e = engine(&store, vec![z], &source);
            assert_eq!(level(&mut e, &[on(60)]), 0.0);
            // Key up at 4096; the second wait (4800 frames) runs to 8896.
            let at_release = level(&mut e, &[off(60)]);
            assert_eq!(at_release != 0.0, sounds_at_release, "rest {rest}");
            assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3, "rest {rest}");
        }
    }
    /// A wait keeps its wake time to the microsecond: one shorter than a frame
    /// goes on in the same frame, so 10000 × `wait(1)` take 10 ms, not 10000
    /// frames (oracle, Kontakt 8.13.1: 10 / 100 / 200 / 210 ms for 10000 ×
    /// `wait(1 | 10 | 20 | 21)`, `$ENGINE_UPTIME`).
    #[test]
    fn a_wait_shorter_than_a_frame_goes_on_in_the_same_frame() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = zone(&mut store, 0.5, 0);
        let source = "on init
            declare $i
        end on
        on note
            ignore_event($EVENT_ID)
            while ($i < 10000)
                wait(1)
                inc($i)
            end while
            play_note(60, 127, 0, 0)
        end on";
        let mut e = engine(&store, vec![z], source);
        // 10 ms = 480 frames: inside the first 4096-frame block.
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    }
    /// Kontakt keeps one release-trigger counter per key; its system script
    /// restarts it on every attack, and a script that ignores the attack
    /// restarts it with `reset_rls_trig_counter` (string and system script in
    /// Kontakt8.exe at [ref]). A release trigger decays by
    /// the time since that restart, not since the key went down.
    #[test]
    fn reset_rls_trig_counter_restarts_the_release_triggers_decay() {
        for (reset, expected) in [(false, 0.2), (true, 0.4)] {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let attack = zone(&mut store, 0.5, 0);
            let mut tail = zone(&mut store, 0.4, 1);
            tail.trigger = kontra_engine::Trigger::Release;
            tail.release_decay_db = 6.0; // per second held
            let script = kontra_ksp::compile(
                "on controller
                reset_rls_trig_counter(60)
                reset_rls_trig_counter(128)
            end on",
                &[],
            )
            .unwrap();
            let mut plan = Plan::new(vec![attack, tail], 16);
            for g in &mut plan.groups {
                g.mods.clear();
                g.envelope.release = 16;
            }
            plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
            let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
            level(&mut e, &[on(60)]);
            for _ in 0..(RATE as usize / 4096) {
                level(&mut e, &[]);
            }
            let mut up = vec![off(60)];
            if reset {
                up.insert(
                    0,
                    Timed {
                        at: SampleTime(0),
                        body: Event::midi1(0xB0, 1, 1),
                    },
                );
            }
            // ~1 s held: 0.4 at −6 dB ≈ 0.2, unless the counter restarted at key-up.
            let got = level(&mut e, &up);
            assert!((got - expected).abs() < 0.02, "reset {reset}: {got}");
        }
    }
    /// A polyphonic variable keeps its note's value in that note's release
    /// callback, whatever other notes did meanwhile (KSP manual), as CHORUS
    /// keeps the articulation and the id of the note it plays.
    #[test]
    fn a_release_callback_reads_its_notes_polyphonic_variables() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut a = zone(&mut store, 0.5, 0);
        a.keys = 72..=72;
        let mut b = zone(&mut store, 0.25, 0);
        b.keys = 74..=74;
        let mut e = engine(
            &store,
            vec![a, b],
            "on init
            declare polyphonic $id
        end on
        on note
            ignore_event($EVENT_ID)
            $id := play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, 0)
        end on
        on release
            note_off($id)
        end on",
        );
        assert!((level(&mut e, &[on(60), on(62)]) - 0.75).abs() < 1e-3);
        let after = level(&mut e, &[off(60)]);
        assert!(
            (after - 0.25).abs() < 1e-3,
            "the first note's child still plays: {after}"
        );
        assert_eq!(level(&mut e, &[off(62)]), 0.0);
    }
    /// Text typed into a text edit lands in its variable before its callback
    /// runs, as `Rack::control_text` sends it.
    #[test]
    fn a_text_edit_callback_reads_the_typed_text() {
        let source = "on init
            declare ui_text_edit @name
            message(get_ui_id(@name))
        end on
        on ui_control(@name)
            message(@name)
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let cell = kontra_host::ui::Face::of(&script, &[])
            .text_cell("@name")
            .unwrap();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[]);
        let id: i32 = e.last_message().parse().unwrap();
        let typed = kontra_engine::Text::from_str_cut("Hi").0;
        e.vm_mut(0).unwrap().set_text(cell as usize, typed);
        e.set_control(0, id, 0);
        assert_eq!(e.last_message(), "Hi");
    }
    /// A click on a table's cell writes that cell, and its callback reads which
    /// one as `$NI_CONTROL_PAR_IDX` (KSP manual, ui_table).
    #[test]
    fn a_table_click_sets_its_cell_and_names_it() {
        let source = "on init
            declare ui_table %t[4](2, 2, 100)
            message(get_ui_id(%t))
        end on
        on ui_control(%t)
            message($NI_CONTROL_PAR_IDX & \",\" & %t[2] & %t[0])
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[]);
        let id: i32 = e.last_message().parse().unwrap();
        e.set_click(0, id, [false; 3], 2);
        e.set_control(0, id, 70);
        assert_eq!(e.last_message(), "2,700");
        // A write with no click of its own (MIDI learn) sets the first cell.
        e.set_control(0, id, 30);
        assert_eq!(e.last_message(), "2,7030");
    }
    /// A click's modifier keys read back as `$CONTROL_PAR_KEY_SHIFT/ALT/CONTROL`
    /// in the control's callback, and a plain click clears them (KSP manual).
    #[test]
    fn a_switch_callback_reads_the_keys_held_at_the_click() {
        let source = "on init
            declare ui_switch $s
            message(get_ui_id($s))
        end on
        on ui_control($s)
            declare $id
            $id := get_ui_id($s)
            message(get_control_par($id, $CONTROL_PAR_KEY_SHIFT) & get_control_par($id, $CONTROL_PAR_KEY_ALT) & get_control_par($id, $CONTROL_PAR_KEY_CONTROL))
        end on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[]);
        let id: i32 = e.last_message().parse().unwrap();
        e.set_click(0, id, [false, false, true], 0);
        e.set_control(0, id, 1);
        assert_eq!(e.last_message(), "001");
        e.set_click(0, id, [true, true, false], 0);
        e.set_control(0, id, 0);
        assert_eq!(e.last_message(), "110");
        e.set_click(0, id, [false; 3], 0);
        e.set_control(0, id, 1);
        assert_eq!(e.last_message(), "000");
    }
    #[test]
    fn load_array_mode_two_restores_text_from_library_data() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = "on init\n declare !names[3]\n load_array(!names, 2)\n message(!names[0] & \":\" & !names[1])\nend on";
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let data = vec![("names".into(), b"!names\nfirst\nsecond\n".to_vec())];
        let mut plan = Plan::new(vec![], 4);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &data)];
        let e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(e.last_message(), "first:second");
        assert_eq!(e.stats().actions_unhandled, 0);

        let wrong_name = vec![("names".into(), b"!other\nfirst\n".to_vec())];
        let mut plan = Plan::new(vec![], 4);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &wrong_name)];
        let e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(e.stats().actions_unhandled, 1);
    }
    /// A script's shorter `fade_out` on a voice already fading from a steal ends
    /// it sooner, and the steal still counts once.
    #[test]
    fn a_shorter_fade_out_ends_a_stolen_voice_sooner() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let script = kontra_ksp::compile(
            "on init
            declare $first := 0
        end on
        on note
            if ($EVENT_NOTE = 60)
                $first := $EVENT_ID
            else
                wait(100)
                fade_out($first, 100, 1)
            end if
        end on",
            &[],
        )
        .unwrap();
        let mut plan = Plan::new(zones, 1);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60)]);
        // The steal alone fades over 10 ms (480 frames); the 100 µs fade ends it
        // within the first 64 frames, leaving the new note's 0.5.
        let mut out = vec![[0.0; 2]; 64];
        e.process(&mut out, &[on(61)]);
        assert!((out[63][0] - 0.5).abs() < 1e-3, "{}", out[63][0]);
        assert_eq!(e.stats().voices_stolen, 1);
    }
    /// `fade_out` without stopping leaves the voice playing silent until
    /// `fade_in` brings it back (the manual's stutter), and `fade_in` on a new
    /// note starts its voices from silence.
    #[test]
    fn a_fade_out_without_stop_comes_back_with_a_fade_in() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $id := 0
        end on
        on note
            select ($EVENT_NOTE)
                case 60
                    $id := $EVENT_ID
                case 61
                    ignore_event($EVENT_ID)
                    fade_out($id, 1000, 0)
                case 62
                    ignore_event($EVENT_ID)
                    fade_in($id, 1000)
            end select
        end on",
        );
        let full = level(&mut e, &[on(60)]);
        assert!(full > 0.1, "{full}");
        assert_eq!(level(&mut e, &[on(61)]), 0.0);
        assert!((level(&mut e, &[on(62)]) - full).abs() < 1e-4);
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on note\n fade_in($EVENT_ID, 1000000)\nend on",
        );
        let rising = level(&mut e, &[on(63)]);
        assert!(rising > 0.0 && rising < full / 4.0, "{rising} of {full}");
        // A fade out asked before the note's voices start still happens, holding
        // or stopping.
        for stop in [0, 1] {
            let zones = vec![zone(&mut store, 0.5, 0)];
            let script = format!("on note\n fade_out($EVENT_ID, 1000, {stop})\nend on");
            let mut e = engine(&store, zones, &script);
            let mut out = vec![[0.0; 2]; 48];
            e.process(&mut out, &[on(64)]);
            assert!(out[0][0] > 0.0, "the attack sounds, then fades ({stop})");
            assert_eq!(out[47][0], 0.0, "silent at the fade's end ({stop})");
        }
        // A pending stopping fade stays: a later fade in does not bring it back.
        let zones = vec![zone(&mut store, 0.5, 0)];
        let script = "on note\n fade_out($EVENT_ID, 1000, 1)\n fade_in($EVENT_ID, 1000)\nend on";
        let mut e = engine(&store, zones, script);
        assert_eq!(level(&mut e, &[on(64)]), 0.0);
    }
    /// A stopping fade (`fade_out(..., 1)`) silences the target note's voices
    /// without releasing its physical key state, ending `-1` child notes, or
    /// cancelling the child's `on release` callback when the key goes up (#1646).
    #[test]
    fn a_stopping_fade_preserves_physical_key_state_and_child_lifecycle() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        // 1. `%KEY_DOWN` and `$NOTE_HELD` stay 1 after `fade_out($EVENT_ID, 1000, 1)`
        //    while the key is held, even after the 1 ms fade has silenced the voice.
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
                declare %r[2]
            end on
            on note
                fade_out($EVENT_ID, 1000, 1)
                wait(100000)
                %r[0] := %KEY_DOWN[$EVENT_NOTE]
                %r[1] := $NOTE_HELD
                message(%r[0] & \" \" & %r[1])
            end on",
        );
        let mut out = [[0.0f32; 2]; 512];
        e.process(&mut out, &[on(60)]);
        for _ in 0..15 {
            e.process(&mut out, &[]);
        }
        assert_eq!(
            e.last_message(),
            "1 1",
            "held key must stay down after fade_out"
        );
        let tail_peak = out.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
        assert!(
            tail_peak < 1e-6,
            "voice itself must be silenced: {tail_peak}"
        );

        // 2. A `-1` child note faded with `fade_out($id, 1000, 1)` keeps
        //    `event_status($id) = 1` while the parent key is held and runs its
        //    `on release` callback when the parent key is released.
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
                declare $id
                declare %r[2]
            end on
            on note
                if ($EVENT_NOTE = 60)
                    $id := play_note(72, 100, 0, -1)
                    fade_out($id, 1000, 1)
                    wait(100000)
                    %r[0] := event_status($id)
                end if
            end on
            on release
                if ($EVENT_NOTE = 72)
                    %r[1] := 1
                    message(%r[0] & \" \" & %r[1])
                end if
            end on",
        );
        e.process(&mut out, &[on(60)]);
        for _ in 0..15 {
            e.process(&mut out, &[]);
        }
        e.process(&mut out, &[off(60)]);
        e.process(&mut out, &[]);
        assert_eq!(
            e.last_message(),
            "1 1",
            "faded -1 child must stay active until parent release and fire on release"
        );

        // 3. Fading the parent with `fade_out($EVENT_ID, 1000, 1)` does not kill
        //    a `-1` child note while the parent key stays held; releasing the key stops it.
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on note
                if ($EVENT_NOTE = 60)
                    play_note(72, 100, 0, -1)
                    fade_out($EVENT_ID, 1000, 1)
                end if
            end on",
        );
        assert!(
            level(&mut e, &[on(60)]) > 0.1,
            "child note played for key length must keep sounding while key is held"
        );
        assert_eq!(
            level(&mut e, &[off(60)]),
            0.0,
            "releasing the parent key must stop the child note"
        );
    }

    /// `play_note(..., -1)` called from `on note` after a `wait(...)` when the
    /// triggering key is already up must return 0 and spawn no stuck note (#1648),
    /// whereas `play_note(..., -1)` from `on release` still sounds.
    #[test]
    fn delayed_minus_one_play_note_after_key_release_does_not_stick() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
                declare $id := 999
            end on
            on note
                if ($EVENT_NOTE = 60)
                    ignore_event($EVENT_ID)
                    wait(200000)
                    $id := play_note(72, 100, 0, -1)
                    message($id)
                end if
            end on",
        );
        let mut out = [[0.0f32; 2]; 512];
        // Tap key 60 and release it after ~50 ms (well before the 200 ms wait).
        e.process(&mut out, &[on(60)]);
        for _ in 0..5 {
            e.process(&mut out, &[]);
        }
        e.process(&mut out, &[off(60)]);
        // Advance past the 200 ms wait (~25 blocks of 512 @ 48 kHz ≈ 266 ms).
        let mut peak = 0.0f32;
        for _ in 0..30 {
            e.process(&mut out, &[]);
            for f in &out {
                peak = peak.max(f[0].abs()).max(f[1].abs());
            }
        }
        assert_eq!(
            e.last_message(),
            "0",
            "play_note(-1) after key-up must return 0"
        );
        assert!(
            peak < 1e-6,
            "no stuck note may sound after key-up: peak={peak}"
        );
        assert_eq!(e.active_voices(), 0, "zero voices must remain active");

        // Starting a `-1` note from `on release` still plays as expected.
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e_rel = engine(
            &store,
            zones,
            "on note
                if ($EVENT_NOTE = 60)
                    ignore_event($EVENT_ID)
                end if
            end on
            on release
                if ($EVENT_NOTE = 60)
                    play_note(72, 100, 0, -1)
                end if
            end on",
        );
        e_rel.process(&mut out, &[on(60)]);
        e_rel.process(&mut out, &[off(60)]);
        let rel_peak = out.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
        assert!(
            rel_peak > 0.1,
            "play_note(-1) from on release must still sound: rel_peak={rel_peak}"
        );
    }

    /// `exit` inside a KSP `function` returns only from that function so the
    /// caller continues; `exit` at top level of a callback ends the callback (#1652).
    #[test]
    fn exit_inside_function_returns_to_caller_not_whole_callback() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
                declare %r[3]
            end on
            function leave_early
                if (1 = 1)
                    exit
                end if
                %r[0] := 1
            end function
            on note
                if ($EVENT_NOTE = 60)
                    call leave_early
                    %r[1] := 1
                    message(%r[0] & \" \" & %r[1])
                else
                    exit
                    %r[2] := 1
                    message(\"unreachable\")
                end if
            end on",
        );
        level(&mut e, &[on(60)]);
        assert_eq!(
            e.last_message(),
            "0 1",
            "exit in function must return to caller and execute code after call"
        );
        level(&mut e, &[on(62)]);
        assert_eq!(
            e.last_message(),
            "0 1",
            "top-level exit in callback must still abort the callback"
        );
    }
    /// KSP manual (`set_snapshot_type`): "Loading a snapshot always resets
    /// Kontakt's audio engine". A reset fades every voice and ends every
    /// callback waiting to go on, so nothing of the old preset plays on.
    #[test]
    fn a_reset_ends_the_callbacks_waiting_to_go_on() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $n
        end on
        on note
            while (1 = 1)
                wait(10000)
                inc($n)
                message($n)
            end while
        end on",
        );
        level(&mut e, &[on(60)]);
        let before = e.last_message().to_owned();
        assert_ne!(before, "", "the callback waits and goes on");
        e.reset();
        assert_eq!(level(&mut e, &[]), 0.0, "its voice faded out");
        level(&mut e, &[]);
        assert_eq!(e.last_message(), before, "the loop went on after the reset");
    }

    /// A chord held in Poly, then a script switches the layer to mono: the next
    /// note leaves only itself sounding, not one of the chord's notes besides.
    #[test]
    fn a_switch_to_mono_under_a_held_chord_keeps_only_the_new_note() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.25, 0);
        z.keys = 0..=127;
        z.voice_group = Some(0);
        let mut plan = Plan::new(vec![z], 16);
        plan.voice_groups = vec![ir::VoiceGroup {
            voices: 0,
            steal: ir::Steal::Oldest,
            prefer_released: false,
            fade_ms: 1.0,
            exclusive: None,
            per_note: true,
            legato: false,
            returns: false,
            ..ir::VoiceGroup::DEFAULT
        }];
        let tree = "return {params={},db=0,pan=0,auxs={},
        layers={{params={PlayMode='0'},line={0,0,0}}}}";
        let source = "function onNote(e)
            if e.note == 67 then Program.layers[1]:setParameter('PlayMode', 2) end
            postEvent(e)
        end";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let compiled = kontra_lua::compile(source, &modules, &[]).unwrap();
        plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let chord = level(&mut e, &[on(60), on(64), on(65)]);
        assert!((chord - 0.75).abs() < 1e-3, "chord at {chord}");
        level(&mut e, &[on(67)]);
        let mono = level(&mut e, &[]);
        assert!((mono - 0.25).abs() < 1e-3, "after the switch {mono}");
    }
    /// Notes a script plays are glide predecessors (Kontakt: the previous note
    /// is the last to arrive, played or scripted): a `play_note` phrase glides
    /// note to note, 60 then 64, not each note from the ignored trigger key.
    #[test]
    fn a_play_note_phrase_glides_note_to_note() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = "on init
            declare $id
        end on
        on note
            if ($EVENT_NOTE = 36)
                ignore_event($EVENT_ID)
                $id := play_note(60, 100, 0, 0)
                wait(100000)
                $id := play_note(64, 100, 0, 0)
            end if
        end on";
        let mut e = play_note_glide_engine(&mut store, source);
        level(&mut e, &[on(36)]);
        level(&mut e, &[]); // 64 starts at 100 ms, gliding up from where it starts
        let newest = |e: &Engine| e.voices().map(|(_, p, _)| p).fold(f64::MAX, f64::min);
        let from = newest(&e);
        let mut out = vec![[0.0; 2]; 256];
        e.process(&mut out, &[]);
        // Root 60: from 60 the step is about 1 (0.8 s still to go); from the
        // trigger's 36, capped at 12 st, it would be about 2^(-8/12) = 0.63.
        let step = (newest(&e) - from) / 256.0;
        assert!((0.9..1.1).contains(&step), "{step}");
    }
    #[test]
    fn notes_played_in_one_callback_keep_their_own_glide_predecessors() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = "on init
            declare $id
        end on
        on note
            ignore_event($EVENT_ID)
            $id := play_note(60, 100, 0, 0)
            $id := play_note(64, 100, 0, 0)
        end on";
        let mut e = play_note_glide_engine(&mut store, source);
        let mut out = [[0.0; 2]; 256];
        e.process(&mut out, &[on(56)]);
        let positions: Vec<_> = e.voices().map(|(_, position, _)| position).collect();
        assert_eq!(positions.len(), 2);
        // At onset, note 60 reads at key 56 and note 64 reads at key 60.
        let first_step = positions[0] / 256.0;
        let second_step = positions[1] / 256.0;
        assert!(
            (0.78..0.81).contains(&first_step),
            "first note: {first_step}"
        );
        assert!(
            (0.99..1.02).contains(&second_step),
            "second note: {second_step}"
        );
    }
    fn play_note_glide_engine(store: &mut Store, source: &str) -> Engine {
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let mut plan = Plan::new(vec![zone(store, 0.25, 0)], 16);
        for g in &mut plan.groups {
            g.mods.clear();
            g.glide = Some(kontra_engine::ir::Glide {
                scope: 0,
                depth: 1.0,
                range: 12.0,
                from_heard: true,
                seconds: 1.0,
                per_semitone: false,
                legato: false,
                resume: false,
                curve: 0.0,
            });
        }
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        Engine::new(Arc::new(plan), store.client(), RATE)
    }
    #[test]
    fn ksp_fade_in_on_sounding_note_restarts_from_zero() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $id
        end on
        on note
            $id := $EVENT_ID
        end on
        on controller
            if ($CC_NUM = 1)
                fade_in($id, 50000)
            end if
        end on",
        );
        let initial = level(&mut e, &[on(60)]);
        assert!((initial - 0.5).abs() < 1e-3, "{initial}");
        // Trigger 50 ms fade_in (2400 frames): first frame after CC must drop near 0
        // and ramp back up to 0.5 by the end of a 4096-frame block.
        let mut out = vec![[0.0; 2]; 4096];
        let now = e.now();
        e.process(
            &mut out,
            &[Timed {
                at: now,
                body: Event::midi1(0xB0, 1, 127),
            }],
        );
        assert!(
            out[0][0] < 0.01,
            "fade_in on active voice should restart near 0: {}",
            out[0][0]
        );
        assert!(
            (out[1200][0] - 0.25).abs() < 0.05,
            "midpoint of fade_in: {}",
            out[1200][0]
        );
        assert!(
            (out[4095][0] - 0.5).abs() < 1e-3,
            "finished fade_in: {}",
            out[4095][0]
        );
    }
    #[test]
    fn ksp_note_off_on_held_host_note_runs_on_release_once() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare $id
            declare $releases := 0
        end on
        on note
            $id := $EVENT_ID
        end on
        on controller
            if ($CC_NUM = 1)
                note_off($id)
            end if
        end on
        on release
            $releases := $releases + 1
            message($releases)
        end on",
        );
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "");
        // Script calls note_off on the held host note -> runs `on release` once.
        level(&mut e, &[cc(1, 127)]);
        assert_eq!(e.last_message(), "1");
        // Later host key-up must not double-fire `on release`.
        level(&mut e, &[off(60)]);
        assert_eq!(e.last_message(), "1");
    }
    #[test]
    fn play_note_offset_clamps_to_start_mod_only_when_offset_limited() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let frames = 4096u64;
        let bytes = (0..frames)
            .flat_map(|i| (i as f32 / 4096.0).to_le_bytes())
            .collect();
        let key = BlobKey {
            file: "ramp-offset-limited".into(),
            offset: frames,
            fmt: FMT,
        };
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(FMT, bytes)),
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .unwrap();
        let run = |offset_limited: bool| {
            let mut z = Zone::new(
                Region {
                    mix: None,
                    table: None,
                    sample: sample.clone(),
                    start: 0,
                    end: frames,
                    loops: Default::default(),
                    reverse: false,
                },
                60,
                RATE,
            );
            z.start_mod = 500;
            z.offset_limited = offset_limited;
            let script = kontra_ksp::compile(
                "on note
                ignore_event($EVENT_ID)
                play_note(60, 127, 25000, 0)
            end on",
                &[],
            )
            .unwrap();
            let mut plan = Plan::new(vec![z], 8);
            plan.groups[0].mods.clear();
            plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
            let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
            let mut out = vec![[0.0; 2]; 16];
            e.process(&mut out, &[on(60)]);
            out[0][0] * 4096.0
        };
        // 25_000 us at 48 kHz = 1200 frames (> start_mod = 500):
        // DFD (offset_limited=true) resets to 0; Sampler (offset_limited=false) plays from 1200.
        assert!(run(true) < 1.0, "DFD offset > start_mod resets to 0");
        assert!(
            (run(false) - 1200.0).abs() < 1.0,
            "Sampler allows offset past start_mod up to region span"
        );
    }
    /// KSP manual, `set_event_par_arr()` examples: `$EVENT_PAR_ALLOW_GROUP` is
    /// the event's allow state per group (1 allowed, 0 not), `$EVENT_PAR_CUSTOM`
    /// sixteen more parameters (index 0 … 15) read back on release, and the
    /// "from script" modulation values: `$EVENT_PAR_MOD_VALUE_ID` "clamped
    /// internally between -1000000 and 1000000", `$EVENT_PAR_MOD_VALUE_EX_ID`
    /// "unbounded".
    #[test]
    fn event_parameter_arrays_hold_group_custom_and_modulation_values() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
        let mut e = engine(
        &store,
        zones,
        "on init
            declare const $CUSTOM_EVENT_PAR_4 := 4
            declare $before
        end on
        on note
            disallow_group($ALL_GROUPS)
            $before := get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 0)
            if (get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 0) = 0)
                set_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 1, 0)
            end if
            set_event_par_arr($EVENT_ID, $EVENT_PAR_CUSTOM, 4321, $CUSTOM_EVENT_PAR_4)
            set_event_par_arr($EVENT_ID, $EVENT_PAR_MOD_VALUE_EX_ID, 2500000, 1)
        end on
        on release
            message($before & \",\" & get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 0) & \",\" & get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 1) & \",\" & get_event_par_arr($EVENT_ID, $EVENT_PAR_CUSTOM, $CUSTOM_EVENT_PAR_4) & \",\" & get_event_par_arr($EVENT_ID, $EVENT_PAR_MOD_VALUE_EX_ID, 1))
        end on",
    );
        // Only group 0 (level 0.25) plays: the script allowed it back.
        assert!((level(&mut e, &[on(60)]) - 0.25).abs() < 1e-3);
        level(&mut e, &[off(60)]);
        assert_eq!(e.last_message(), "0,1,0,4321,2500000");
    }
    /// `event_status()` returns `$EVENT_STATUS_INACTIVE` (0) for ignored notes and
    /// `$EVENT_STATUS_MIDI_QUEUE` (4) for active MIDI events inside `on midi_in`
    /// (becoming 0 once ignored via `ignore_midi` or `ignore_event($EVENT_ID)`).
    #[test]
    fn event_status_reports_midi_queue_and_inactive_on_ignored() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare @log
        end on
        on midi_in
            if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON and $MIDI_BYTE_2 > 0)
                @log := @log & \"m:\" & event_status($EVENT_ID)
                if ($MIDI_BYTE_1 = 61)
                    ignore_event($EVENT_ID)
                    @log := @log & \",ign:\" & event_status($EVENT_ID)
                end if
                @log := @log & \"|\"
                message(@log)
            end if
        end on
        on note
            @log := @log & \"n:\" & event_status($EVENT_ID)
            if ($EVENT_NOTE = 60)
                ignore_event($EVENT_ID)
                @log := @log & \",ign:\" & event_status($EVENT_ID)
            end if
            @log := @log & \"|\"
            message(@log)
        end on",
        );
        level(&mut e, &[on(60)]);
        level(&mut e, &[on(61)]);
        assert_eq!(e.last_message(), "m:4|n:1,ign:0|m:4,ign:0|");
        assert_eq!(e.active_voices(), 0);
    }
    /// `change_vol` / `change_tune` / `change_pan` distinguish mode 0 (absolute
    /// across all slots), mode 1 (relative accumulation), and mode 2 (per-slot
    /// absolute preserving earlier slots), and clamp out-of-range offsets.
    #[test]
    fn change_vol_tune_pan_mode_two_and_clamps_across_slots() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = zone(&mut store, 0.5, 0);
        let slot0 = kontra_ksp::compile(
            "on note
            change_vol($EVENT_ID, -6000, 0)
            change_tune($EVENT_ID, 100000, 0)
            change_pan($EVENT_ID, -400, 0)
        end on",
            &[],
        )
        .unwrap();
        let slot1 = kontra_ksp::compile(
        "on note
            change_vol($EVENT_ID, -3000, 2)
            change_vol($EVENT_ID, -1000, 2)
            change_tune($EVENT_ID, 50000, 2)
            change_tune($EVENT_ID, 25000, 2)
            change_pan($EVENT_ID, 200, 2)
            change_pan($EVENT_ID, 100, 2)
            declare $v1 := get_event_par($EVENT_ID, $EVENT_PAR_VOLUME)
            declare $t1 := get_event_par($EVENT_ID, $EVENT_PAR_TUNE)
            declare $p1 := get_event_par($EVENT_ID, $EVENT_PAR_PAN)
            change_vol($EVENT_ID, 9999999, 0)
            change_tune($EVENT_ID, -99999999, 0)
            change_pan($EVENT_ID, 5000, 0)
            message($v1 & \",\" & $t1 & \",\" & $p1 & \"|\" & get_event_par($EVENT_ID, $EVENT_PAR_VOLUME) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_TUNE) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_PAN))
        end on",
        &[],
    )
    .unwrap();
        let mut plan = Plan::new(vec![z], 16);
        plan.scripts = vec![
            kontra_host::script::plan(&slot0, &[], &[]),
            kontra_host::script::plan(&slot1, &[], &[]),
        ];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "-7000,125000,-300|200000,-12000000,1000");
    }
    /// RPN/NRPN address latches, data entry values, and CC 121 Reset All Controllers
    /// are isolated per MIDI channel so interleaved channels never clobber each other.
    #[test]
    fn rpn_nrpn_and_cc_state_are_isolated_per_midi_channel() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zones = vec![zone(&mut store, 0.5, 0)];
        let mut e = engine(
            &store,
            zones,
            "on init
            declare @log
        end on
        on rpn
            @log := @log & \"rpn \" & $RPN_ADDRESS & \" \" & $RPN_VALUE & \"|\"
            message(@log)
        end on
        on nrpn
            @log := @log & \"nrpn \" & $RPN_ADDRESS & \" \" & $RPN_VALUE & \"|\"
            message(@log)
        end on
        on controller
            if ($CC_NUM = 74)
                @log := @log & \"cc74:\" & %CC[74] & \"|\"
                message(@log)
            end if
        end on",
        );
        let ch_cc = |ch: u8, c: u8, v: u8| Timed {
            at: SampleTime(0),
            body: Event::midi1(0xB0 | (ch & 0x0F), c, v),
        };
        let steps = [
            // Channel 0 sets CC 74 and selects RPN 0/1 with MSB 64.
            ch_cc(0, 74, 90),
            ch_cc(0, 101, 0),
            ch_cc(0, 100, 1),
            ch_cc(0, 6, 64),
            // Channel 1 sets CC 74, selects NRPN 1/5 with MSB 3, and sends CC 121 reset.
            ch_cc(1, 74, 20),
            ch_cc(1, 99, 1),
            ch_cc(1, 98, 5),
            ch_cc(1, 6, 3),
            ch_cc(1, 38, 7),
            ch_cc(1, 121, 0),
            // Channel 0 finishes its RPN with LSB 10 — must still see RPN 1 and MSB 64!
            ch_cc(0, 38, 10),
        ];
        level(&mut e, &steps);
        assert_eq!(e.last_message(), "cc74:90|cc74:20|nrpn 133 391|rpn 1 8202|");
        // Channel 0's CC 74 survived Channel 1's CC 121 reset.
        assert_eq!(e.controller(74), Some(90));
    }

    /// CLAP wildcard note-off (`port = -1`) ends a note held on port B whether
    /// `on midi_in` leaves it untouched, re-emits it transposed via `set_midi`,
    /// or transposes it in place via `set_event_par`.
    #[test]
    fn wildcard_note_off_ends_note_on_port_b() {
        let cases = [
            ("untouched", "on midi_in\nend on"),
            (
                "set_midi_transposed",
                "on midi_in
                if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON or $MIDI_COMMAND = $MIDI_COMMAND_NOTE_OFF)
                    ignore_midi
                    set_midi($MIDI_CHANNEL, $MIDI_COMMAND, $MIDI_BYTE_1 + 12, $MIDI_BYTE_2)
                end if
            end on",
            ),
            (
                "in_place_transposed",
                "on midi_in
                if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON or $MIDI_COMMAND = $MIDI_COMMAND_NOTE_OFF)
                    set_event_par($EVENT_ID, $EVENT_PAR_MIDI_BYTE_1, $MIDI_BYTE_1 + 12)
                end if
            end on",
            ),
        ];
        for (label, source) in cases {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut z = zone(&mut store, 0.5, 0);
            z.keys = 0..=127;
            let mut e = engine(&store, vec![z], source);
            let mut b = on(60);
            if let Event::NoteOn { note, .. } = &mut b.body {
                note.port = 1;
            }
            level(&mut e, &[b]);
            assert_eq!(e.active_voices(), 1, "{label}: note on port B");
            let mut any = off(60);
            if let Event::NoteOff(p) = &mut any.body {
                p.port = -1;
            }
            assert_eq!(level(&mut e, &[any]), 0.0, "{label}: note-off silence");
            assert_eq!(e.active_voices(), 0, "{label}: zero active voices");
        }
    }

    /// `get_folder` returns prepared library, patch, factory, and resource-container
    /// directories, or empty string when unset, with zero unhandled actions.
    #[test]
    fn get_folder_returns_prepared_directories() {
        use kontra_engine::ir;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let instrument = ir::Instrument {
        source_path: Some("/library/Instruments/Test.nki".into()),
        library_path: Some("/library".into()),
        scripts: vec![ir::Script {
            name: "test".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: "on init\n message(get_folder($GET_FOLDER_LIBRARY_DIR) & get_folder($GET_FOLDER_PATCH_DIR))\nend on".into(),
            saved: vec![],
            data: vec![],
            links: vec![],
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
        let loaded = kontra_host::instrument::build(instrument, RATE, &mut store);
        let e = Engine::new(Arc::new(loaded.plan), store.client(), RATE);
        assert_eq!(e.last_message(), "/library//library/Instruments/");
        assert_eq!(e.stats().actions_unhandled, 0);

        let cases: [(&str, &str, bool, Option<&str>, &str); 4] = [
            (
                "factory_some",
                "$GET_FOLDER_FACTORY_DIR",
                true,
                Some("/factory/"),
                "/factory/",
            ),
            ("factory_none", "$GET_FOLDER_FACTORY_DIR", true, None, ""),
            (
                "rc_some",
                "$GET_FOLDER_RC_DIR",
                false,
                Some("/lib/"),
                "/lib/",
            ),
            ("rc_none", "$GET_FOLDER_RC_DIR", false, None, ""),
        ];
        for (label, var, is_factory, folder, expected) in cases {
            let src = format!("on init\n message(get_folder({var}))\nend on");
            let script = kontra_ksp::compile(&src, &[]).unwrap();
            let mut plan = Plan::new(vec![], 4);
            let mut sp = kontra_host::script::plan(&script, &[], &[]);
            let val = folder.map(|f| kontra_engine::Text::from_str_cut(f).0);
            if is_factory {
                sp.factory_folder = val;
            } else {
                sp.rc_folder = val;
            }
            plan.scripts.push(sp);
            let e = Engine::new(Arc::new(plan), store.client(), RATE);
            assert_eq!(e.last_message(), expected, "{label}");
            assert_eq!(e.stats().actions_unhandled, 0, "{label}");
        }
    }

    /// KSP event parameters (`get_event_par` / `set_event_par`), `$EVENT_PAR_PLAY_POS`,
    /// `mf_get_event_par`, `change_note`, event marks, and `event_status` / `get_event_ids`.
    #[test]
    fn ksp_event_pars_marks_and_status() {
        let mut ch3_62 = on(62);
        if let Event::NoteOn { note, .. } = &mut ch3_62.body {
            note.channel = 3;
        }
        let cases: [(&str, &str, Blocks, &str); 7] = [
        (
            "built_in_and_free_pars",
            "on note
                set_event_par($EVENT_ID, $EVENT_PAR_0, 10)
                set_event_par($EVENT_ID, $EVENT_PAR_1, 11)
                set_event_par($EVENT_ID, $EVENT_PAR_2, 22)
                set_event_par($EVENT_ID, $EVENT_PAR_3, 33)
                message(get_event_par($EVENT_ID, $EVENT_PAR_NOTE) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_VELOCITY) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_MIDI_CHANNEL) & \",\" & $MIDI_CHANNEL & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_0) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_1) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_2) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_3))
            end on",
            vec![vec![ch3_62]],
            "62,127,3,3,10,11,22,33",
        ),
        (
            "set_note_and_rel_velocity",
            "on init
                declare $n
            end on
            on note
                set_event_par($EVENT_ID, $EVENT_PAR_NOTE, 60)
                $n := get_event_par($EVENT_ID, $EVENT_PAR_NOTE)
            end on
            on release
                set_event_par($EVENT_ID, $EVENT_PAR_REL_VELOCITY, 127)
                message($n & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_REL_VELOCITY))
            end on",
            vec![vec![on(64)], vec![off(64)]],
            "60,127",
        ),
        (
            "play_pos_moves_on",
            "on init
                declare $a
                declare $b
            end on
            on note
                wait(10000)
                $a := get_event_par($EVENT_ID, $EVENT_PAR_PLAY_POS)
                wait(20000)
                $b := get_event_par($EVENT_ID, $EVENT_PAR_PLAY_POS)
                if ($b > $a and $a > 0)
                    message(\"moved\")
                else
                    message($a & \",\" & $b)
                end if
            end on",
            vec![vec![on(60)], vec![]],
            "moved",
        ),
        (
            "midi_object_event_pars",
            "on init
                declare $a
                mf_set_buffer_size(4)
                $a := mf_insert_event(0, 120, $MIDI_COMMAND_NOTE_ON, 64, 90)
                message((mf_get_event_par($a, $EVENT_PAR_MIDI_COMMAND) = $MIDI_COMMAND_NOTE_ON) & \",\" & mf_get_event_par($a, $EVENT_PAR_MIDI_BYTE_1) & \",\" & mf_get_event_par($a, $EVENT_PAR_MIDI_BYTE_2) & \",\" & (mf_get_event_par($a, $EVENT_PAR_ID) = $a) & \",\" & mf_get_event_par($a, $EVENT_PAR_TRACK_NR) & \",\" & mf_get_event_par($a, $EVENT_PAR_POS))
            end on",
            vec![vec![]],
            "1,64,90,1,0,120",
        ),
        (
            "change_note_updates_event_note",
            "on init
                declare %black_keys[5] := (1, 3, 6, 8, 10)
            end on
            on note
                if (search(%black_keys, $EVENT_NOTE mod 12) # -1)
                    change_note($EVENT_ID, $EVENT_NOTE - 1)
                end if
                message($EVENT_NOTE & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_NOTE))
            end on",
            vec![vec![on(61)]],
            "60,60",
        ),
        (
            "event_marks_group_until_deleted",
            "on init
                declare $new_id
                declare $before
            end on
            on note
                set_event_mark($EVENT_ID, $MARK_1)
                $new_id := play_note($EVENT_NOTE + 12, 120, 0, -1)
                set_event_mark($new_id, $MARK_1 + $MARK_2)
                $before := get_event_mark($new_id, $MARK_2)
                delete_event_mark($new_id, $MARK_2)
                message(get_event_mark($EVENT_ID, $MARK_1) & \",\" & get_event_mark($EVENT_ID, $MARK_2) & \",\" & $before & \",\" & get_event_mark($EVENT_ID, $MARK_1 .or. $MARK_2) & \",\" & get_event_mark($new_id, $MARK_2) & \",\" & get_event_mark($new_id, $MARK_1))
            end on",
            vec![vec![on(48)]],
            "1,0,1,1,0,1",
        ),
        (
            "event_status_and_get_event_ids",
            "on init
                declare %ids[8] := (7, 7, 7, 7, 7, 7, 7, 7)
                declare $a
                declare $note_count
            end on
            on note
                if ($EVENT_NOTE = 62)
                    get_event_ids(%ids)
                    $note_count := 0
                    $a := 0
                    while ($a < 8 and %ids[$a] # 0)
                        inc($note_count)
                        inc($a)
                    end while
                    message($note_count & \",\" & %ids[2] & \",\" & (event_status($EVENT_ID) = $EVENT_STATUS_NOTE_QUEUE) & \",\" & (event_status($EVENT_ID + 1) = $EVENT_STATUS_INACTIVE))
                end if
            end on",
            vec![vec![on(60)], vec![on(62)]],
            "2,0,1,1",
        ),
    ];
        for (label, source, steps, want) in cases {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let zones = vec![zone(&mut store, 0.5, 0)];
            let mut e = engine(&store, zones, source);
            for step in &steps {
                level(&mut e, step);
            }
            assert_eq!(e.last_message(), want, "{label}");
        }
    }

    /// Core KSP init queries, control defaults, callback constants, `on release`
    /// key-up state, controller touch, purge async completion, wait ordering,
    /// and missing-target readbacks.
    #[test]
    fn ksp_init_and_callback_message_cases() {
        let cases: [(&str, &str, Blocks, &str, bool); 13] = [
        (
            "menu_value_is_selected_index",
            "on init
                declare ui_menu $m
                declare @s
                add_menu_item($m, \"a\", 10)
                add_menu_item($m, \"b\", 20)
                add_menu_item($m, \"c\", 30)
                add_menu_item($m, \"d\", 20)
                @s := $m & \" \" & get_control_par(get_ui_id($m), $CONTROL_PAR_VALUE)
                set_control_par(get_ui_id($m), $CONTROL_PAR_VALUE, 2)
                @s := @s & \" \" & $m & \" \" & get_control_par(get_ui_id($m), $CONTROL_PAR_VALUE)
                $m := 20
                @s := @s & \" \" & get_control_par(get_ui_id($m), $CONTROL_PAR_VALUE)
                $m := 99
                @s := @s & \" \" & get_control_par(get_ui_id($m), $CONTROL_PAR_VALUE)
                @s := @s & \" \" & get_control_par(get_ui_id($m), $CONTROL_PAR_SELECTED_ITEM_IDX)
                set_control_par(get_ui_id($m), $CONTROL_PAR_VALUE, 7)
                message(@s & \" \" & $m)
            end on",
            vec![],
            "10 0 30 2 1 1 1 0",
            false,
        ),
        (
            "ksp_timer_microseconds_since_reset",
            "on note
                reset_ksp_timer
                wait(10000)
                message($KSP_TIMER)
            end on",
            vec![
                vec![on(60)],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
            ],
            "10000",
            false,
        ),
        (
            "output_channel_names",
            "on init
                declare @names
                @names := output_channel_name(0) & \"|\" & output_channel_name(1) & \"|\" & output_channel_name(-1)
            end on
            on note
                message(@names)
            end on",
            vec![vec![on(60)]],
            "Out 1|Out 2|",
            false,
        ),
        (
            "new_menu_first_entry_value",
            "on init
                declare ui_menu $m
                add_menu_item($m, \"a\", 10)
                add_menu_item($m, \"b\", 20)
                declare $at_init
                $at_init := $m
            end on
            on note
                message($at_init & \" \" & $m)
            end on",
            vec![vec![on(60)]],
            "10 10",
            false,
        ),
        (
            "callback_type_and_signal_constants",
            "on init
                message($NI_CALLBACK_TYPE & \" \" & $NI_SIGNAL_TIMER_MS & \" \" & $NI_SIGNAL_TRANSP_START & \" \" & $NI_BUS_OFFSET)
            end on",
            vec![vec![]],
            "5 3 1 1024",
            false,
        ),
        (
            "output_channels_and_disable_logging",
            "on init
                disable_logging($NI_LOG_MESSAGE)
                message($NUM_OUTPUT_CHANNELS)
            end on",
            vec![],
            "16",
            true,
        ),
        (
            "ranged_control_starts_at_min",
            "on init
                declare ui_value_edit $ve(2, 4, 1)
                declare ui_value_edit $vn(-9, -3, 1)
                declare ui_knob $kn(5, 9, 1)
                declare ui_slider $sl(3, 7)
                declare @t
                @t := $ve & \";\" & $vn & \";\" & $kn & \";\" & $sl & \";\" & 100 / $ve
            end on
            on note
                message(@t)
            end on",
            vec![vec![on(60)]],
            "2;-9;5;3;50",
            false,
        ),
        (
            "release_sees_key_up",
            "on release
                message(\"down \" & %KEY_DOWN[60])
            end on",
            vec![vec![on(60)], vec![off(60)]],
            "down 0",
            false,
        ),
        (
            "controller_sees_touched",
            "on controller
                message($CC_NUM & \":\" & %CC[1] & \":\" & %CC_TOUCHED[1] & \":\" & %CC_TOUCHED[11])
            end on",
            vec![vec![cc(1, 90)]],
            "1:90:1:0",
            false,
        ),
        (
            "unrouted_mod_value_reads_back",
            "on init
                set_event_par_arr($ALL_EVENTS, $EVENT_PAR_MOD_VALUE_ID, 300000, 7)
            end on
            on note
                message(get_event_par_arr($EVENT_ID, $EVENT_PAR_MOD_VALUE_ID, 7))
            end on",
            vec![vec![on(60)]],
            "300000",
            false,
        ),
        (
            "purge_reports_id_in_async_complete",
            "on init
                declare $id
                $id := purge_group(0, 0)
            end on
            on async_complete
                message($NI_ASYNC_ID & \" \" & $id & \" \" & $NI_ASYNC_EXIT_STATUS & \" \" & $NI_CALLBACK_TYPE)
            end on",
            vec![vec![]],
            "1 1 1 13",
            false,
        ),
        (
            "waits_ending_in_one_frame_in_time_order",
            "on init
                declare @log
            end on
            on note
                if ($EVENT_NOTE = 60)
                    wait(10)
                    @log := @log & \"a\"
                else
                    wait(5)
                    @log := @log & \"b\"
                end if
                message(@log)
            end on",
            vec![vec![on(60), on(62)]],
            "ba",
            false,
        ),
        (
            "missing_target_reads_zero_and_empty",
            "on init
                set_engine_par($ENGINE_PAR_RELEASE, 500000, 0, 5, -1)
                message(get_engine_par($ENGINE_PAR_RELEASE, 0, 5, -1) & \"|\" & get_engine_par_disp($ENGINE_PAR_RELEASE, 0, 5, -1) & \"|\")
            end on",
            vec![],
            "0||",
            true,
        ),
    ];
        for (label, source, steps, want, check_unhandled) in cases {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let zones = vec![zone(&mut store, 0.5, 0)];
            let mut e = engine(&store, zones, source);
            for step in &steps {
                level(&mut e, step);
            }
            assert_eq!(e.last_message(), want, "{label}");
            if check_unhandled {
                assert_eq!(e.stats().actions_unhandled, 0, "{label}: unhandled");
            }
        }
    }
}
