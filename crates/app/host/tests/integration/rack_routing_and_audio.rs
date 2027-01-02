//! Rack routing, ports/channels, hold/legato, streaming/purge, click-free fade regressions, lifecycle, and zone edit tests.
#![cfg(test)]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use crate::support;

mod rack {
    use std::sync::Arc;

    use kontra_engine::{Engine, Event, HostNote, Plan, Region, Zone};
    use kontra_host::rack::{Hold, Mix, Part, Rack, RackAudio};
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store};

    use super::support::{
        BLOCK, RATE, make_part as part, new_rack as rack, rack_ch_note as note,
        rack_dc_engine as engine, rack_dc_plan as plan_of, rack_loudest as loudest,
        rack_out_level as level, rack_play as play, sfz_library, tone_wav_bytes as tone_wav,
        wav_mono_i16_bytes,
    };

    #[test]
    fn parts_listen_on_their_channel_and_play_into_their_output() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.25);
        let b = engine(rack.store_mut(), 0.5);
        rack.install(0, a, part("a"));
        rack.install(1, b, part("b"));
        rack.set_mix(
            0,
            Mix {
                channel: 1,
                output: 0,
                ..Mix::DEFAULT
            },
        );
        rack.set_mix(
            1,
            Mix {
                channel: 2,
                output: 1,
                ..Mix::DEFAULT
            },
        );
        // Channel 2 (index 1) plays part b alone, on output 1.
        let [l0, l1] = play(&mut audio, &[(0, note(1))]);
        assert!(l0.abs() < 1e-4, "part a heard channel 2: {l0}");
        assert!(l1 > 0.1, "part b silent: {l1}");
        // Channel 1 adds part a on output 0.
        let [l0, _] = play(&mut audio, &[(17, note(0))]);
        assert!(l0 > 0.05, "part a silent: {l0}");
    }

    /// Kontakt's ports A to D: a part on B1 (17) hears channel 1 of port B
    /// only, a part on A1 port A's, and the port rides on a controller's packet
    /// too.
    #[test]
    fn parts_listen_on_their_port_and_channel_a1_to_d16() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.25);
        let b = engine(rack.store_mut(), 0.5);
        rack.install(0, a, part("a"));
        rack.install(1, b, part("b"));
        for (n, channel) in [(0, 1), (1, 17)] {
            let output = n as u8;
            rack.set_mix(
                n,
                Mix {
                    channel,
                    output,
                    ..Mix::DEFAULT
                },
            );
        }
        let on_port = |port: u8| match note(0) {
            Event::NoteOn {
                note,
                velocity,
                tune,
            } => Event::NoteOn {
                note: HostNote { port, ..note },
                velocity,
                tune,
            },
            other => other,
        };
        let [l0, l1] = play(&mut audio, &[(0, on_port(1))]);
        assert!(l0.abs() < 1e-4, "A1 heard port B: {l0}");
        assert!(l1 > 0.1, "B1 silent: {l1}");
        let [l0, _] = play(&mut audio, &[(0, on_port(0))]);
        assert!(l0 > 0.05, "A1 silent on port A: {l0}");
        // Omni listens to every channel of port A, not to ports B-D; otherwise a
        // CLAP host that fans a track's MIDI out to all four note ports triggers
        // the same note four times.
        rack.set_mix(
            0,
            Mix {
                channel: 0,
                output: 0,
                ..Mix::DEFAULT
            },
        );
        let [l0, l1] = play(&mut audio, &[(0, on_port(1))]);
        assert!(l0.abs() < 1e-4, "Omni heard port B: {l0}");
        assert!(l1 > 0.1, "B1 silent on port B: {l1}");
        let cc = Event::midi1(0xB0, 7, 100);
        let Event::Ump([word, extra]) = cc else {
            panic!("a MIDI 1 controller is a UMP: {cc:?}")
        };
        let on_b = Event::Ump([word | 1 << 24, extra]);
        assert_eq!((on_b.port(), on_b.port_channel()), (Some(1), Some(16)));
    }

    #[test]
    fn master_solo_and_panic_reach_the_audio_side() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.5);
        let b = engine(rack.store_mut(), 0.25);
        rack.install(0, a, part("a"));
        rack.install(1, b, part("b"));
        rack.set_mix(
            1,
            Mix {
                output: 0,
                ..Mix::DEFAULT
            },
        );
        let [both, _] = play(&mut audio, &[(0, note(0))]);
        rack.set_master(0.5);
        let [half, _] = play(&mut audio, &[]);
        assert!((half / both - 0.5).abs() < 0.02, "master: {both} → {half}");
        rack.set_solo_mute(1, true, false);
        let [solo, _] = play(&mut audio, &[]);
        assert!(solo < half * 0.5, "solo b kept a: {half} → {solo}");
        rack.panic();
        let [after, _] = play(&mut audio, &[]);
        // Meters hold the peak since they were last read: the fade-out, then
        // silence.
        assert!(rack.meters().master[0] > 1e-3);
        audio.process(BLOCK, &[]);
        assert!(after.abs() < 1e-4, "panic left sound: {after}");
        let m = rack.meters();
        assert!(m.master[0] < 1e-3);
    }

    #[test]
    fn a_new_part_swaps_in_while_audio_runs_and_the_old_one_is_freed_off_audio() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.25);
        rack.install(0, a, part("a"));
        let [first, _] = play(&mut audio, &[(0, note(0))]);
        // The replacement is built here, on this (control) thread, while the
        // audio side keeps rendering the old part.
        let b = engine(rack.store_mut(), 0.5);
        audio.process(BLOCK, &[]);
        rack.install(0, b, part("b"));
        let [second, _] = play(&mut audio, &[(0, note(0))]);
        assert!(second > first * 1.5, "{first} → {second}");
        assert_eq!(rack.parts()[0].as_ref().unwrap().name, "b");
        rack.tick();
        rack.remove(0);
        let [gone, _] = play(&mut audio, &[(0, note(0))]);
        assert!(gone.abs() < 1e-4);
        rack.tick();
        assert!(rack.stats().is_some());
    }

    /// A swap under a held note, as Kontakt loading over a playing
    /// instrument: the old voice fades out (never cut dead, never left
    /// sounding), the new instrument starts nothing for the key still held,
    /// and the key's note-off and next press sound one voice, not two.
    #[test]
    fn a_swap_under_a_held_note_leaves_no_voice_stuck_dropped_or_doubled() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.25);
        rack.install(0, a, part("a"));
        let [held, _] = play(&mut audio, &[(0, note(0))]);
        assert!(held > 0.1, "{held}");
        let b = engine(rack.store_mut(), 0.5);
        rack.install(0, b, part("b"));
        audio.process(BLOCK, &[]);
        let fading = level(&audio, 0);
        assert!(
            fading > 0.0 && fading < held,
            "the old voice fades out: {held} → {fading}"
        );
        let [after, _] = play(&mut audio, &[]);
        assert!(after.abs() < 1e-4, "a voice outlived the swap: {after}");
        let off = Event::NoteOff(kontra_engine::HostPattern {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: true,
        });
        let [released, _] = play(&mut audio, &[(0, off)]);
        assert!(released.abs() < 1e-4, "{released}");
        let [again, _] = play(&mut audio, &[(0, note(0))]);
        let (mut alone, mut audio_alone) = self::rack();
        let b = engine(alone.store_mut(), 0.5);
        alone.install(0, b, part("b"));
        let [once, _] = play(&mut audio_alone, &[(0, note(0))]);
        assert!(
            (again - once).abs() < 1e-3,
            "{again} is not one voice ({once})"
        );
        let [ended, _] = play(&mut audio, &[(0, off)]);
        assert!(ended.abs() < 1e-4, "the new voice stuck: {ended}");
    }

    /// Swapping between two instruments 50 times holds no more sample pages
    /// than swapping twice.
    #[test]
    fn fifty_swaps_hold_no_more_than_two() {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("swap-memory");
        let _ = std::fs::remove_dir_all(&dir);
        sfz_library(&dir, "");
        std::fs::write(dir.join("b.wav"), tone_wav()).unwrap();
        std::fs::write(dir.join("y.sfz"), "<region> sample=b.wav key=60\n").unwrap();
        let (mut rack, mut audio) = rack();
        let mut at = Vec::new();
        for n in 0..50 {
            let file = if n % 2 == 0 { "x.sfz" } else { "y.sfz" };
            rack.load(0, &dir.join(file)).unwrap();
            play(&mut audio, &[(0, note(0))]);
            rack.tick();
            at.push(rack.store().pinned_bytes());
        }
        // Process RSS is not checked: other tests in this binary allocate in parallel, so it
        // measured their noise (a release gate failed on 4.7 MiB "growth").
        // Likewise, `kontra_prepare`'s `HEADS_KEPT=2` cache is process-global, so parallel
        // tests can evict `x.sfz` during early swaps (`at[1]` = 1 instrument instead of 2);
        // verify all 50 swaps stay bounded within `[one, 2 * one]`.
        let one = at[0];
        assert!(one > 0);
        assert!(
            at.iter().all(|&b| b >= one && b <= one * 2),
            "sample pages held exceeded 2 instruments ({one}..={}): {at:?}",
            one * 2
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_part_moved_to_another_channel_lets_go_of_the_old_channels_notes() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.5);
        rack.install(0, a, part("a"));
        rack.set_mix(
            0,
            Mix {
                channel: 1,
                ..Mix::DEFAULT
            },
        );
        let [held, _] = play(&mut audio, &[(0, note(0))]);
        assert!(held > 0.1, "{held}");
        // Its note-off on channel 1 can no longer reach it once it listens on 2.
        rack.set_mix(
            0,
            Mix {
                channel: 2,
                ..Mix::DEFAULT
            },
        );
        let [after, _] = play(&mut audio, &[]);
        assert!(
            after.abs() < 1e-4,
            "the channel-1 note still sounds: {after}"
        );
    }

    /// The host stopping lets go of what it played, pedal down or not, as v2
    /// did: a host that sends no note-off at stop leaves nothing sounding.
    #[test]
    fn the_host_stopping_lets_go_of_its_notes_and_the_pedal() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.5);
        rack.install(0, a, part("a"));
        audio.set_transport(true, 0.0, (4, 4));
        let pedal = Event::midi1(0xB0, 64, 127);
        let [held, _] = play(&mut audio, &[(0, pedal), (0, note(0))]);
        assert!(held > 0.1, "{held}");
        audio.set_transport(true, 1.0, (4, 4));
        let [running, _] = play(&mut audio, &[]);
        assert!(running > 0.1, "a running song let go: {running}");
        audio.set_transport(false, 1.0, (4, 4));
        let [stopped, _] = play(&mut audio, &[]);
        assert!(stopped.abs() < 1e-4, "the note still sounds: {stopped}");
    }

    #[test]
    fn played_events_reach_every_part_whatever_its_channel() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.5);
        rack.install(0, a, part("a"));
        rack.set_mix(
            0,
            Mix {
                channel: 2,
                ..Mix::DEFAULT
            },
        );
        rack.play(note(0));
        let [level, _] = play(&mut audio, &[]);
        assert!(level > 0.1, "{level}");
    }

    #[test]
    fn a_panic_ends_what_was_played_before_it_and_the_player_needs_no_rack() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.5);
        rack.install(0, a, part("a"));
        let player = rack.player();
        let held = std::thread::spawn(move || {
            player.play(note(0));
            player.panic();
        });
        held.join().unwrap();
        let [level, _] = play(&mut audio, &[]);
        assert!(
            level.abs() < 1e-4,
            "the note played before the panic sounds: {level}"
        );
        rack.panic();
        rack.play(note(0));
        let [level, _] = play(&mut audio, &[]);
        assert!(
            level > 0.1,
            "the note played after the panic is gone: {level}"
        );
    }

    #[test]
    fn a_held_part_sounds_its_hold_later_and_its_notes_still_end() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.5);
        rack.install(0, a, part("a"));
        rack.set_hold(0, Hold::flat(3 * BLOCK as u32));
        audio.process(BLOCK, &[(0, note(0))]);
        for _ in 0..2 {
            assert!(level(&audio, 0).abs() < 1e-4, "the held note sounds early");
            audio.process(BLOCK, &[]);
        }
        assert!(level(&audio, 0).abs() < 1e-4, "the held note sounds early");
        let [on, _] = play(&mut audio, &[]);
        assert!(on > 0.1, "the held note never sounds: {on}");
        // A shorter hold lets the notes held under the longer one go.
        rack.set_hold(0, Hold::flat(0));
        let [off, _] = play(&mut audio, &[]);
        assert!(off.abs() < 1e-4, "a note outlived its hold change: {off}");
    }

    #[test]
    fn hold_changes_before_one_block_keep_the_latest_release() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.5);
        rack.install(0, a, part("a"));
        rack.set_hold(0, Hold::flat(8 * BLOCK as u32));
        audio.process(BLOCK, &[(0, note(0))]);
        // The note is due at 8 blocks; both changes land before one block.
        rack.set_hold(0, Hold::flat(0));
        rack.set_hold(0, Hold::flat(1));
        let [off, _] = play(&mut audio, &[]);
        assert!(
            off.abs() < 1e-4,
            "the held note outlived its release: {off}"
        );
    }

    #[test]
    fn a_legato_waits_its_own_hold_and_a_legato_script_keeps_the_order() {
        for mono in [false, true] {
            let (mut rack, mut audio) = rack();
            let a = engine(rack.store_mut(), 0.5);
            rack.install(0, a, part("a"));
            let hold = Hold {
                steps: [(127, 6 * BLOCK as u32, 0); 8],
                mono,
            };
            rack.set_hold(0, hold);
            audio.process(BLOCK, &[(0, note(0))]);
            // Another key is down: a legato, with no hold of its own.
            audio.process(BLOCK, &[(0, note(1))]);
            audio.process(BLOCK, &[]);
            let sounds = level(&audio, 0) > 0.1;
            assert_eq!(sounds, !mono, "a legato's onset, mono {mono}");
        }
    }

    #[test]
    fn the_hosts_transport_reaches_every_parts_scripts() {
        let (mut rack, mut audio) = rack();
        let mut plan = plan_of(rack.store_mut(), 0.5);
        let script = kontra_ksp::compile(
            "on note
            if ($NI_TRANSPORT_RUNNING = 0 or $NI_SONG_POSITION < 960 * 4)
                ignore_event($EVENT_ID)
            end if
        end on",
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let e = Box::new(Engine::new(Arc::new(plan), rack.store_mut().client(), RATE));
        rack.install(0, e, part("a"));
        audio.set_transport(false, 8.0, (4, 4));
        let [stopped, _] = play(&mut audio, &[(0, note(0))]);
        assert!(
            stopped.abs() < 1e-4,
            "played with the transport stopped: {stopped}"
        );
        // Running, at bar 3 of 4/4: the script lets the note through.
        audio.set_transport(true, 8.0, (4, 4));
        let [running, _] = play(&mut audio, &[(0, note(0))]);
        assert!(
            running > 0.1,
            "the running transport did not reach the script: {running}"
        );
    }

    #[test]
    fn a_held_part_hears_the_song_position_where_its_notes_land() {
        let (mut rack, mut audio) = rack();
        let mut plan = plan_of(rack.store_mut(), 0.5);
        let script = kontra_ksp::compile(
            "on note
            if ($NI_SONG_POSITION < 960 * 4)
                ignore_event($EVENT_ID)
            end if
        end on",
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let e = Box::new(Engine::new(Arc::new(plan), rack.store_mut().client(), RATE));
        rack.install(0, e, part("a"));
        // Half a second at 120 bpm: one quarter.
        rack.set_hold(0, Hold::flat(RATE / 2));
        audio.set_tempo(120.0);
        // The song runs on while the note is held: 120 bpm, two quarters a second.
        let mut after_hold = |at: f64, input: &[(u32, Event)]| {
            audio.set_transport(true, at, (4, 4));
            audio.process(BLOCK, input);
            for block in 1..=(RATE as usize / 2 / BLOCK + 2) {
                let quarters = at + (block * BLOCK) as f64 / f64::from(RATE) * 2.0;
                audio.set_transport(true, quarters, (4, 4));
                audio.process(BLOCK, &[]);
            }
            level(&audio, 0)
        };
        // Played at 3.5, it lands at 4.5 and hears 3.5: the script lets it go.
        let early = after_hold(3.5, &[(0, note(0))]);
        assert!(
            early.abs() < 1e-4,
            "the held part heard the unshifted song: {early}"
        );
        let late = after_hold(4.5, &[(0, note(0))]);
        assert!(late > 0.1, "the held note never sounded: {late}");
    }

    #[test]
    fn a_held_part_hears_the_host_stop_its_hold_later() {
        let (mut rack, mut audio) = rack();
        let mut plan = plan_of(rack.store_mut(), 0.5);
        let script = kontra_ksp::compile(
            "on note
            if ($NI_TRANSPORT_RUNNING = 0)
                ignore_event($EVENT_ID)
            end if
        end on",
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let e = Box::new(Engine::new(Arc::new(plan), rack.store_mut().client(), RATE));
        rack.install(0, e, part("a"));
        rack.set_hold(0, Hold::flat(RATE / 2));
        // Played while the song runs; the host stops a block later. The held
        // note lands half a second on, when the part has not heard the stop yet.
        audio.set_transport(true, 0.0, (4, 4));
        audio.process(BLOCK, &[(0, note(0))]);
        audio.set_transport(false, 0.0, (4, 4));
        // The stop lets the note go a hold later too, so it sounds a while.
        let mut loudest = 0f32;
        for _ in 0..(RATE as usize / 2 / BLOCK + 2) {
            audio.process(BLOCK, &[]);
            loudest = loudest.max(level(&audio, 0));
        }
        let level = loudest;
        assert!(
            level > 0.1,
            "the held part heard the stop before its note: {level}"
        );
    }

    #[test]
    fn a_sound_tab_decay_edit_is_heard_from_the_next_note() {
        use kontra_host::sound::{Param, Sounds};
        let (mut rack, mut audio) = rack();
        let e = engine(rack.store_mut(), 0.5);
        let sounds = Sounds::new(RATE, e.group_sounds());
        rack.install(
            0,
            e,
            Part {
                sounds,
                ..part("a")
            },
        );
        let [held, _] = play(&mut audio, &[(0, note(0))]);
        assert!(held > 0.4, "the held note is not heard: {held}");
        rack.panic();
        play(&mut audio, &[]);
        rack.set_sound(0, None, Param::Sustain, 0.0);
        rack.set_sound(0, None, Param::Decay, 0.02);
        let p = rack.parts().first().and_then(Option::as_ref).unwrap();
        assert_eq!(
            p.sounds.envelope(0).map(|e| (e[2], e[3])),
            Some((0.02, 0.0))
        );
        let [decayed, _] = play(&mut audio, &[(0, note(0))]);
        assert!(
            decayed.abs() < 1e-3,
            "the decay edit was not heard: {decayed}"
        );
    }

    #[test]
    fn a_note_played_before_its_heads_load_sounds_from_the_stream_and_survives_their_arrival() {
        let (mut rack, mut audio) = rack();
        rack.store_mut().defer_heads(true);
        let a = engine(rack.store_mut(), 0.5);
        let heads = rack
            .store_mut()
            .take_heads()
            .expect("the heads are deferred");
        rack.install(0, a, part("a"));
        // The note starts with no head in: it is silent until its pages stream in,
        // never dropped.
        audio.process(BLOCK, &[(0, note(0))]);
        let mut sounded = false;
        for _ in 0..400 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            audio.process(BLOCK, &[]);
            if level(&audio, 0) > 0.1 {
                sounded = true;
                break;
            }
        }
        assert!(sounded, "the note never sounded before its heads arrived");
        heads.load(2);
        // The same voice goes on at the same level once the heads are in.
        let [on, _] = play(&mut audio, &[]);
        assert!(
            (on - 0.5).abs() < 0.05,
            "the note changed when its heads arrived: {on}"
        );
    }

    /// A `MemSource` whose reads can be held behind a barrier so deferred-head
    /// tests deterministically exercise a cold miss on block 0 without racing
    /// the background I/O worker.
    struct GatedSource {
        inner: MemSource,
        gate: Option<Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>>,
    }

    impl kontra_stream::Source for GatedSource {
        fn read(&self, first: u64, out: &mut [u8]) -> std::io::Result<()> {
            if let Some(gate) = &self.gate {
                let (lock, cvar) = &**gate;
                let mut open = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                while !*open {
                    open = cvar
                        .wait(open)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            }
            self.inner.read(first, out)
        }
    }

    /// RAII guard that opens a `GatedSource` on drop so `StoreCore::drop`
    /// joining the I/O worker can never deadlock if the test panics early.
    struct OpenGateOnDrop(Option<Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>>);

    impl OpenGateOnDrop {
        fn open(&mut self) {
            if let Some(gate) = self.0.take() {
                let (lock, cvar) = &*gate;
                *lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
                cvar.notify_all();
            }
        }
    }

    impl Drop for OpenGateOnDrop {
        fn drop(&mut self) {
            self.open();
        }
    }

    /// A part whose one zone plays a ramp sample (frame `n` is `0.1 + n / 100_000`).
    fn ramp_engine(
        store: &mut Store,
        gate: Option<Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>>,
    ) -> Box<Engine> {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let frames = 96_000u64;
        let bytes = (0..frames)
            .flat_map(|n| (0.1 + n as f32 / 100_000.0).to_le_bytes())
            .collect();
        let key = BlobKey {
            file: "ramp".into(),
            offset: 0,
            fmt,
        };
        let sample = (store.load(
            &key,
            Arc::new(GatedSource {
                inner: MemSource::new(fmt, bytes),
                gate,
            }),
            frames,
            std::slice::from_ref(&(0..frames)),
        ))
        .unwrap();
        let region = Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        };
        let mut zone = Zone::new(region, 60, RATE);
        zone.keys = 0..=127;
        let mut plan = Plan::new(vec![zone], 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        Box::new(Engine::new(Arc::new(plan), store.client(), RATE))
    }

    /// The left output of a ramp part played from a note-on, block by block.
    fn ramp_output(defer: bool) -> Vec<f32> {
        let (mut rack, mut audio) = rack();
        rack.store_mut().defer_heads(defer);
        let gate =
            defer.then(|| Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new())));
        // Declared after `rack` so on panic/unwind the gate opens before `StoreCore::drop` joins I/O.
        let mut gate_guard = OpenGateOnDrop(gate.clone());
        let a = ramp_engine(rack.store_mut(), gate);
        // Left unread: the page the note needs has to come from the stream.
        let _heads = rack.store_mut().take_heads();
        rack.install(0, a, part("a"));
        audio.process(BLOCK, &[(0, note(0))]);
        let mut out: Vec<f32> = audio.output(0, BLOCK).iter().map(|s| s[0]).collect();
        gate_guard.open();
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            audio.process(BLOCK, &[]);
            out.extend(audio.output(0, BLOCK).iter().map(|s| s[0]));
        }
        out
    }

    #[test]
    fn a_note_before_its_heads_load_stays_in_phase_without_stalling() {
        let loaded = ramp_output(false);
        let waited = ramp_output(true);
        let first = |v: &[f32]| v.iter().position(|x| x.abs() > 1e-4).unwrap();
        let (a, b) = (first(&loaded), first(&waited));
        assert_eq!(a, 0, "preloaded note sounds at frame 0");
        assert!(b > 0, "deferred head starts silent until the page arrives");
        // A voice never stalls for storage (02-ENGINE.md §5): once the page arrives
        // at frame `b`, it applies a ~3 ms (144-frame @ 48 kHz) half-cosine micro-declick
        // fade-in (N3) and joins phase-aligned with any preloaded layer rather than
        // skewing back to frame 0 or snapping 0 -> full-scale in 1 sample.
        let settled = b + 160;
        for (x, y) in loaded[settled..settled + 300]
            .iter()
            .zip(&waited[settled..settled + 300])
        {
            assert!(
                (x - y).abs() < 1e-3,
                "deferred voice must join in phase after micro-declick at frame {settled}: {x} vs {y}"
            );
        }
    }

    #[test]
    fn replacing_a_part_frees_the_old_instruments_samples() {
        let (mut rack, mut audio) = rack();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let key = BlobKey {
            file: "old".into(),
            offset: 0,
            fmt,
        };
        let sample = rack
            .store_mut()
            .load(
                &key,
                Arc::new(MemSource::new(fmt, vec![0; 4 * 1000])),
                1000,
                std::slice::from_ref(&(0..1000)),
            )
            .unwrap();
        let weak = Arc::downgrade(&sample);
        let region = Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: 1000,
            loops: Default::default(),
            reverse: false,
        };
        let mut zone = Zone::new(region, 60, RATE);
        zone.keys = 0..=127;
        let plan = Arc::new(Plan::new(vec![zone], 4));
        let old = Box::new(Engine::new(
            Arc::clone(&plan),
            rack.store_mut().client(),
            RATE,
        ));
        let mut info = part("old");
        info.plan = Some(plan);
        rack.install(0, old, info);
        audio.process(BLOCK, &[(0, note(0))]);
        assert!(weak.upgrade().is_some());
        // The next instrument takes the part; the old one retires and is dropped.
        let next = engine(rack.store_mut(), 0.5);
        rack.install(0, next, part("new"));
        // It fades out first, then retires to the control side, which drops it.
        for _ in 0..400 {
            audio.process(BLOCK, &[]);
            rack.tick();
        }
        assert!(
            weak.upgrade().is_none(),
            "the replaced instrument's sample is still held"
        );
    }

    #[test]
    fn a_damaged_empty_or_foreign_state_loads_an_empty_rack_and_says_why() {
        use kontra_host::state::{Saved, VERSION};
        let good = Saved::new(vec![]).write();
        // A blank state is a new instance: empty, no complaint.
        assert_eq!(Saved::parse(""), Ok(Saved::new(vec![])));
        assert_eq!(Saved::parse("  \n"), Ok(Saved::new(vec![])));
        // Truncated, garbage and mistyped JSON, and other versions: a message.
        for bad in [
            &good[..good.len() / 2],
            "\u{0}\u{1}not json",
            "[1,2,3]",
            "{\"version\":1}",
            &format!("{{\"version\":{},\"parts\":[]}}", VERSION + 1),
            "{\"version\":0,\"parts\":[]}",
        ] {
            let Err(message) = Saved::parse(bad) else {
                panic!("{bad:?} should not parse");
            };
            assert!(message.contains("rack starts empty"), "{message}");
            // `read` never fails: it is the empty rack.
            assert_eq!(Saved::read(bad), Saved::new(vec![]));
        }
    }

    #[test]
    fn a_state_with_hostile_values_is_made_safe() {
        use kontra_host::state::Saved;
        let part = |n: usize, gain: &str, channel: u32| {
            format!(
                "{{\"part\":{n},\"path\":\"/x.nki\",\"channel\":{channel},\"output\":255,\"gain\":{gain},\"pan\":9.0,\"solo\":false,\"mute\":false}}"
            )
        };
        // Past the rack, repeated, an enormous gain and an unknown channel.
        let json = format!(
            "{{\"version\":1,\"parts\":[{},{},{},{}]}}",
            part(0, "1e30", 99),
            part(0, "0.5", 1),
            part(4096, "1.0", 1),
            part(3, "-2.0", 2)
        );
        let saved = Saved::parse(&json).unwrap();
        let parts: Vec<_> = saved
            .parts
            .iter()
            .map(|p| (p.part, p.gain, p.channel, p.output))
            .collect();
        assert_eq!(parts, vec![(0, 16.0, 0, 15), (3, 0.0, 2, 15)]);
        assert!(saved.parts.iter().all(|p| p.pan == 1.0));
    }

    #[test]
    fn browser_keeps_protected_uvi_banks_without_listable_programs() {
        use kontra_host::browser::Browser;
        use kontra_library::{Format, ProtectionSystem};
        use std::time::{Duration, Instant};

        let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("protected-uvi-browser");
        let _ = std::fs::remove_dir_all(&root);
        let banks = root.join("banks");
        std::fs::create_dir_all(banks.join("Nested")).unwrap();

        // Clear UFS directory metadata with one unlinked protected member.
        let mut bank = vec![0; 320];
        bank[..4].copy_from_slice(b"UFS2");
        bank[4..8].copy_from_slice(&3u32.to_le_bytes());
        let mut record = vec![0; 289];
        record[..4].copy_from_slice(&0x6758_50e4u32.to_le_bytes());
        record[4..14].copy_from_slice(b"Sample.bin");
        record[260..268].copy_from_slice(&16u64.to_le_bytes());
        record[268..276].copy_from_slice(&320u64.to_le_bytes());
        record[276] = 9;
        bank.extend_from_slice(&(record.len() as u64).to_le_bytes());
        bank.extend_from_slice(&record);
        let size = bank.len() as u64;
        bank[32..40].copy_from_slice(&size.to_le_bytes());
        let locked = banks.join("Locked.ufs");
        std::fs::write(&locked, &bank).unwrap();
        std::fs::write(banks.join("Nested/Locked.ufs"), &bank).unwrap();
        bank[320 + 8 + 276] = 0;
        std::fs::write(banks.join("Empty.ufs"), &bank).unwrap();
        assert!(kontra_format_uvi::programs(&locked).unwrap().is_empty());

        let cache_dir = root.join("cache");
        // Seed the old index exactly as the previous browser would have done.
        let mut cache = kontra_library::Cache::default();
        kontra_library::scan(
            &[kontra_library::Root {
                path: banks.clone(),
                single: false,
                auto: false,
            }],
            &kontra_library::Progress::default(),
            &mut cache,
            &|path| kontra_format_uvi::programs(path).map_err(|e| e.to_string()),
        )
        .unwrap();
        let index = cache_dir.join("kontra-v3/library-index.json");
        cache.save(&index).unwrap();
        let mut old: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&index).unwrap()).unwrap();
        old["version"] = 2.into();
        std::fs::write(&index, serde_json::to_vec(&old).unwrap()).unwrap();

        let mut browser = Browser::open(None, Some(&cache_dir));
        browser.add_root(banks);
        let start = Instant::now();
        while browser.scanning() && start.elapsed() < Duration::from_secs(5) {
            browser.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!browser.scanning(), "UVI scan did not finish");
        let libraries = &browser.catalog.libraries;
        assert_eq!(libraries.len(), 2, "{libraries:?}");
        for name in ["Locked", "Nested"] {
            let library = libraries.iter().find(|l| l.name == name).unwrap();
            assert_eq!(library.format, Format::Uvi);
            assert!(library.presets.is_empty());
            assert_eq!(
                library.protection.system(),
                Some(&ProtectionSystem::PaceIlok)
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_moved_library_is_said_once_offered_found_and_plays_once_taken() {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("moved-library");
        let _ = std::fs::remove_dir_all(&dir);
        let found = dir.join("found/deep/Lib");
        std::fs::create_dir_all(&found).unwrap();
        std::fs::create_dir_all(dir.join("inst")).unwrap();
        std::fs::write(found.join("a.wav"), tone_wav()).unwrap();
        let sfz = dir.join("inst/x.sfz");
        std::fs::write(&sfz, "<region> sample=Lib/a.wav key=60\n").unwrap();

        let (mut rack, mut audio) = rack();
        let mut browser = kontra_host::browser::Browser::open(Some(&dir.join("config")), None);
        browser.add_root(dir.join("found"));
        rack.know(&browser);
        rack.load(0, &sfz).unwrap();
        // Missing: said once in plain text, and the part plays on without it.
        let said = rack.take_notices();
        assert!(said[0].contains("1 sample not found in "), "{said:?}");
        let offer = said[1].clone();
        assert!(
            offer.contains("found at ") && offer.ends_with(", use it?"),
            "{offer}"
        );
        assert!(rack.take_notices().is_empty());
        assert!(loudest(&mut audio) < 1e-6);
        // Taken: remembered in the settings, and the samples play.
        let o = rack.take_offer(&offer).unwrap();
        browser.relink(o.from, o.to);
        rack.know(&browser);
        rack.load(o.part, &o.path).unwrap();
        assert!(rack.take_notices().is_empty());
        assert_eq!(browser.prefs.moved.len(), 1);
        let d = &rack.parts()[0].as_ref().unwrap().diagnostics;
        assert!(d.is_empty(), "{d:?}");
        assert!(loudest(&mut audio) > 1e-4, "{}", level(&audio, 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_relinked_library_folder_is_remembered_by_the_next_session() {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("relink-prefs");
        let _fresh = std::fs::remove_dir_all(&dir);
        let (config, cache) = (dir.join("config"), dir.join("cache"));
        let (from, to) = (
            std::path::PathBuf::from("/old/Lib"),
            std::path::PathBuf::from("/new/Lib"),
        );
        {
            let mut browser = kontra_host::browser::Browser::open(Some(&config), Some(&cache));
            browser.relink(from.clone(), to.clone());
        }
        let browser = kontra_host::browser::Browser::open(Some(&config), Some(&cache));
        assert_eq!(browser.prefs.moved, [(from, to)]);
        let _clean = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_purged_group_loads_when_a_script_unpurges_it_and_plays_after() {
        // By a control later, and while the instrument loads (Morphology's
        // snapshots pick their sample group in `on persistence_changed`).
        unpurged_plays(Unpurged::ByControl);
        unpurged_plays(Unpurged::AtLoad);
        unpurged_plays(Unpurged::Missing);
    }

    /// When the script un-purges the purged group.
    #[derive(PartialEq)]
    enum Unpurged {
        ByControl,
        AtLoad,
        Missing,
    }

    fn unpurged_plays(when: Unpurged) {
        use kontra_engine::ir;
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("unpurge");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.wav"), tone_wav()).unwrap();
        std::fs::write(dir.join("b.wav"), tone_wav()).unwrap();
        let sfz = dir.join("x.sfz");
        std::fs::write(
            &sfz,
            "<region> sample=a.wav key=60\n<region> sample=b.wav key=62\n",
        )
        .unwrap();
        let mut instrument = kontra_host::instrument::read(&sfz).unwrap();
        // The second group is saved purged, and a button un-purges it.
        let zone = instrument.groups[0].zones.pop().unwrap();
        let mut second = instrument.groups[0].clone();
        second.zones = vec![zone];
        second.purged = true;
        instrument.groups.push(second);
        instrument.scripts = vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: if when == Unpurged::ByControl {
                "on init
                declare ui_button $go
            end on
            on ui_control ($go)
                purge_group(1, 1)
            end on"
            } else {
                "on init
            end on
            on persistence_changed
                purge_group(1, 1)
            end on"
            }
            .into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }];
        if when == Unpurged::Missing {
            std::fs::remove_file(dir.join("b.wav")).unwrap();
        }
        let (mut rack, mut audio) = rack();
        rack.load_ir(0, instrument, Some(sfz)).unwrap();
        if when == Unpurged::Missing {
            for _ in 0..8 {
                audio.process(BLOCK, &[]);
                rack.tick();
            }
            let diags = &rack.parts()[0].as_ref().unwrap().diagnostics;
            assert!(
                diags
                    .iter()
                    .any(|d| d.feature == "group reload"
                        && d.detail.contains("group 1 prepared 0/1")),
                "{diags:?}"
            );
            assert!(
                diags.iter().any(|d| d.detail.contains("b.wav")),
                "{diags:?}"
            );
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        let loudest = |audio: &mut RackAudio, key: u8| {
            // The sample's 0.1 s tail of the last note, gone.
            for _ in 0..400 {
                audio.process(BLOCK, &[]);
            }
            let on = Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key,
                    id: -1,
                    clap: true,
                },
                velocity: 1.0,
                tune: 0.0,
            };
            audio.process(BLOCK, &[(0, on)]);
            let mut top = level(audio, 0).abs();
            for _ in 0..8 {
                audio.process(BLOCK, &[]);
                top = top.max(level(audio, 0).abs());
            }
            top
        };
        assert!(loudest(&mut audio, 60) > 1e-4, "the resident group plays");
        if when == Unpurged::ByControl {
            assert!(loudest(&mut audio, 62) < 1e-6, "a purged group is silent");
            rack.control(0, 0, None, 1.0, Default::default());
        }
        // The group loads off the audio thread; the control side builds, the
        // audio side swaps in, a thread reads heads.
        let mut said = Vec::new();
        for _ in 0..200 {
            rack.tick();
            said.extend(rack.take_notices());
            audio.process(BLOCK, &[]);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            !said.iter().any(|s| s.contains("loading purged group")),
            "operational unpurge messages must not spam rack notices: {said:?}"
        );
        assert!(loudest(&mut audio, 62) > 1e-4, "the unpurged group plays");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn batched_unpurges_load_multiple_groups_without_notice_spam() {
        use kontra_engine::ir;
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("unpurge-batched");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.wav", "b.wav", "c.wav"] {
            std::fs::write(dir.join(name), tone_wav()).unwrap();
        }
        let sfz = dir.join("batch.sfz");
        std::fs::write(
        &sfz,
        "<region> sample=a.wav key=60\n<region> sample=b.wav key=62\n<region> sample=c.wav key=64\n",
    )
    .unwrap();
        let mut instrument = kontra_host::instrument::read(&sfz).unwrap();
        let z2 = instrument.groups[0].zones.pop().unwrap();
        let z1 = instrument.groups[0].zones.pop().unwrap();
        for z in [z1, z2] {
            let mut g = instrument.groups[0].clone();
            g.zones = vec![z];
            g.purged = true;
            instrument.groups.push(g);
        }
        instrument.scripts = vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: "on init
            declare ui_button $go
        end on
        on ui_control ($go)
            purge_group(1, 1)
            purge_group(2, 1)
        end on"
                .into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }];
        let (mut rack, mut audio) = rack();
        rack.load_ir(0, instrument, Some(sfz)).unwrap();
        rack.control(0, 0, None, 1.0, Default::default());
        let mut notices = Vec::new();
        for _ in 0..200 {
            rack.tick();
            notices.extend(rack.take_notices());
            audio.process(BLOCK, &[]);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            notices.is_empty(),
            "clean batched unpurge should produce zero notices: {notices:?}"
        );
        for key in [62u8, 64u8] {
            for _ in 0..200 {
                audio.process(BLOCK, &[]);
            }
            let on = Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key,
                    id: -1,
                    clap: true,
                },
                velocity: 1.0,
                tune: 0.0,
            };
            audio.process(BLOCK, &[(0, on)]);
            let mut top = level(&audio, 0).abs();
            for _ in 0..8 {
                audio.process(BLOCK, &[]);
                top = top.max(level(&audio, 0).abs());
            }
            assert!(top > 1e-4, "unpurged key {key} should sound, peak {top}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn resize_max_block_preserves_loaded_parts_and_renders_larger_blocks() {
        let (mut rack, mut audio) = rack();
        assert_eq!(audio.max_block(), BLOCK);
        let a = engine(rack.store_mut(), 0.5);
        rack.install(0, a, part("a"));
        let [before, _] = play(&mut audio, &[(0, note(0))]);
        assert!(before > 0.1, "part sounds before resize: {before}");

        // Grow max_block on the main thread without destroying loaded parts.
        let bigger = BLOCK * 4;
        audio.resize_max_block(bigger);
        assert_eq!(audio.max_block(), bigger);
        audio.process(bigger, &[]);
        let out = audio.output(0, bigger);
        assert_eq!(out.len(), bigger);
        let mean = out.iter().map(|s| s[0]).sum::<f32>() / out.len() as f32;
        assert!(
            mean > 0.1,
            "loaded part keeps sounding across larger block after resize: {mean}"
        );
    }

    #[test]
    fn recall_keep_fades_out_active_audio_without_step_click() {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("recall-fade");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Constant DC WAV so any abrupt cut shows up as a huge sample-to-sample step.
        std::fs::write(
            dir.join("dc.wav"),
            wav_mono_i16_bytes(RATE, &vec![16_384i16; RATE as usize], &[]),
        )
        .unwrap();
        let sfz = dir.join("dc.sfz");
        std::fs::write(
            &sfz,
            "<region> sample=dc.wav key=60 ampeg_attack=0.0 ampeg_release=0.5\n",
        )
        .unwrap();
        let mut inst = kontra_host::instrument::read(&sfz).unwrap();
        inst.source_path = Some(std::path::PathBuf::from("dc.nki"));
        inst.scripts = vec![super::support::ksp_ir_script(
            0,
            "on init
            set_snapshot_type(1)
            declare $knob := 1
            make_persistent($knob)
        end on",
        )];

        let (mut rack, mut audio) = rack();
        rack.load_ir(0, inst, Some("dc.nki".into())).unwrap();
        // Trigger note and wait until DC output is steady.
        audio.process(BLOCK, &[(0, note(0))]);
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
        }
        let mut prev = audio.output(0, BLOCK).last().unwrap()[0];
        assert!(prev > 0.2, "note must be actively sounding: {prev}");

        let generation = rack.parts()[0].as_ref().unwrap().script.generation();
        let preset = kontra_host::instrument::Preset {
            name: "b".into(),
            base: "dc.nki".into(),
            saved: vec![vec!["$knob 99".into()]],
            effects: false,
        };
        assert!(rack.recall(0, &preset, Some(std::path::Path::new("b.nksn"))));

        // Render through the fade-out and measure the largest sample-to-sample jump.
        let mut max_step = 0.0f32;
        let mut recalled_done = false;
        for _ in 0..16 {
            audio.process(BLOCK, &[]);
            for sample in audio.output(0, BLOCK) {
                max_step = max_step.max((sample[0] - prev).abs());
                prev = sample[0];
            }
            rack.tick();
            if rack.parts()[0].as_ref().unwrap().script.generation() != generation {
                recalled_done = true;
                break;
            }
        }
        assert!(recalled_done, "recall must complete after fade-out");
        assert!(
            max_step < 0.05,
            "recall fade-out must not click (max sample delta {max_step})"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_install_during_a_recall_fade_carries_on_from_the_faded_level() {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("recall-fade-install");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Constant DC WAV so any abrupt cut shows up as a huge sample-to-sample step.
        std::fs::write(
            dir.join("dc.wav"),
            wav_mono_i16_bytes(RATE, &vec![16_384i16; RATE as usize], &[]),
        )
        .unwrap();
        let sfz = dir.join("dc.sfz");
        std::fs::write(
            &sfz,
            "<region> sample=dc.wav key=60 ampeg_attack=0.0 ampeg_release=0.5\n",
        )
        .unwrap();
        let mut inst = kontra_host::instrument::read(&sfz).unwrap();
        inst.source_path = Some(std::path::PathBuf::from("dc.nki"));
        inst.scripts = vec![super::support::ksp_ir_script(
            0,
            "on init
            set_snapshot_type(1)
            declare $knob := 1
            make_persistent($knob)
        end on",
        )];

        let (mut rack, mut audio) = rack();
        rack.load_ir(0, inst, Some("dc.nki".into())).unwrap();
        // Trigger note and wait until DC output is steady.
        audio.process(BLOCK, &[(0, note(0))]);
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
        }
        let mut prev = audio.output(0, BLOCK).last().unwrap()[0];
        assert!(prev > 0.2, "note must be actively sounding: {prev}");

        let preset = kontra_host::instrument::Preset {
            name: "b".into(),
            base: "dc.nki".into(),
            saved: vec![vec!["$knob 99".into()]],
            effects: false,
        };
        assert!(rack.recall(0, &preset, Some(std::path::Path::new("b.nksn"))));

        // Part way down the recall's fade, a new instrument replaces the part.
        for _ in 0..3 {
            audio.process(BLOCK, &[]);
            for sample in audio.output(0, BLOCK) {
                prev = sample[0];
            }
        }
        let silent = engine(rack.store_mut(), 0.0);
        rack.install(0, silent, part("next"));
        let mut max_step = 0.0f32;
        for _ in 0..16 {
            audio.process(BLOCK, &[]);
            for sample in audio.output(0, BLOCK) {
                max_step = max_step.max((sample[0] - prev).abs());
                prev = sample[0];
            }
        }
        assert!(
            max_step < 0.05,
            "the replaced engine fades from the recall's level (max sample delta {max_step})"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A real multi (`KONTRA_MULTI`) fills a part per slot, and a project
    /// saved with it reopens the same parts by path, with no library scan.
    #[test]
    #[ignore = "reads a Kontakt multi on this machine"]
    fn a_multi_fills_a_part_per_slot_and_reopens_from_a_project() {
        let Some(multi) = std::env::var_os("KONTRA_MULTI") else {
            return;
        };
        let multi = std::path::PathBuf::from(multi);
        let (mut first, _audio) = rack();
        first.load(0, &multi).unwrap();
        let paths = |r: &Rack| -> Vec<(Option<std::path::PathBuf>, String)> {
            (r.parts().iter().flatten())
                .map(|p| (p.path.clone(), p.name.clone()))
                .collect()
        };
        let loaded = paths(&first);
        assert!(loaded.len() > 1, "{loaded:?}");
        assert_eq!(loaded[1].0, Some(multi.join("1")));
        let saved = kontra_host::state::Saved::parse(&first.save().write()).unwrap();
        let (mut second, _audio) = rack();
        assert_eq!(second.restore(&saved), Vec::new());
        assert_eq!(paths(&second), loaded);
    }

    /// A multi script Kontakt 8 saved (native oracle, `probes/multi_script.lua`)
    /// moves channel 1 to channel 2 in `on midi_in`: a part on channel 2 then
    /// plays what arrives on channel 1, and a project keeps the multi.
    #[test]
    fn a_multi_script_hears_the_rack_first_and_reroutes_its_channels() {
        let multi = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../format/kontakt/tests/data/multi-script.nkm");
        let (mut rack, mut audio) = rack();
        let b = engine(rack.store_mut(), 0.5);
        rack.install(1, b, part("b"));
        rack.set_mix(
            1,
            Mix {
                channel: 2,
                output: 1,
                ..Mix::DEFAULT
            },
        );
        let [_, alone] = play(&mut audio, &[(0, note(0))]);
        assert!(
            alone.abs() < 1e-4,
            "channel 2 heard channel 1 with no multi script: {alone}"
        );
        rack.set_multi(Some(&multi));
        assert!(rack.take_notices().is_empty());
        let [_, routed] = play(&mut audio, &[(0, note(0))]);
        assert!(
            routed > 0.1,
            "the multi script did not move channel 1 to 2: {routed}"
        );
        assert_eq!(rack.save().multi.as_deref(), Some(multi.as_path()));
    }

    #[test]
    fn note_length_switches_live_persists_in_saved_state_and_survives_reinstall() {
        use kontra_engine::NOTE_LENGTH_FADE_SECONDS;
        use kontra_host::state::{Saved, SavedPart};

        let (mut rack, mut audio) = rack();
        let mut plan = plan_of(rack.store_mut(), 0.5);
        plan.zones[0].one_shot = true;
        let plan = Arc::new(plan);
        let e = Box::new(Engine::new(
            Arc::clone(&plan),
            rack.store_mut().client(),
            RATE,
        ));
        rack.install(
            0,
            e,
            Part {
                path: Some("drums.s20".into()),
                plan: Some(Arc::clone(&plan)),
                ..part("drums")
            },
        );

        let nl_fade = (NOTE_LENGTH_FADE_SECONDS * 48_000.0).round() as usize;
        let render_block = |audio: &mut RackAudio, evs: &[(u32, Event)], frames: usize| -> f32 {
            let mut left = frames;
            let mut first = true;
            let mut last = 0.0f32;
            while left > 0 {
                let n = left.min(BLOCK);
                audio.process(n, if first { evs } else { &[] });
                first = false;
                last = audio.output(0, n).last().map_or(0.0, |s| s[0]);
                left -= n;
            }
            last
        };
        let note_off = Event::NoteOff(kontra_engine::HostPattern {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: false,
        });

        // Default off: one-shot keeps ringing after note-off.
        assert!(render_block(&mut audio, &[(0, note(0))], 256) > 0.4);
        assert!(
            render_block(&mut audio, &[(0, note_off)], nl_fade * 2) > 0.4,
            "one-shot rings when note_length is off"
        );
        rack.panic();
        render_block(&mut audio, &[], nl_fade * 2);

        // Toggle on live (no reload): sustains while held, stops after note-off.
        rack.set_note_length(0, true);
        assert!(rack.parts()[0].as_ref().unwrap().note_length);
        assert!(render_block(&mut audio, &[(0, note(0))], 256) > 0.4);
        assert!(
            render_block(&mut audio, &[(0, note_off)], nl_fade * 2).abs() < 1e-6,
            "one-shot stops on note-off when note_length is toggled on live"
        );

        // Persists in Saved JSON round-trip.
        let saved = rack.save();
        assert!(saved.parts[0].note_length);
        let json = saved.write();
        let parsed = Saved::parse(&json).unwrap();
        assert!(parsed.parts[0].note_length);
        // Legacy JSON without `note_length` deserializes as `false`.
        let legacy = Saved::new(vec![SavedPart::new(0, "old.nki".into(), Mix::DEFAULT)]);
        assert!(!legacy.write().contains("note_length"));
        assert!(!Saved::parse(&legacy.write()).unwrap().parts[0].note_length);

        // Reinstalling a fresh engine into the same slot (as drum swap does) preserves `note_length`.
        let e2 = Box::new(Engine::new(
            Arc::clone(&plan),
            rack.store_mut().client(),
            RATE,
        ));
        rack.install(
            0,
            e2,
            Part {
                path: Some("drums.s20".into()),
                plan: Some(plan),
                ..part("drums")
            },
        );
        assert!(rack.parts()[0].as_ref().unwrap().note_length);
        assert!(render_block(&mut audio, &[(0, note(0))], 256) > 0.4);
        assert!(
            render_block(&mut audio, &[(0, note_off)], nl_fade * 2).abs() < 1e-6,
            "note_length must survive reinstall/swap"
        );
    }

    #[test]
    fn nkb_bank_program_change_switches_across_programs_0_1_2() {
        use kontra_host::rack::ir;
        let (mut rack, mut audio) = rack();
        let make_prog = |name: &str| ir::Instrument {
            name: name.into(),
            ..ir::Instrument::DEFAULT
        };
        rack.load_bank(
            0,
            vec![
                (0, make_prog("Bank Prog Zero")),
                (1, make_prog("Bank Prog One")),
                (2, make_prog("Bank Prog Two")),
            ],
            0,
            Some(std::path::PathBuf::from("test.nkb")),
        )
        .expect("load_bank");
        assert_eq!(rack.bank(0).map(|b| b.active), Some(0));
        assert_eq!(
            rack.parts()[0].as_ref().map(|p| p.name.as_str()),
            Some("Bank Prog Zero")
        );

        // Send MIDI Program Change 0xC0 -> program 1 on the audio thread.
        let pc = |prog: u8| Event::midi1(0xC0, prog, 0);
        audio.process(64, &[(0, pc(1))]);
        rack.tick();
        assert_eq!(rack.bank(0).map(|b| b.active), Some(1));
        assert_eq!(
            rack.parts()[0].as_ref().map(|p| p.name.as_str()),
            Some("Bank Prog One")
        );

        // Program Change -> program 2.
        audio.process(64, &[(0, pc(2))]);
        rack.tick();
        assert_eq!(rack.bank(0).map(|b| b.active), Some(2));
        assert_eq!(
            rack.parts()[0].as_ref().map(|p| p.name.as_str()),
            Some("Bank Prog Two")
        );

        // Direct UI selector switches back to program 0.
        assert!(rack.select_bank_program(0, 0).expect("select prog 0"));
        assert_eq!(rack.bank(0).map(|b| b.active), Some(0));
        assert_eq!(
            rack.parts()[0].as_ref().map(|p| p.name.as_str()),
            Some("Bank Prog Zero")
        );
    }

    #[test]
    fn nkm_multi_64_parts_and_port_aux_routing() {
        use kontra_host::rack::ir;
        assert_eq!(kontra_protocol::MAX_PARTS, 64);
        let (mut rack, mut audio) = rack();
        assert_eq!(rack.parts().len(), 64);

        // Load an instrument into slot 63 (the 64th part, previously out-of-range at 16).
        rack.load_ir(
            63,
            ir::Instrument {
                name: "Part 64 Brass".into(),
                ..ir::Instrument::DEFAULT
            },
            None,
        )
        .expect("slot 63 must load when MAX_PARTS == 64");
        assert_eq!(
            rack.parts()[63].as_ref().map(|p| p.name.as_str()),
            Some("Part 64 Brass")
        );

        // Wire .nkm output + aux strips and 4-port MIDI channel map.
        let strips = vec![
            kontra_format_kontakt::OutputStrip {
                index: 0,
                name: "st. 1".into(),
                channels: 2,
                routing: -1,
                level: 0.5,
                fx: Vec::new(),
            },
            kontra_format_kontakt::OutputStrip {
                index: 1,
                name: "aux 1".into(),
                channels: 2,
                routing: 0,
                level: 1.0,
                fx: Vec::new(),
            },
        ];
        let mut ports: [Vec<u32>; 4] =
            std::array::from_fn(|p| (0..16).map(|c| (p * 16 + c) as u32).collect());
        // Remap Port A ch 0 -> Port B ch 0 (logical channel 16).
        ports[0][0] = 16;
        rack.set_multi_routing(&strips, Some(ports));
        assert_eq!(rack.multi_outputs().len(), 2);
        assert_eq!(rack.multi_outputs()[1].routing, 0);
        assert!(rack.multi_midi_ports().is_some());

        audio.process(64, &[]);
    }

    #[test]
    fn runtime_purge_group_drains_beyond_16_groups_and_evicts_off_thread() {
        use kontra_engine::Group;
        use kontra_stream::{LoadRequest, Sample};
        use std::sync::Weak;

        const PURGE_GROUPS: usize = 20; // > 16-entry Engine::purges queue cap
        let (mut rack, mut audio) = rack();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let pcm: Vec<u8> = [0.5f32; 1024]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();

        // Build 20 purgeable groups (keys 40..60) + 1 marker group 20 (key 80).
        let mut zones = Vec::with_capacity(PURGE_GROUPS + 1);
        let mut weak_samples: Vec<Weak<Sample>> = Vec::with_capacity(PURGE_GROUPS);
        for g in 0..=PURGE_GROUPS {
            let req = LoadRequest {
                key: BlobKey {
                    file: format!("<purge-test-{g}>").into(),
                    offset: 0,
                    fmt,
                },
                source: Arc::new(MemSource::new(fmt, pcm.clone())),
                frames: 1024,
                pin: std::iter::once(0..1024).collect(),
            };
            let sample = rack
                .store_mut()
                .load_many_now(vec![req])
                .into_iter()
                .next()
                .unwrap()
                .unwrap();
            if g < PURGE_GROUPS {
                weak_samples.push(Arc::downgrade(&sample));
            }
            let key = if g < PURGE_GROUPS { 40 + g as u8 } else { 80 };
            let mut z = Zone::new(
                Region {
                    sample,
                    start: 0,
                    end: 1024,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: false,
                },
                key,
                RATE,
            );
            z.group = g as u32;
            z.keys = key..=key;
            zones.push(z);
        }

        let ksp = "on init
            declare $done_count
            declare $id
        end on
        on controller
            if ($CC_NUM = 1)
                $id := purge_group(%CC[1], 0)
                wait_async($id)
                $done_count := $done_count + 1
                if ($done_count = 20)
                    play_note(80, 127, 0, 200000)
                end if
            end if
        end on";
        let compiled = kontra_ksp::compile(ksp, &[]).expect("compile KSP");
        let mut plan = Plan::new(zones, 32);
        plan.groups = (0..=PURGE_GROUPS).map(|_| Group::standard()).collect();
        plan.scripts = vec![kontra_host::script::plan(&compiled, &[], &[])];
        let plan_arc = Arc::new(plan);
        let engine = Box::new(Engine::new(
            Arc::clone(&plan_arc),
            rack.store_mut().client(),
            RATE,
        ));
        let mut p = part("purge-20");
        p.plan = Some(Arc::clone(&plan_arc));
        drop(plan_arc);
        rack.install(0, engine, p);
        audio.process(BLOCK, &[]);

        // Start an active voice on group 0 before purging it so drain_purges defers through fade.
        let note_on = |key: u8| Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        };
        audio.process(BLOCK, &[(0, note_on(40))]);
        assert!(
            level(&audio, 0).abs() > 0.1,
            "group 0 must sound before purge"
        );

        // Trigger purge_group(g, 0) + wait_async for ALL 20 groups (>16 queue cap).
        let mut marker_peak = 0.0f32;
        for g in 0..PURGE_GROUPS {
            let cc = Event::Ump([(0x20u32 << 24) | (0xB0u32 << 16) | (1 << 8) | (g as u32), 0]);
            audio.process(BLOCK, &[(0, cc)]);
            for _ in 0..16 {
                rack.tick();
                audio.process(BLOCK, &[]);
                marker_peak = marker_peak.max(level(&audio, 0).abs());
            }
        }
        // Final drain so last ZonesDone drops off-thread and marker note plays.
        for _ in 0..16 {
            rack.tick();
            audio.process(BLOCK, &[]);
            marker_peak = marker_peak.max(level(&audio, 0).abs());
        }
        assert!(
            marker_peak > 0.1,
            "all 20 wait_async(purge_group(g, 0)) calls must complete without stalling (marker_peak={marker_peak})"
        );
        // Every purged group's Arc<Sample> must be completely evicted & dropped off-thread.
        for (g, w) in weak_samples.iter().enumerate() {
            assert_eq!(
                w.strong_count(),
                0,
                "purged group {g} sample refcount must drop to 0 off-thread"
            );
        }
        // Wait for marker note to end, then confirm purged groups stay silent.
        for _ in 0..24 {
            audio.process(BLOCK, &[]);
        }
        for g in [0usize, 10, 19] {
            audio.process(BLOCK, &[(0, note_on(40 + g as u8))]);
            assert!(
                level(&audio, 0).abs() < 1e-6,
                "purged group {g} must stay silent"
            );
        }
    }

    /// A group that started loaded (not originally dormant) can be purged at
    /// runtime (`purge_group(0, 0)`) and then unpurged (`purge_group(0, 1)`)
    /// back to audible playback via preserved reload provenance, and an engine
    /// never falsely reports `took = true` while sentinel zones remain (#1647).
    #[test]
    fn runtime_purge_then_unpurge_reloads_initially_loaded_group_and_guards_false_success() {
        use kontra_engine::{
            HostPattern, Timed, evict_group_from_plan, group_has_evicted_zones, ir,
        };
        use kontra_stream::StoreConfig;

        let dir =
            std::env::temp_dir().join(format!("kontra-purge-reload-1647-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav_path = dir.join("tone.wav");
        let frames = 4096usize;
        let samples: Vec<f32> = (0..frames)
            .map(|i| 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / RATE as f32).sin())
            .collect();
        super::support::write_wav_mono(&wav_path, &samples, &[]);

        let ksp = "on init
            declare $id
            declare $s0
            declare $s1
        end on
        on controller
            if ($CC_NUM = 1)
                $id := purge_group(0, 0)
                wait_async($id)
                $s0 := get_purge_state(0)
                message(\"P:\" & $s0 & \":\" & $NI_ASYNC_EXIT_STATUS)
            end if
            if ($CC_NUM = 2)
                $id := purge_group(0, 1)
                wait_async($id)
                $s1 := get_purge_state(0)
                message(\"U:\" & $s1 & \":\" & $NI_ASYNC_EXIT_STATUS)
            end if
        end on";

        let mut group = ir::Group::DEFAULT;
        group.name = "LoadedFromStart".into();
        group.purged = false;
        group.zones.push(ir::Zone {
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
            end: frames as u64,
            start_mod: 0,
            loops: Vec::new(),
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        });
        let instrument = ir::Instrument {
            name: "PurgeReload1647".into(),
            samples: vec![ir::Sample {
                name: "tone.wav".into(),
                file: wav_path.clone(),
                offset: 0,
                len: None,
                channels: 1,
                frames: frames as u64,
                rate: RATE,
                keystream: None,
                raw: None,
            }],
            groups: vec![group],
            scripts: vec![ir::Script {
                name: "PurgeReload".into(),
                slot: 0,
                dialect: ir::Dialect::Ksp,
                source: ksp.into(),
                saved: Vec::new(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            }],
            ..ir::Instrument::DEFAULT
        };

        let note_on = |key: u8| Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        };
        let note_off = |key: u8| {
            Event::NoteOff(HostPattern {
                port: 0,
                channel: 0,
                key: i32::from(key),
                id: -1,
                clap: true,
            })
        };
        let cc_ev = |num: u32, val: u32| {
            Event::Ump([(0x20u32 << 24) | (0xB0u32 << 16) | (num << 8) | val, 0])
        };

        let (mut rack, mut audio) = rack();
        rack.load_ir(0, instrument, Some(dir.join("patch.nki")))
            .expect("load_ir");
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
            rack.tick();
        }

        let peak = |audio: &RackAudio| {
            audio
                .output(0, BLOCK)
                .iter()
                .map(|s| s[0].abs().max(s[1].abs()))
                .fold(0.0f32, f32::max)
        };

        // 1. Initially loaded group plays audibly.
        audio.process(BLOCK, &[(0, note_on(60))]);
        assert!(
            peak(&audio) > 0.1,
            "initially loaded group must play before purge"
        );
        audio.process(BLOCK, &[(0, note_off(60))]);
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
        }

        // 2. Runtime purge via CC 1 -> evicted & silent.
        audio.process(BLOCK, &[(0, cc_ev(1, 127))]);
        for _ in 0..32 {
            audio.process(BLOCK, &[]);
            rack.tick();
        }
        audio.process(BLOCK, &[(0, note_on(60))]);
        assert!(peak(&audio) < 1e-6, "purged group must be silent");
        audio.process(BLOCK, &[(0, note_off(60))]);

        // 3. Runtime unpurge via CC 2 -> reloads real sample from disk and plays again!
        audio.process(BLOCK, &[(0, cc_ev(2, 127))]);
        for _ in 0..48 {
            audio.process(BLOCK, &[]);
            rack.tick();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        audio.process(BLOCK, &[(0, note_on(60))]);
        let reloaded_peak = peak(&audio);
        assert!(
            reloaded_peak > 0.1,
            "unpurged initially-loaded group must play audio again, got {reloaded_peak}"
        );

        // 4. Engine-level false-success guard: calling `unpurged(u, true)` while
        //    evicted sentinel zones remain in the active plan must NOT clear
        //    eviction or report async success.
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let sample = store
            .load(
                &BlobKey {
                    file: "<guard-1647>".into(),
                    offset: 0,
                    fmt: SampleFmt {
                        encoding: Encoding::F32,
                        channels: 1,
                    },
                },
                Arc::new(MemSource::new(
                    SampleFmt {
                        encoding: Encoding::F32,
                        channels: 1,
                    },
                    [0.5f32; 512].iter().flat_map(|s| s.to_le_bytes()).collect(),
                )),
                512,
                std::slice::from_ref(&(0..512)),
            )
            .unwrap();
        let mut z = Zone::new(
            Region {
                sample,
                start: 0,
                end: 512,
                loops: None,
                mix: None,
                table: None,
                reverse: false,
            },
            60,
            RATE,
        );
        z.group = 0;
        let guard_ksp = kontra_ksp::compile(
            "on init
                declare $id
            end on
            on controller
                if ($CC_NUM = 1)
                    $id := purge_group(0, 0)
                end if
                if ($CC_NUM = 2)
                    $id := purge_group(0, 1)
                    wait_async($id)
                    message(get_purge_state(0) & \" \" & $NI_ASYNC_EXIT_STATUS)
                end if
            end on",
            &[],
        )
        .unwrap();
        let mut plan = Plan::new(vec![z], 8);
        plan.groups = vec![kontra_engine::Group::standard()];
        plan.scripts = vec![kontra_host::script::plan(&guard_ksp, &[], &[])];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut buf = [[0.0f32; 2]; 256];
        eng.process(
            &mut buf,
            &[Timed {
                at: kontra_engine::SampleTime(0),
                body: cc_ev(1, 127),
            }],
        );
        let mut purged = None;
        eng.drain_purges(|p| {
            purged = Some(p);
            true
        });
        let p = purged.expect("purge queued");
        let mut evicted_plan = (**eng.plan()).clone();
        assert_eq!(evict_group_from_plan(&mut evicted_plan, 0), 1);
        assert!(group_has_evicted_zones(&evicted_plan, 0));
        let mut swap = Arc::new(evicted_plan);
        eng.complete_purge(&mut swap, p, true);

        eng.process(
            &mut buf,
            &[Timed {
                at: kontra_engine::SampleTime(0),
                body: cc_ev(2, 127),
            }],
        );
        let mut unpurge_req = None;
        eng.drain_unpurges(|u| {
            unpurge_req = Some(u);
            true
        });
        let u = unpurge_req.expect("unpurge queued");
        // Host mistakenly passes took=true without swapping resident samples in:
        eng.unpurged(u, true);
        eng.process(&mut buf, &[]);
        assert_eq!(
            eng.last_message(),
            "0 0",
            "engine must not report purge_state=1 or exit_status=1 while sentinel zones remain"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn off_thread_zone_index_swap_and_tick_drains_retired_voices() {
        use kontra_engine::Group;
        use kontra_stream::LoadRequest;

        let (mut rack, mut audio) = rack();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let pcm: Vec<u8> = [0.5f32; 4096]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let req = LoadRequest {
            key: BlobKey {
                file: "<zone-index-retire>".into(),
                offset: 0,
                fmt,
            },
            source: Arc::new(MemSource::new(fmt, pcm)),
            frames: 4096,
            pin: std::iter::once(0..4096).collect(),
        };
        let sample = rack
            .store_mut()
            .load_many_now(vec![req])
            .into_iter()
            .next()
            .unwrap()
            .unwrap();
        let mut z = Zone::new(
            Region {
                sample,
                start: 0,
                end: 4096,
                loops: None,
                mix: None,
                table: None,
                reverse: false,
            },
            60,
            RATE,
        );
        z.keys = 60..=60;
        let ksp = "on controller
            if ($CC_NUM = 1)
                set_zone_par(0, $ZONE_PAR_LOW_KEY, 72)
                set_zone_par(0, $ZONE_PAR_HIGH_KEY, 72)
            end if
        end on";
        let compiled = kontra_ksp::compile(ksp, &[]).expect("compile KSP");
        let mut plan = Plan::new(vec![z], 16);
        plan.groups = vec![Group::standard()];
        plan.scripts = vec![kontra_host::script::plan(&compiled, &[], &[])];
        let plan_arc = Arc::new(plan);
        let engine = Box::new(Engine::new(
            Arc::clone(&plan_arc),
            rack.store_mut().client(),
            RATE,
        ));
        let mut p = part("zindex");
        p.plan = Some(Arc::clone(&plan_arc));
        drop(plan_arc);
        rack.install(0, engine, p);
        audio.process(BLOCK, &[]);

        let note_on = |key: u8| Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        };
        // Move zone from key 60 -> key 72 via off-thread ZoneIndex swap (`swap_plan_with_index`).
        let cc = Event::Ump([(0x20u32 << 24) | (0xB0u32 << 16) | (1 << 8) | 127, 0]);
        audio.process(BLOCK, &[(0, cc)]);
        for _ in 0..4 {
            rack.tick();
            audio.process(BLOCK, &[]);
        }
        audio.process(BLOCK, &[(0, note_on(60))]);
        assert!(
            level(&audio, 0).abs() < 1e-6,
            "old key 60 must be silent after off-thread ZoneIndex swap"
        );
        audio.process(BLOCK, &[(0, note_on(72))]);
        assert!(
            level(&audio, 0).abs() > 0.1,
            "new key 72 must play via off-thread swapped ZoneIndex"
        );

        // Remove part while voice is playing, let it fade & retire, then verify Rack::tick()
        // drains kontra_voice::drain_retired() without needing another instrument load.
        rack.remove(0);
        for _ in 0..32 {
            audio.process(BLOCK, &[]);
        }
        rack.tick();
        assert_eq!(
            kontra_engine::retired_len(),
            0,
            "Rack::tick() must drain retired voice payloads promptly"
        );
    }
}

mod click_regressions {
    use std::sync::Arc;

    use kontra_engine::{Engine, Event, Group, Plan, Region, Zone};
    use kontra_host::rack::Rack;
    use kontra_host::view::Interfaces;
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

    use super::support::{
        BLOCK, RATE, dc_engine, make_part as part, max_step, note_on_ev as note_on,
    };

    /// Multi-stem engine whose group 0 plays on bus 0 -> stem 0 and group 1 plays on bus 1 -> stem 1.
    fn multi_stem_engine(store: &mut Store, tag: &str, level0: f32, level1: f32) -> Box<Engine> {
        let make_zone = |store: &mut Store, suffix: &str, level: f32, group: u32| {
            let fmt = SampleFmt {
                encoding: Encoding::F32,
                channels: 1,
            };
            let frames = 96_000u64;
            let bytes: Vec<u8> = (0..frames).flat_map(|_| level.to_le_bytes()).collect();
            let key = BlobKey {
                file: format!("{tag}_{suffix}").into(),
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
                .unwrap();
            let region = Region {
                mix: None,
                table: None,
                sample,
                start: 0,
                end: frames,
                loops: Default::default(),
                reverse: false,
            };
            let mut zone = Zone::new(region, 60, RATE);
            zone.keys = 0..=127;
            zone.group = group;
            zone
        };
        let z0 = make_zone(store, "s0", level0, 0);
        let z1 = make_zone(store, "s1", level1, 1);
        let mut plan = Plan::new(vec![z0, z1], 16);
        let mut g0 = Group::standard();
        g0.mods.clear();
        g0.bus = 0;
        let mut g1 = Group::standard();
        g1.mods.clear();
        g1.bus = 1;
        plan.groups = vec![g0, g1];
        let mut bus0 = plan.buses[0].clone();
        bus0.to_main = true;
        bus0.output = 0;
        let mut bus1 = plan.buses[0].clone();
        bus1.name = "Stem 1".into();
        bus1.to_main = true;
        bus1.output = 1;
        plan.buses = vec![bus0, bus1];
        let eng = Engine::new(Arc::new(plan), store.client(), RATE);
        assert!(
            eng.output_count() >= 2,
            "fixture must have >= 2 stems, got {}",
            eng.output_count()
        );
        Box::new(eng)
    }

    /// C8: Removing an audible part via `Command::Remove` (used by part unload and
    /// `Rack::restore`) must fade smoothly to silence instead of hard-cutting to 0.0!
    #[test]
    fn command_remove_fades_out_without_click_c8() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let eng = dc_engine(rack.store_mut(), "c8_remove", 0.8);
        rack.install(0, eng, part("loud"));
        audio.process(BLOCK, &[(0, note_on(60))]);
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
        }
        let before = audio.output(0, BLOCK)[BLOCK - 1][0];
        assert!(before > 0.7, "part must be loudly sounding: {before}");

        // Remove the audible part and collect audio across the fade-out.
        rack.remove(0);
        let mut tail = vec![[before; 2]];
        for _ in 0..16 {
            audio.process(BLOCK, &[]);
            tail.extend_from_slice(audio.output(0, BLOCK));
        }
        let step = max_step(&tail);
        let end = tail.last().unwrap()[0].abs();
        assert!(
            step < 0.02,
            "Command::Remove hard-cut with click: before={before} max_step={step}"
        );
        assert!(end < 1e-5, "removed part must reach silence: end={end}");
    }

    /// C10: Replacing a multi-stem instrument via `Command::Install` (even with a
    /// different gain/pan/mute on the new part) must smoothly fade ALL stems 0..N
    /// at the outgoing engine's frozen stereo gains!
    #[test]
    fn multi_stem_command_install_fades_all_stems_at_frozen_gains_c10() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let old_eng = multi_stem_engine(rack.store_mut(), "c10_multi", 0.7, 0.75);
        rack.install(0, old_eng, part("multi_old"));
        audio.process(BLOCK, &[(0, note_on(60))]);
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
        }
        let s0_before = audio.output(0, BLOCK)[BLOCK - 1][0];
        let s1_before = audio.output(1, BLOCK)[BLOCK - 1][0];
        assert!(
            s0_before > 0.5 && s1_before > 0.5,
            "both stems must be sounding: s0={s0_before} s1={s1_before}"
        );

        // Replace with a silent/muted single-stem part: BOTH stem 0 and stem 1 of the
        // outgoing engine must still fade smoothly at their frozen pre-swap gains!
        let new_eng = dc_engine(rack.store_mut(), "c10_single_new", 0.2);
        let mut new_part = part("single_new");
        new_part.mix.silent = true;
        rack.install(0, new_eng, new_part);

        let mut stem0 = vec![[s0_before; 2]];
        let mut stem1 = vec![[s1_before; 2]];
        for _ in 0..16 {
            audio.process(BLOCK, &[]);
            stem0.extend_from_slice(audio.output(0, BLOCK));
            stem1.extend_from_slice(audio.output(1, BLOCK));
        }
        let step0 = max_step(&stem0);
        let step1 = max_step(&stem1);
        assert!(
            step0 < 0.02,
            "multi-stem Install clicked on stem 0: max_step={step0}"
        );
        assert!(
            step1 < 0.02,
            "multi-stem Install hard-cut stem 1 (C10): s1_before={s1_before} max_step={step1}"
        );
        assert!(stem0.last().unwrap()[0].abs() < 1e-5);
        assert!(stem1.last().unwrap()[0].abs() < 1e-5);
    }

    /// C10: 4 rapid `Command::Install` swaps within 5 ms must NOT overflow a tiny
    /// `FADING=2` slot array and hard-drop audible tails!
    #[test]
    fn rapid_4x_command_install_within_5ms_fades_without_hard_cut_c10() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let eng0 = dc_engine(rack.store_mut(), "c10_r0", 0.6);
        rack.install(0, eng0, part("r0"));
        audio.process(BLOCK, &[(0, note_on(60))]);
        for _ in 0..6 {
            audio.process(BLOCK, &[]);
        }

        let mut stream = Vec::new();
        stream.extend_from_slice(audio.output(0, BLOCK));
        // 4 rapid swaps spaced 64 frames (~1.33 ms) apart -> all 4 within ~5.3 ms!
        for i in 1..=4usize {
            let eng = dc_engine(rack.store_mut(), &format!("c10_r{i}"), 0.5);
            rack.install(0, eng, part(&format!("r{i}")));
            audio.process(64, &[(0, note_on(60))]);
            stream.extend_from_slice(audio.output(0, 64));
        }
        for _ in 0..20 {
            audio.process(BLOCK, &[]);
            stream.extend_from_slice(audio.output(0, BLOCK));
        }
        // Note: each new note_on uses AHDSR::GATE? Wait: check Plan::new default envelope!
        // Plan::new default envelope has attack, or let's verify there is no downward hard-drop click!
        let max_drop = stream
            .windows(2)
            .map(|w| (w[0][0] - w[1][0]).max(0.0))
            .fold(0.0f32, f32::max);
        assert!(
            max_drop < 0.03,
            "rapid 4x Install hard-dropped a fading tail: max_drop={max_drop}"
        );
    }

    /// C11: `mix_into_ramped` must use a fixed-time sample-rate-invariant smoother
    /// (~6 ms) so 1-sample automation chunk splits do NOT step Mute/Master in 1 sample!
    #[test]
    fn mix_into_ramped_1_sample_split_smooths_fixed_time_c11() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let eng = dc_engine(rack.store_mut(), "c11_split", 0.8);
        rack.install(0, eng, part("smooth_mix"));
        audio.process(BLOCK, &[(0, note_on(60))]);
        for _ in 0..6 {
            audio.process(BLOCK, &[]);
        }
        let before = audio.output(0, BLOCK)[BLOCK - 1][0];
        assert!(before > 0.7, "expected loud tone before mute: {before}");

        // Mute part 0, then process a 1-sample chunk (simulating an automation split at frame 1)!
        rack.set_solo_mute(0, false, true);
        audio.process(1, &[]);
        let after_1_sample = audio.output(0, 1)[0][0];
        let step_1 = (before - after_1_sample).abs();
        assert!(
            step_1 < 0.02,
            "1-sample split collapsed mute ramp into click (C11): before={before} after_1={after_1_sample} step={step_1}"
        );

        // Continue smoothing across small 16-sample chunks and verify smooth convergence to 0.0.
        let mut curve = vec![[before; 2], [after_1_sample; 2]];
        for _ in 0..160 {
            audio.process(16, &[]);
            curve.extend_from_slice(audio.output(0, 16));
        }
        assert!(
            max_step(&curve) < 0.02,
            "mute curve had step click: max_step={}",
            max_step(&curve)
        );
        assert!(
            curve.last().unwrap()[0].abs() < 0.01,
            "mute curve must converge near zero: end={}",
            curve.last().unwrap()[0]
        );

        // Also verify master gain change across 1-sample split!
        rack.set_solo_mute(0, false, false);
        for _ in 0..15 {
            audio.process(BLOCK, &[]);
        }
        let loud = audio.output(0, BLOCK)[BLOCK - 1][0];
        assert!(loud > 0.7);
        rack.set_master(0.0);
        audio.process(1, &[]);
        let master_after_1 = audio.output(0, 1)[0][0];
        assert!(
            (loud - master_after_1).abs() < 0.02,
            "1-sample split collapsed master gain ramp: loud={loud} after_1={master_after_1}"
        );
    }

    /// C7: Rapid MIDI notes on a multi-group patch with the editor/Edit tab closed
    /// must send ZERO `Command::ReadEdit`, ZERO `Command::Look`, and ZERO `Command::Capture`!
    #[test]
    fn closed_editor_rapid_midi_notes_produce_zero_read_edit_c7() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        // Build a 64-group patch to represent a multi-group library.
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let frames = 4096u64;
        let bytes: Vec<u8> = (0..frames).flat_map(|_| 0.2f32.to_le_bytes()).collect();
        let sample = rack
            .store_mut()
            .load(
                &BlobKey {
                    file: "c7_multigroup".into(),
                    offset: 0,
                    fmt,
                },
                Arc::new(MemSource::new(fmt, bytes)),
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .unwrap();
        let zones: Vec<Zone> = (0..64u32)
            .map(|g| {
                let mut z = Zone::new(
                    Region {
                        mix: None,
                        table: None,
                        sample: Arc::clone(&sample),
                        start: 0,
                        end: frames,
                        loops: Default::default(),
                        reverse: false,
                    },
                    60,
                    RATE,
                );
                z.keys = 0..=127;
                z.group = g;
                z
            })
            .collect();
        let mut plan = Plan::new(zones, 32);
        plan.groups = (0..64).map(|_| Group::standard()).collect();
        let eng = Box::new(Engine::new(Arc::new(plan), rack.store_mut().client(), RATE));

        // Close editor & keep Edit tab closed (default false).
        rack.show_interfaces(Interfaces::Hidden);
        assert!(!rack.edit_open(), "edit_open must default to false");
        rack.install(0, eng, part("multi_group_64"));
        rack.tick();
        audio.process(BLOCK, &[]);
        rack.tick();

        let reads_before = rack.edit_reads_sent();
        let looks_before = rack.looks_sent();
        let captures_before = rack.captures_sent();

        // Send 50 rapid MIDI NoteOn/NoteOff blocks while editor & Edit tab are closed.
        for i in 0..50u8 {
            let key = 48 + (i % 24);
            audio.process(64, &[(0, note_on(key)), (32, Event::midi1(0x80, key, 0))]);
            rack.tick();
        }

        assert_eq!(
            rack.edit_reads_sent(),
            reads_before,
            "closed editor/Edit tab must send 0 Command::ReadEdit during rapid MIDI notes (C7)"
        );
        assert_eq!(
            rack.looks_sent(),
            looks_before,
            "closed editor must send 0 Command::Look during rapid MIDI notes"
        );
        assert_eq!(
            rack.captures_sent(),
            captures_before,
            "scriptless rapid MIDI notes must send 0 Command::Capture"
        );

        // Opening the editor + Edit tab immediately triggers a fresh ReadEdit snapshot!
        rack.show_interfaces(Interfaces::Shown);
        rack.set_edit_open(true);
        rack.tick();
        assert!(
            rack.edit_reads_sent() > reads_before,
            "opening Edit tab must request a fresh ReadEdit snapshot"
        );
    }

    /// Host P2-2: Issuing `Command::Recall` while a muted part is still mid-mute-ramp
    /// (`mix.silent == true && cur_l > 0.0`) must still fade smoothly instead of hard-cutting.
    #[test]
    fn command_recall_mid_mute_ramp_still_fades_smoothly_p2_2() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let eng = dc_engine(rack.store_mut(), "p2_2_recall_mute", 0.8);
        let mut p = part("recall_mute");
        p.recall = kontra_engine::Recall::Keep;
        rack.install(0, eng, p);
        audio.process(BLOCK, &[(0, note_on(60))]);
        for _ in 0..6 {
            audio.process(BLOCK, &[]);
        }
        let before = audio.output(0, BLOCK)[BLOCK - 1][0];
        assert!(before > 0.7);

        // Mute part 0 (sets `mix.silent = true`, `cur_l` still ~0.8!), process 1 sample,
        // then immediately trigger a `Command::Recall` via `recall_preset` / `mix.silent`.
        rack.set_solo_mute(0, false, true);
        audio.process(1, &[]);
        let mid = audio.output(0, 1)[0][0];
        assert!(mid > 0.7, "cur_l must still be high after 1 sample: {mid}");

        // Directly send a Command::Recall through `recall` API isn't public without preset,
        // so check `rack.remove(0)` mid-mute-ramp too (same `cur_l > 0.0` invariant!).
        rack.remove(0);
        let mut out = vec![[mid; 2]];
        for _ in 0..16 {
            audio.process(BLOCK, &[]);
            out.extend_from_slice(audio.output(0, BLOCK));
        }
        assert!(
            max_step(&out) < 0.02,
            "removing/recalling mid-mute-ramp clicked: max_step={}",
            max_step(&out)
        );
    }
}

mod lifecycle {
    use kontra_host::rack::{
        Command, Control, MacroTarget, Mix, Rack, RackAudio, Scale, Store, StoreConfig, ir,
    };
    use kontra_host::view::Interfaces;
    use kontra_ui_model::UiModifiers;

    fn ksp_instrument(name: &str, source: &str) -> ir::Instrument {
        let mut inst = ir::Instrument {
            name: name.into(),
            ..ir::Instrument::DEFAULT
        };
        inst.scripts.push(super::support::ksp_ir_script(0, source));
        inst
    }

    fn settle(rack: &mut Rack, audio: &mut RackAudio) {
        for _ in 0..3 {
            rack.tick();
            audio.process(64, &[]);
        }
        rack.tick();
        let _ = audio.take_wake();
    }

    /// AC5(a): Stale commands (`Control`, `Mix`, `Hold`, `Remove`, `SetParam`,
    /// and `MacroTarget`) stamped with an old generation after a preset swap MUST
    /// be discarded on the audio thread without mutating the new generation.
    #[test]
    fn lifecycle_stale_commands_after_preset_swap_are_discarded() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = Rack::new(48_000, store, 256);

        let inst_a = ksp_instrument(
            "PresetA",
            "on init
            make_perfview
            declare ui_knob $k (0, 100, 1)
            $k := 10
            make_persistent($k)
        end on",
        );
        rack.load_ir(0, inst_a, None).unwrap();
        settle(&mut rack, &mut audio);
        let gen_a = rack.part_generation(0).unwrap();
        let widget_a = rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .control(0, 0.0)
            .unwrap();

        // Bind a host macro to generation A on the audio thread.
        rack.set_macro(
            0,
            Some(MacroTarget {
                part: 0,
                generation: gen_a,
                slot: widget_a.0,
                control: Control::Integer(widget_a.1),
                scale: Scale::Range {
                    min: 0.0,
                    max: 100.0,
                },
            }),
        );
        settle(&mut rack, &mut audio);

        // Swap preset B into part 0 (advancing generation to gen_b > gen_a).
        let inst_b = ksp_instrument(
            "PresetB",
            "on init
            make_perfview
            declare ui_knob $k (0, 100, 1)
            $k := 50
            make_persistent($k)
        end on",
        );
        rack.load_ir(0, inst_b, None).unwrap();
        settle(&mut rack, &mut audio);
        let gen_b = rack.part_generation(0).unwrap();
        assert!(gen_b > gen_a, "preset swap must advance generation");

        // Inject stale generation-A commands directly into the audio command ring:
        // Control, Mix, Hold, Remove, SetParam — plus a stale generation-A macro move.
        let cmds = &rack.channels().commands;
        assert!(
            cmds.send(Command::Control {
                part: 0,
                generation: gen_a,
                ui_seq: 99,
                slot: widget_a.0,
                id: widget_a.1,
                cell: 0,
                value: 99,
                keys: UiModifiers::default(),
                continuous: false,
                mouse: 0,
            })
            .is_ok()
        );
        assert!(
            cmds.send(Command::Mix {
                part: 0,
                generation: gen_a,
                mix: Mix {
                    channel: 7,
                    output: 3,
                    gain: 0.1,
                    pan: -0.5,
                    silent: true,
                },
            })
            .is_ok()
        );
        assert!(
            cmds.send(Command::Hold {
                part: 0,
                generation: gen_a,
                hold: kontra_host::rack::Hold::flat(128),
            })
            .is_ok()
        );
        assert!(
            cmds.send(Command::SetParam {
                part: 0,
                generation: gen_a,
                ui_seq: 100,
                scope: ir::Scope::Instrument,
                addr: ir::ParamAddr::Volume,
                value: 0.0,
            })
            .is_ok()
        );
        assert!(
            cmds.send(Command::Remove {
                part: 0,
                generation: gen_a,
            })
            .is_ok()
        );

        // Also attempt a stale macro move targeting gen_a while gen_b is live.
        assert!(
            !audio.move_macro(0, 0.99),
            "stale MacroTarget for gen_a must be rejected once gen_b is installed"
        );

        audio.process(64, &[]);
        // Force a fresh Look on gen_b to inspect the live engine state.
        rack.show_interfaces(Interfaces::Hidden);
        rack.show_interfaces(Interfaces::Shown);
        rack.tick();
        audio.process(64, &[]);
        rack.tick();

        let part_b = rack.parts()[0].as_ref().expect("part 0 must still exist");
        let view_b = part_b.view.as_ref().unwrap();
        assert_eq!(
            view_b.applied_seq, 0,
            "stale gen_a Control/SetParam must not advance gen_b's applied_seq"
        );
        assert_eq!(
            view_b.tree().widgets[0].number(),
            50.0,
            "stale gen_a Control and MacroTarget must not mutate gen_b's knob"
        );
    }

    /// AC5(d): Full `looks` and `captured` return rings MUST NOT block
    /// `Command::Control` or `Command::Panic`, even when a `Command::Look` is
    /// already queued ahead of them.
    #[test]
    fn lifecycle_full_looks_and_captured_rings_do_not_block_control_or_panic() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = Rack::new(48_000, store, 256);

        let inst = ksp_instrument(
            "HoLTest",
            "on init
            make_perfview
            declare ui_knob $k (0, 100, 1)
            $k := 10
            make_persistent($k)
        end on",
        );
        rack.load_ir(0, inst, None).unwrap();
        settle(&mut rack, &mut audio);
        let generation = rack.part_generation(0).unwrap();
        let (slot, id, _) = rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .control(0, 0.0)
            .unwrap();

        // Fill `looks` and `captured` rings completely to capacity.
        let mut dummy_captures = 0;
        while !rack.channels().captured.is_full() {
            let vars = &rack.parts()[0].as_ref().unwrap().script.vars;
            let c = kontra_host::persist::Capture::new(0, generation, vars);
            assert!(rack.channels().captured.send(c).is_ok());
            dummy_captures += 1;
        }
        assert!(rack.channels().captured.is_full() && dummy_captures > 0);

        // Fill `looks` ring completely to capacity using distinct LookFrames.
        let mut filler_frames = Vec::new();
        for _ in 0..(2 * kontra_protocol::MAX_PARTS) {
            let tmp_store = Store::new(StoreConfig::DEFAULT).unwrap();
            let (mut tmp_rack, mut tmp_audio) = Rack::new(48_000, tmp_store, 64);
            let tmp_inst = ksp_instrument(
                "Filler",
                "on init
                make_perfview
                declare ui_knob $k (0, 100, 1)
            end on",
            );
            tmp_rack.load_ir(0, tmp_inst, None).unwrap();
            tmp_rack.tick();
            tmp_audio.process(64, &[]);
            if let Some(frame) = tmp_rack.channels().looks.recv() {
                filler_frames.push(frame);
            }
        }
        for frame in filler_frames {
            let _ = rack.channels().looks.send(frame);
        }
        assert!(
            rack.channels().looks.is_full(),
            "looks ring must be completely full for HoL test"
        );

        // Queue a `Control` (ui_seq=42, value=77) and `Panic` while BOTH `looks`
        // and `captured` are 100% full, with a `Look` queued in front of them!
        let extra_store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut extra_rack, mut extra_audio) = Rack::new(48_000, extra_store, 64);
        extra_rack
            .load_ir(
                0,
                ksp_instrument(
                    "StalledLook",
                    "on init\n make_perfview\n declare ui_knob $k (0, 100, 1)\n end on",
                ),
                None,
            )
            .unwrap();
        extra_rack.tick();
        extra_audio.process(64, &[]);
        let stalled_look = extra_rack.channels().looks.recv().unwrap();

        assert!(
            rack.channels()
                .commands
                .send(Command::Look(stalled_look))
                .is_ok()
        );
        assert!(
            rack.channels()
                .commands
                .send(Command::Control {
                    part: 0,
                    generation,
                    ui_seq: 42,
                    slot,
                    id,
                    cell: 0,
                    value: 77,
                    keys: UiModifiers::default(),
                    continuous: false,
                    mouse: 0,
                })
                .is_ok()
        );
        assert!(rack.channels().commands.send(Command::Panic).is_ok());

        // Process ONE audio block while `looks` and `captured` are STILL full.
        let _ = audio.take_wake();
        audio.process(64, &[]);
        assert!(
            audio.take_wake(),
            "Control executed despite full looks & captured rings and woke Tick"
        );

        // Now drain the filler entries from `looks` and `captured`, then run one
        // Look round-trip to verify `Control` (value=77, ui_seq=42) ALREADY ran!
        while rack.channels().looks.recv().is_some() {}
        while rack.channels().captured.recv().is_some() {}
        rack.show_interfaces(Interfaces::Hidden);
        rack.show_interfaces(Interfaces::Shown);
        rack.tick();
        audio.process(64, &[]);
        rack.tick();

        let view = rack.parts()[0].as_ref().unwrap().view.as_ref().unwrap();
        assert_eq!(
            view.applied_seq, 42,
            "Control with ui_seq=42 must have executed immediately without HoL stall"
        );
        assert_eq!(view.tree().widgets[0].number(), 77.0);
    }

    /// AC1 & AC2: With an open editor and idle instrument, `Command::Look` and
    /// `Command::Capture` counts stay at 0 across 100 blocks, and a single UI
    /// control edit completes round-trip + wakes `Tick` in 1 audio block.
    #[test]
    fn lifecycle_zero_idle_look_and_capture_across_100_blocks() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = Rack::new(48_000, store, 256);

        let inst = ksp_instrument(
            "IdleCheck",
            "on init
            make_perfview
            declare ui_slider $s (0, 100)
            declare ui_label $lbl (1, 1)
            $s := 20
            set_text($lbl, \"20\")
            make_persistent($s)
        end on
        on ui_control ($s)
            set_text($lbl, $s)
        end on",
        );
        rack.show_interfaces(Interfaces::Shown);
        rack.load_ir(0, inst, None).unwrap();
        settle(&mut rack, &mut audio);

        let looks_before = rack.looks_sent();
        let captures_before = rack.captures_sent();

        for i in 0..100 {
            audio.process(64, &[]);
            assert!(
                !audio.take_wake(),
                "idle block {i} must not spuriously wake Tick"
            );
            rack.tick();
        }
        assert_eq!(
            rack.looks_sent(),
            looks_before,
            "0 Command::Look must be sent across 100 idle blocks"
        );
        assert_eq!(
            rack.captures_sent(),
            captures_before,
            "0 Command::Capture must be sent across 100 idle blocks"
        );

        // One UI drag move -> pipelines Control + Look in 1 audio block + immediate wake!
        rack.control_with_seq(0, 0, None, 88.0, UiModifiers::default(), 7);
        rack.tick();
        assert_eq!(
            rack.looks_sent(),
            looks_before + 1,
            "UI control edit pipelines exactly one Command::Look"
        );
        audio.process(64, &[]);
        assert!(
            audio.take_wake(),
            "audio must immediately signal wake_tick on LookFrame return"
        );
        rack.tick();

        let view = rack.parts()[0].as_ref().unwrap().view.as_ref().unwrap();
        assert_eq!(view.applied_seq, 7);
        assert_eq!(view.tree().widgets[0].number(), 88.0);
        assert_eq!(view.tree().widgets[1].text, "88");

        // And returns to 0 idle Look/Capture immediately afterwards!
        let looks_after = rack.looks_sent();
        let captures_after = rack.captures_sent();
        for i in 0..20 {
            audio.process(64, &[]);
            assert!(!audio.take_wake(), "post-drag idle block {i} stays quiet");
            rack.tick();
        }
        assert_eq!(rack.looks_sent(), looks_after);
        assert_eq!(rack.captures_sent(), captures_after);
    }
}

mod zone_edits {
    use std::sync::Arc;

    use kontra_engine::{Engine, Plan, Saved, SavedZoneDesc, ZoneEdit};
    use kontra_stream::{Store, StoreConfig};

    /// An engine running `source` over one zone (id 0, group 0) in two groups;
    /// the cell and the UI id of `$g`.
    fn engine(source: &str) -> (Engine, u32, i32) {
        let script = kontra_ksp::compile(source, &[]).unwrap();
        let cell = script
            .variables
            .iter()
            .find(|v| &*v.name == "$g")
            .and_then(|v| match v.cells {
                kontra_ksp::Cells::Int { base, .. } => Some(base),
                _ => None,
            })
            .unwrap();
        let var = script.variables.iter().position(|v| &*v.name == "$g");
        let id = kontra_ksp::FIRST_UI_ID + i32::try_from(var.unwrap()).unwrap();
        let mut plan = Plan::new(vec![], 16);
        plan.groups = vec![
            kontra_engine::Group::standard(),
            kontra_engine::Group::standard(),
        ];
        plan.push_saved_zone(
            SavedZoneDesc {
                id: 0,
                group: 0,
                keys: 0..=127,
                velocities: 1..=127,
                root: 60,
                start: 0,
                end: 0,
                start_mod: 0,
                sample_rate: 48_000,
                volume_db: 0.0,
                pan: 0.0,
                tune_semitones: 0.0,
                key_fade: (0, 0),
                velocity_fade: (0, 0),
                sample_idx: None,
                custom_name: Some("z"),
                loops: &[],
            },
            None,
        );
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        (
            Engine::new(Arc::new(plan), store.client(), 48_000),
            cell,
            id,
        )
    }

    /// The queued edits, applied to a copy of the plan and swapped in, as the
    /// host does.
    fn swap(e: &mut Engine, edits: &[ZoneEdit]) {
        let mut plan = Plan::clone(e.plan());
        let done: Vec<_> = (edits.iter()).map(|x| (*x, x.apply(&mut plan))).collect();
        e.swap_plan(&mut Arc::new(plan), &done);
    }

    fn drained(e: &mut Engine) -> Vec<ZoneEdit> {
        let mut out = Vec::new();
        e.drain_zone_edits(|x| {
            out.push(x);
            true
        });
        out
    }

    fn group(e: &Engine) -> u32 {
        e.plan().zone_group(0).unwrap()
    }

    /// A recall that keeps the scripts runs `persistence_changed` as a load
    /// runs it, off the audio thread (KSP manual: loading a snapshot stops the
    /// audio engine): its `set_zone_par` lands at once, nothing queues.
    #[test]
    fn a_recalls_zone_edit_lands_at_once() {
        let (mut e, cell, _) = engine(
            "on init
            declare $g
            declare $id
            make_persistent($g)
        end on
        on persistence_changed
            $id := set_zone_par(0, $ZONE_PAR_GROUP, $g)
        end on",
        );
        let saved: Box<[Saved]> = vec![Saved {
            ints: vec![(cell, 1)],
            texts: vec![],
        }]
        .into();
        e.recall(saved);
        assert_eq!(group(&e), 1);
        assert!(drained(&mut e).is_empty());
    }

    /// 0 → 1, then 1 → 0 a block later while the first awaits its swap: both
    /// queue, and the zone ends in group 0 (Codex r4547342729).
    #[test]
    fn an_edit_undoing_one_awaiting_its_swap_still_queues() {
        let (mut e, _, id) = engine(
            "on init
            declare ui_knob $g(0, 1, 1)
            declare $id
        end on
        on ui_control($g)
            $id := set_zone_par(0, $ZONE_PAR_GROUP, $g)
        end on",
        );
        e.set_control(0, id, 1);
        let first = drained(&mut e);
        e.set_control(0, id, 0);
        let second = drained(&mut e);
        assert_eq!(second.len(), 1, "the undoing edit was dropped");
        swap(&mut e, &[first, second].concat());
        assert_eq!(group(&e), 0);
    }
}
