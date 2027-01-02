//! Engine-level UVI Lua runtime, coroutine, modulation, and API prelude tests.
#![cfg(test)]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use crate::support;

mod core_lua {
    use std::sync::Arc;

    use kontra_engine::{Engine, Event, HostPattern, Plan, SampleTime, Timed, ir};
    use kontra_stream::{Store, StoreConfig};

    use super::support::{
        RATE, dc_zone as zone, engine_level as level, lua_engine, lua_engine_plan,
        timed_bend as bend, timed_cc as cc, timed_off as off, timed_on as on,
        timed_pressure as pressure,
    };

    fn script_vol_mod(idx: u16) -> ir::Mod {
        ir::Mod {
            name: format!("Script Event Modulation {idx}"),
            slot: 1,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Script(idx), ir::ParamAddr::Volume, 1.0)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        }
    }

    #[test]
    fn a_uvi_note_on_an_oscillator_starts_only_that_zone_slot() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut second = zone(&mut store, 0.25, 0);
        second.slot = 1;
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0), second], 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        let source =
            "function onNote(e) playNote{note=e.note, velocity=e.velocity, oscIndex=1} end";
        let compiled = kontra_lua::compile(source, &[], &[]).unwrap();
        plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let measured = level(&mut e, &[on(60)]);
        assert!((measured - 0.25).abs() < 1e-3, "{measured}");
    }

    #[test]
    fn uvi_script_modulation_init_cases() {
        let cases: &[(&str, u16, &str)] = &[
            (
                "init_scales_later_note",
                1,
                "function onInit() sendScriptModulation(1, 0.5) end
                 function onNote(e) postEvent(e) end",
            ),
            (
                "index_kept_after_many_others",
                20,
                "function onInit()
                     for i = 1, 12 do sendScriptModulation(i, 1) end
                     sendScriptModulation(20, 0.5)
                 end
                 function onNote(e) postEvent(e) end",
            ),
        ];
        for &(name, idx, source) in cases {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
            for g in &mut plan.groups {
                g.mods = vec![script_vol_mod(idx)];
            }
            let mut e = lua_engine_plan(&store, plan, source);
            let measured = level(&mut e, &[on(60)]);
            assert!((measured - 0.25).abs() < 1e-3, "{name}: {measured}");
        }
    }

    #[test]
    fn a_script_modulation_ramps_to_its_value() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        for g in &mut plan.groups {
            g.mods = vec![script_vol_mod(1)];
        }
        // Silent at the note, then up to full over 200 ms.
        let source = "function onNote(e) postEvent(e) sendScriptModulation2(1, 0, 1, 200) end";
        let mut e = lua_engine_plan(&store, plan, source);
        let early = level(&mut e, &[on(60)]);
        for _ in 0..4 {
            level(&mut e, &[]);
        }
        let late = level(&mut e, &[]);
        // At frame 4,095 of a 200 ms (9,600-frame) ramp on a 0.5 DC sample, the
        // exact level is 0.5 * 4095 / 9600 ≈ 0.2133 (minus ~1 ms gain smoothing).
        let expected_early = 0.5 * 4095.0 / 9600.0;
        assert!(
            (early - expected_early).abs() < 0.02,
            "early {early} vs expected {expected_early}"
        );
        assert!((late - 0.5).abs() < 1e-3, "late {late}");
    }

    /// C5 on a UVI script: waits, spawned notes and a ramp render the same
    /// audio whatever the host's block size.
    #[test]
    fn a_uvi_script_renders_the_same_at_any_block_size() {
        let source = "function onNote(e)
            postEvent(e)
            sendScriptModulation2(1, 0, 1, 50)
            spawn(function() wait(30) playNote(e.note + 12, 100, 40) end)
        end";
        let render = |block: usize| {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
            for g in &mut plan.groups {
                g.mods = vec![script_vol_mod(1)];
            }
            let compiled = kontra_lua::compile(source, &[], &[]).unwrap();
            plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
            let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
            let mut rendered = Vec::new();
            let mut input = vec![on(60)];
            while rendered.len() < 9600 {
                let mut out = vec![[0.0; 2]; block];
                e.process(&mut out, &input);
                input.clear();
                rendered.extend(out.iter().map(|f| f[0]));
            }
            rendered.truncate(9600);
            rendered
        };
        let reference = render(64);
        assert!(reference.iter().any(|&v| v != 0.0));
        for block in [100, 480, 1024] {
            assert_eq!(render(block), reference, "block {block}");
        }
    }

    #[test]
    fn a_uvi_note_sounds_only_when_the_script_posts_it() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let held = "function onNote(e) end";
        let mut e = lua_engine(&mut store, held);
        assert_eq!(level(&mut e, &[on(60)]), 0.0);
        let posted = "function onNote(e) postEvent(e) end
        function onRelease(e) end";
        let mut e = lua_engine(&mut store, posted);
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        // The script keeps the release to itself: the note plays on.
        assert!((level(&mut e, &[off(60)]) - 0.5).abs() < 1e-3);
    }

    /// A UVI release reports the key-up velocity, not the key-down one.
    #[test]
    fn a_uvi_release_reports_its_own_velocity() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = "function onNote(e) postEvent(e) end
        function onRelease(e) print(e.velocity) end";
        let mut e = lua_engine(&mut store, source);
        level(&mut e, &[on(60)]);
        for released in [1u8, 40, 127] {
            let pattern = HostPattern {
                port: 0,
                channel: 0,
                key: 60,
                id: -1,
                clap: true,
            };
            let up = Timed {
                at: SampleTime(0),
                body: Event::NoteOffVelocity(pattern, f64::from(released) / 127.0),
            };
            level(&mut e, &[up]);
            assert_eq!(e.last_message(), released.to_string());
            level(&mut e, &[on(60)]);
        }
    }

    /// A UVI script's own gated note ends without reaching its `onRelease`
    /// (Augmented Orchestra's arpeggiator: a step's gate on the held key once
    /// released every layer's held note and stopped the arpeggio).
    #[test]
    fn a_uvi_scripts_own_note_ending_does_not_run_its_release() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = "local held
        function onNote(e) held = playNote(e.note, 100) playNote(e.note, 100, 10) end
        function onRelease(e) releaseVoice(held) end";
        let mut e = lua_engine(&mut store, source);
        level(&mut e, &[on(60)]);
        let after_gate = level(&mut e, &[]);
        assert!((after_gate - 0.5).abs() < 1e-3, "{after_gate}");
        // The key-up still reaches it.
        level(&mut e, &[off(60)]);
        assert_eq!(level(&mut e, &[]), 0.0);
    }

    #[test]
    fn uvi_waits_and_spawned_coroutines_land_on_time() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        // 100 ms is 4800 frames: past the first 4096-frame block.
        let waited = "function onNote(e) wait(100) postEvent(e) end";
        let mut e = lua_engine(&mut store, waited);
        assert_eq!(level(&mut e, &[on(60)]), 0.0);
        assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
        let spawned = "function onNote(e)
            spawn(function() wait(100) playNote(60, 100) end)
            print('spawned')
        end";
        let mut e = lua_engine(&mut store, spawned);
        assert_eq!(level(&mut e, &[on(60)]), 0.0);
        assert_eq!(e.last_message(), "spawned");
        assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
    }

    /// UVI's `spawn` queues its task, which starts after the caller at the same
    /// instant; `run` starts it at once and goes back to the caller when it
    /// first waits (UVI's embedded `uvi.thread`).
    #[test]
    fn a_spawned_task_starts_after_its_caller_and_a_run_one_at_once() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let spawned = "function onNote(e)
            spawn(function() print('task') end)
            print('caller')
        end";
        let mut e = lua_engine(&mut store, spawned);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "task");
        let ran = "local order = ''
        function onNote(e)
            run(function() order = order .. 'a' wait(10) print(order .. 'c') end)
            order = order .. 'b'
        end";
        let mut e = lua_engine(&mut store, ran);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), "abc");
    }

    /// Antartide's arpeggiator and step modulators stop their loop and spawn a
    /// new one on every control move; the old one stays parked in its wait
    /// until it wakes and sees it was stopped. UVI parks them all: 300 moves,
    /// a block apart, leave 300 loops parked, the newest running, and a note
    /// still gets its callback (tasks never take the callbacks' slots).
    #[test]
    fn restarted_loops_park_until_they_wake_and_the_newest_plays() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let restarts = "local runid = 0
        local function loop(id)
            while id == runid do wait(60000) end
        end
        function onController(e)
            runid = runid + 1
            spawn(loop, runid)
        end
        function onNote(e)
            playNote(60, 100)
        end";
        let mut e = lua_engine(&mut store, restarts);
        for n in 0..300u16 {
            level(&mut e, &[cc(1, u8::try_from(n % 128).unwrap())]);
        }
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        assert_eq!(e.script_faults().first().map(|f| f.no_coroutine), Some(0));
    }

    /// A task that waits 10 µs, then spawns its replacement, moves time on by
    /// the summed waits: 10000 links are 100 ms (4800 frames), never a spin.
    #[test]
    fn a_wait_then_spawn_chain_advances_by_its_summed_waits() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let chain = "function link(n)
            wait(0.01)
            if n < 10000 then spawn(function() link(n + 1) end) else playNote(60, 100) end
        end
        function onNote(e) link(1) end";
        let mut e = lua_engine(&mut store, chain);
        assert_eq!(level(&mut e, &[on(60)]), 0.0);
        assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
    }

    /// A UVI `getTime()` is `1000 * samples / rate` (UVI's own prelude): two
    /// notes a fraction of a millisecond apart read different times. VWinds'
    /// legato skips a glide whose time equals the previous one; whole
    /// milliseconds made a rolled chord lose its last note.
    #[test]
    fn notes_under_a_millisecond_apart_read_different_times() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let script = "local last = -1
        function onNote(e)
            if getTime() ~= last then playNote(60, 100) end
            last = getTime()
        end";
        let mut e = lua_engine(&mut store, script);
        let later = Timed {
            at: SampleTime(10),
            ..on(64)
        };
        assert!((level(&mut e, &[on(60), later]) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn a_uvi_script_that_fails_counts_a_fault_and_the_engine_plays_on() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let broken = "function onNote(e) error('no') end";
        let mut e = lua_engine(&mut store, broken);
        assert_eq!(level(&mut e, &[on(60)]), 0.0);
        assert_eq!(e.script_faults().first().map(|f| f.bad_code), Some(1));
        let runaway = "function onNote(e) while true do end end";
        let mut e = lua_engine(&mut store, runaway);
        assert_eq!(level(&mut e, &[on(60)]), 0.0);
        assert_eq!(e.script_faults().first().map(|f| f.bad_code), Some(1));
    }

    #[test]
    fn uvi_hears_transport_pitch_bend_and_aftertouch_in_their_callbacks() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        // UVI's own dispatch (its API's `_onTransport`, `_onPitchBend`,
        // `_onAfterTouch`), with the fields its events carry.
        let mut e = lua_engine(
        &mut store,
        "function onTransport(playing) if playing then playNote(60, 100) end end
        function onPitchBend(e)
            if e.type == Event.PitchBend and e.bend > 0.5 then playNote(64, 100) end
            postEvent(e)
        end
        function onAfterTouch(e)
            if e.type == Event.AfterTouch and e.value == 99 then playNote(67, 100) end
        end
        function onPolyAfterTouch(e)
            if e.type == Event.PolyAfterTouch and e.note == 67 and e.value == 90 then playNote(72, 100) end
        end",
    );
        assert_eq!(level(&mut e, &[]), 0.0);
        e.set_transport(kontra_engine::Play::Running, 0.0, (4, 4));
        let started = level(&mut e, &[]);
        assert!(
            started > 0.1,
            "onTransport did not run at the start: {started}"
        );
        let bent = level(&mut e, &[bend(0.75)]);
        assert!(bent > started + 0.1, "onPitchBend did not run: {bent}");
        let pressed = level(
            &mut e,
            &[Timed {
                at: SampleTime(0),
                body: Event::midi1(0xD0, 99, 0),
            }],
        );
        assert!(pressed > bent + 0.1, "onAfterTouch did not run: {pressed}");
        let poly = level(
            &mut e,
            &[Timed {
                at: SampleTime(0),
                body: Event::midi1(0xA0, 67, 90),
            }],
        );
        assert!(poly > pressed + 0.1, "onPolyAfterTouch did not run: {poly}");
    }

    /// UVI's API: an event reaches the instrument only through `postEvent`,
    /// as posted (a changed value replaces the one that arrived).
    #[test]
    fn uvi_controllers_reach_the_instrument_only_as_posted() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = lua_engine(
            &mut store,
            "function onAfterTouch(e)
            if e.value == 99 then e.value = 30; postEvent(e) end
            if e.value == 50 then postEvent(e) end
        end
        function onController(e)
            if e.controller == 1 then e.value = 7; postEvent(e) end
        end",
        );
        level(&mut e, &[pressure(50)]);
        assert_eq!(e.controller(129), Some(50), "a posted event passes");
        level(&mut e, &[pressure(99)]);
        assert_eq!(e.controller(129), Some(30), "a changed event replaces");
        level(&mut e, &[pressure(10)]);
        assert_eq!(
            e.controller(129),
            Some(30),
            "an unposted event is kept back"
        );
        level(&mut e, &[cc(1, 100)]);
        assert_eq!(e.controller(1), Some(7), "a changed controller replaces");
    }

    /// Census: runs every UVI program's scripts under `KONTRA_UVI_BANKS` (a
    /// folder searched for `.ufs` banks) and prints, per distinct script, what
    /// it does with CC 1, CC 64, pitch bend, aftertouch and poly aftertouch:
    /// passes it, keeps it back (no `postEvent`) or replaces it.
    #[test]
    #[ignore = "reads the UVI libraries on this machine"]
    fn uvi_controller_census() {
        let Some(root) = std::env::var_os("KONTRA_UVI_BANKS") else {
            return;
        };
        let mut banks = Vec::new();
        let mut dirs = vec![std::path::PathBuf::from(root)];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("ufs"))
                {
                    banks.push(path);
                }
            }
        }
        banks.sort();
        let mut seen = std::collections::HashMap::<u64, usize>::new();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let probes: [(&str, Timed<Event>); 5] = [
            ("cc1", cc(1, 90)),
            ("cc64", cc(64, 127)),
            ("bend", bend(0.5)),
            ("at", pressure(70)),
            (
                "polyat",
                Timed {
                    at: SampleTime(0),
                    body: Event::midi1(0xA0, 60, 70),
                },
            ),
        ];
        println!("banks: {}", banks.len());
        for bank in &banks {
            let programs = kontra_format_uvi::programs(bank).unwrap_or_default();
            let name = bank.file_stem().unwrap().to_string_lossy();
            println!("bank {name}: {} programs", programs.len());
            let started = std::time::Instant::now();
            for (n, program) in programs.into_iter().enumerate() {
                if n % 100 == 99 {
                    println!("  ... {} programs", n + 1);
                }
                let Ok(instrument) = kontra_format_uvi::load(&bank.join(&program)) else {
                    println!("  {program}: does not load");
                    continue;
                };
                for script in &instrument.scripts {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    script.source.hash(&mut h);
                    // Its code: the source and the bank's Lua modules (a
                    // program's saved state and folder only set values).
                    let code = |n: &String| n.ends_with(".lua") && !n.starts_with("__");
                    for (n, bytes) in script.data.iter().filter(|(n, _)| code(n)) {
                        (n, bytes.len()).hash(&mut h);
                    }
                    let key = h.finish();
                    if let Some(count) = seen.get_mut(&key) {
                        *count += 1;
                        continue;
                    }
                    seen.insert(key, 1);
                    let modules: Vec<(String, String)> = (script.data.iter())
                        .map(|(n, b)| (n.clone(), String::from_utf8_lossy(b).into_owned()))
                        .collect();
                    let compiled =
                        match kontra_lua::compile(&script.source, &modules, &script.saved) {
                            Ok(c) => c,
                            Err(err) => {
                                println!("  {program} [{}]: compile: {err}", script.name);
                                continue;
                            }
                        };
                    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
                    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
                    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
                    level(&mut e, &[]);
                    level(&mut e, &[on(60)]);
                    let mut row = Vec::new();
                    for (probe, event) in &probes {
                        let before = e.stats();
                        level(&mut e, &[*event]);
                        let after = e.stats();
                        let verdict = if after.controllers_replaced > before.controllers_replaced {
                            "replaced"
                        } else if after.controllers_ignored > before.controllers_ignored {
                            "KEPT"
                        } else {
                            "pass"
                        };
                        row.push(format!("{probe}={verdict}"));
                    }
                    println!(
                        "  {program} [{}] {key:016x}: {}",
                        script.name,
                        row.join(" ")
                    );
                }
            }
            println!("  ({:.0} s)", started.elapsed().as_secs_f64());
        }
        println!("distinct scripts: {}", seen.len());
        for (key, count) in &seen {
            println!("script {key:016x}: {count} programs");
        }
    }

    /// A UVI note its script delays (`wait` then `postEvent`, as humanize and
    /// strum scripts do) ends at its key-up: the engine keeps the host note
    /// while its Lua callback waits, so the note-off still finds it.
    #[test]
    fn a_uvi_note_posted_after_a_wait_ends_at_its_key_up() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        // 100 ms is 4800 frames: the note starts in the second block.
        let mut e = lua_engine(&mut store, "function onNote(e) wait(100) postEvent(e) end");
        level(&mut e, &[on(60)]);
        assert!(
            (level(&mut e, &[]) - 0.5).abs() < 1e-3,
            "the delayed note plays"
        );
        level(&mut e, &[off(60)]);
        assert_eq!(level(&mut e, &[]), 0.0, "the key-up ends it");
        // UVI's own idiom for a held note: `waitForRelease` returns at the key-up.
        let latch = "function onNote(e)
            local id = playNote(e.note, e.velocity, 0)
            waitForRelease()
            releaseVoice(id)
        end";
        let mut e = lua_engine(&mut store, latch);
        level(&mut e, &[on(60)]);
        assert!(
            (level(&mut e, &[]) - 0.5).abs() < 1e-3,
            "held while the key is down"
        );
        level(&mut e, &[off(60)]);
        assert_eq!(level(&mut e, &[]), 0.0, "released at the key-up");
    }

    /// UVI `postEvent(e, delta)` and waiting handlers defer controller delivery
    /// until the delay/wait elapses.
    #[test]
    fn uvi_delayed_and_waited_controllers_arrive_later() {
        let cases = [
            (
                "post_delta",
                "function onAfterTouch(e) postEvent(e, 200) end",
                80u8,
                80u8,
            ),
            (
                "wait_then_post",
                "function onAfterTouch(e) wait(200); e.value = 20; postEvent(e) end",
                90u8,
                20u8,
            ),
        ];
        for (label, source, sent, want) in cases {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let mut e = lua_engine(&mut store, source);
            level(&mut e, &[pressure(sent)]);
            assert_eq!(e.controller(129), Some(0), "{label}: passed early");
            for _ in 0..4 {
                level(&mut e, &[]);
            }
            assert_eq!(e.controller(129), Some(want), "{label}: never arrived");
        }
    }
}

mod api_and_prelude {
    use std::sync::Arc;

    use kontra_engine::{Engine, Event, Plan, Region, SampleTime, ScriptPlan, Timed, Zone};
    use kontra_lua::{Callbacks, RuntimeReply, RuntimeRequest};
    use kontra_stream::{BlobKey, MemSource, Store, StoreConfig};

    use super::support::{self, MONO_F32 as FMT, RATE, render_engine, timed_on as note_on};

    fn dc_zone(store: &mut Store, tag: &str, level: f32, group: u32) -> Zone {
        support::dc_zone_tagged(store, &format!("pb_l2_{tag}_{group}"), level, group, 48_000)
    }

    fn render_block(engine: &mut Engine, events: &[Timed<Event>], frames: usize) -> Vec<f32> {
        render_engine(engine, events, frames)
            .into_iter()
            .map(|f| f[0])
            .collect()
    }

    fn step_zone(store: &mut Store, tag: &str, silent_frames: u64, level: f32, group: u32) -> Zone {
        let frames = 48_000u64;
        let bytes: Vec<u8> = (0..frames)
            .flat_map(|i| {
                let s = if i < silent_frames { 0.0f32 } else { level };
                s.to_le_bytes()
            })
            .collect();
        let key = BlobKey {
            file: format!("pb_step_{tag}_{group}").into(),
            offset: 0,
            fmt: FMT,
        };
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(FMT, bytes)),
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .expect("load step sample");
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
        z.offset_limited = false;
        z
    }

    fn lua_plan_with_midi_in(compiled: kontra_lua::Compiled) -> ScriptPlan {
        let midi_in = compiled.callbacks.midi_in;
        let mut sp = kontra_host::script::lua_plan(compiled);
        if midi_in {
            sp.callbacks.midi_in = Some(Callbacks::MIDI_IN);
        }
        sp
    }

    fn make_engine(
        store: &Store,
        zones: Vec<Zone>,
        source: &str,
        modules: &[(String, String)],
    ) -> Engine {
        let compiled = kontra_lua::compile(source, modules, &[]).expect("compile lua");
        let mut plan = Plan::new(zones, 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.scripts = vec![lua_plan_with_midi_in(compiled)];
        Engine::new(Arc::new(plan), store.client(), RATE)
    }

    #[test]
    fn l2_poly_aftertouch_uses_uvi_409_value_first_note_second_order() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zones = vec![dc_zone(&mut store, "pat", 0.5, 0)];

        // Verify BOTH:
        // 1. Outgoing `polyAfterTouch(value=111, note=60)` writes pressure 111 to Engine's
        //    `poly_at[60]` (and leaves `poly_at[111] == 0`), proving UVI 4.0.9 (value, note) order.
        // 2. Incoming MIDI 1.0 Polyphonic Aftertouch `0xA0, 60, 99` dispatches `onPolyAfterTouch`.
        let source = r#"
        function onNote(e)
            polyAfterTouch(111, 60)
            local p60 = __host(Action.PolyAt, 60)
            local p111 = __host(Action.PolyAt, 111)
            print("pat_out:" .. tostring(p60) .. ":" .. tostring(p111))
        end
        function onPolyAfterTouch(e)
            print("pat_in:" .. tostring(e.note) .. ":" .. tostring(e.value))
            postEvent(e)
        end
    "#;
        let mut engine = make_engine(&store, zones, source, &[]);

        render_block(&mut engine, &[note_on(60)], 128);
        assert_eq!(
            engine.last_message(),
            "pat_out:111:0",
            "polyAfterTouch(111, 60) must write pressure=111 to note=60 (UVI 4.0.9 value-first order)"
        );

        let pat_in = Timed {
            at: SampleTime(0),
            body: Event::midi1(0xA0, 60, 99),
        };
        render_block(&mut engine, &[pat_in], 128);
        assert_eq!(engine.last_message(), "pat_in:60:99");
    }

    #[test]
    fn l2_set_playback_options_8_positional_args_and_create_midi_file_callback() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zones = vec![dc_zone(&mut store, "pbo", 0.5, 0)];
        let tree = "return {params={},db=0,pan=0,layers={{params={Name='L1'},keygroups={{\
        params={Name='KG1'},group=0,oscillators={{params={Name='Osc1',SamplePath='./a.wav'}}}}}}}}";
        let modules = vec![("__program.lua".to_owned(), tree.to_owned())];

        let source = r#"
        function onInit()
            local osc = Program.layers[1].keygroups[1].oscillators[1]
            local cb_hit = false
            setPlaybackOptions(osc, 1000, 48000, 1, 2000, 40000, false, function(task)
                cb_hit = true
            end)
            local midi_ok = false
            createMidiFile(4, 128, function(task)
                midi_ok = task.success and task.midi.maxNumTracks == 4 and task.midi.maxNumEvents == 128
            end)
            print(string.format("pbo:%s:%s:%s",
                tostring(osc:getParameter("SampleStart")),
                tostring(osc:getParameter("Reverse")),
                tostring(midi_ok)))
        end
    "#;
        let mut compiled = kontra_lua::compile(source, &modules, &[]).expect("compile");
        let rt = compiled.enable_runtime();
        rt.set_sample_rate(RATE);
        rt.connect();

        let mut plan = Plan::new(zones, 16);
        plan.scripts = vec![lua_plan_with_midi_in(compiled)];
        let engine = Engine::new(Arc::new(plan), store.client(), RATE);

        assert_eq!(
            engine.last_message(),
            "pbo:1000:true:true",
            "8-arg setPlaybackOptions and 3-arg createMidiFile callback must both execute"
        );
        let req = rt.pop_request().expect("PlaybackOptions request enqueued");
        match req {
            RuntimeRequest::PlaybackOptions {
                group,
                slot,
                sample_start,
                loop_start,
                loop_end,
                loop_mode,
                reverse,
                ..
            } => {
                assert_eq!((group, slot), (0, 0));
                assert_eq!(sample_start, Some(1000));
                assert_eq!(loop_start, Some(2000));
                assert_eq!(loop_end, Some(40000));
                assert_eq!(loop_mode, Some(1));
                assert_eq!(reverse, Some(true));
            }
            other => panic!("expected PlaybackOptions, got {other:?}"),
        }
    }

    #[test]
    fn l2_on_program_change_dispatches_from_real_engine_midi_0xc0() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zones = vec![dc_zone(&mut store, "pc", 0.5, 0)];
        let source = r#"
        function onProgramChange(e)
            print("pc:" .. tostring(e.program) .. ":" .. tostring(e.channel))
            playNote(60, 100, -1)
        end
    "#;
        let mut engine = make_engine(&store, zones, source, &[]);

        // Send MIDI 1.0 Program Change 42 on channel 3 (0-based 2 -> 0xC2).
        let pc = Timed {
            at: SampleTime(0),
            body: Event::midi1(0xC2, 42, 0),
        };
        let audio = render_block(&mut engine, &[pc], 512);
        assert_eq!(engine.last_message(), "pc:42:3");
        let peak = audio.iter().copied().map(f32::abs).fold(0.0f32, f32::max);
        assert!(
            peak > 0.2,
            "onProgramChange should trigger audible voice in Engine, got peak={peak}"
        );
    }

    #[test]
    fn l2_fade_layer_scoping_and_reset_prevent_cross_layer_bleed_with_real_audio() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zones = vec![
            dc_zone(&mut store, "l1", 0.5, 0),
            dc_zone(&mut store, "l2", 0.25, 1),
        ];
        let tree = "return {params={},db=0,pan=0,layers={\
        {params={Name='Sustain'},keygroups={{params={Name='KG1'},group=0}}},\
        {params={Name='Release'},keygroups={{params={Name='KG2'},group=1}}}\
    }}";
        let modules = vec![("__program.lua".to_owned(), tree.to_owned())];
        let source = r#"
        v1 = nil
        function onNote(e)
            if e.note == 60 then
                v1 = playNote({ note = 60, velocity = 127, duration = 0, layer = 1 })
                -- Attempt to fade out v1 while scoping to layer 2: MUST NOT affect layer 1!
                fadeout(v1, 5, false, true, 2)
            elseif e.note == 62 then
                -- Now fade out v1 targeting layer 1: MUST fade v1 to silence!
                fadeout(v1, 5, false, true, 1)
            end
        end
    "#;
        let mut engine = make_engine(&store, zones, source, &modules);

        // Note 60 starts layer-1 voice (0.5) and calls fadeout(..., layer=2) -> must stay audible!
        let block1 = render_block(&mut engine, &[note_on(60)], 1024);
        let tail1 = block1[900..].iter().copied().map(f32::abs).sum::<f32>() / 124.0;
        assert!(
            tail1 > 0.35,
            "layer-2-scoped fadeout must NOT bleed into layer-1 voice (tail1={tail1})"
        );

        // Note 62 calls fadeout(v1, 5ms, false, true, 1) -> must smoothly silence layer-1 voice!
        let block2 = render_block(&mut engine, &[note_on(62)], 1024);
        let tail2 = block2[900..].iter().copied().map(f32::abs).sum::<f32>() / 124.0;
        assert!(
            tail2 < 0.01,
            "layer-1-scoped fadeout must silence layer-1 voice (tail2={tail2})"
        );
    }

    #[test]
    fn l2_set_level_notifies_watch_and_updates_audio_level() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zones = vec![dc_zone(&mut store, "watch", 0.5, 0)];
        let tree = "return {params={},db=0,pan=0,layers={{params={Name='L1'},\
        keygroups={{params={Name='KG1',Gain='1'},group=0}}}}}";
        let modules = vec![("__program.lua".to_owned(), tree.to_owned())];
        let source = r#"
        watch_hits = 0
        local kg = Program.layers[1].keygroups[1]
        local pv = ParameterValue(kg, "Gain")
        pv.changed = function(self)
            watch_hits = watch_hits + 1
        end
        function onInit()
            watch_hits = 0
            kg:setParameter("Gain", 0.25)
            print("watch:" .. tostring(watch_hits))
        end
        function onNote(e)
            playNote(e.note, 127, -1)
        end
    "#;
        let mut engine = make_engine(&store, zones, source, &modules);
        assert_eq!(
            engine.last_message(),
            "watch:1",
            "leveled Element.setParameter must notify __watch bindings"
        );

        let audio = render_block(&mut engine, &[note_on(60)], 1024);
        let tail = audio[800..].iter().copied().map(f32::abs).sum::<f32>() / 224.0;
        assert!(
            tail > 0.05 && tail < 0.2,
            "Gain=0.25 on 0.5 DC zone should render ~0.125, got {tail}"
        );
    }

    #[test]
    fn l2_table_widget_single_fire_changed_on_ui_edit_and_load_state() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zones = vec![dc_zone(&mut store, "tbl", 0.5, 0)];
        let source = r#"
        fires = 0
        tbl = Table("Steps", 4, 0, 0, 1, false)
        tbl.changed = function(self, idx)
            fires = fires + 1
            print("fires:" .. tostring(fires) .. ":" .. tostring(idx))
        end
        function onInit()
            saveState("preset.uvip")
            fires = 0
            loadState("preset.uvip")
            print("after_load:" .. tostring(fires))
        end
    "#;
        let mut engine = make_engine(&store, zones, source, &[]);
        assert_eq!(
            engine.last_message(),
            "after_load:1",
            "loadState on a 4-cell Table must fire changed exactly once (not 5 times)"
        );

        // Now drive a single UI cell edit via Engine::set_widget(slot, widget_idx, value, Some(cell)).
        // `cell` is 0-based (1 -> Lua 1-based cell index 2).
        engine.set_widget(0, 0, 0.75, Some(1));
        render_block(&mut engine, &[], 64);
        assert_eq!(
            engine.last_message(),
            "fires:2:2",
            "UI edit on Table cell must fire changed exactly once (total fires=2, index=2)"
        );
    }

    #[test]
    fn l2_element_get_type_returns_uvi_class_names_not_generic_element() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zones = vec![dc_zone(&mut store, "type", 0.5, 0)];
        let tree = "return {params={},db=0,pan=0,layers={{params={Name='L1'},keygroups={{\
        params={Name='KG1'},group=0,oscillators={{params={Name='Osc1',SamplePath='./a.wav'}}}}}}}}";
        let modules = vec![("__program.lua".to_owned(), tree.to_owned())];
        let source = r#"
        function onInit()
            local l = Program.layers[1]
            local kg = l.keygroups[1]
            local osc = kg.oscillators[1]
            print(table.concat({
                Program:getType(),
                Program.parent:getType(),
                l:getType(),
                kg:getType(),
                osc:getType(),
            }, ","))
        end
    "#;
        let engine = make_engine(&store, zones, source, &modules);
        assert_eq!(
            engine.last_message(),
            "Program,Part,Layer,Keygroup,SampleOscillator"
        );
    }

    #[test]
    fn l2_play_note_slice_applies_start_offset_to_real_audio() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        // First 24,000 frames (500ms @ 48kHz) are silent (0.0); frames 24,000..48,000 are +0.75.
        let zones = vec![step_zone(&mut store, "slice", 24_000, 0.75, 0)];
        let tree = "return {params={},db=0,pan=0,layers={{params={Name='L1'},keygroups={{\
        params={Name='KG1'},group=0,oscillators={{params={Name='Osc1',SamplePath='./s.wav'},\
        slices={{start=0},{start=24000}}}}}}}}}";
        let modules = vec![("__program.lua".to_owned(), tree.to_owned())];
        let source = r#"
        function onNote(e)
            playNote({ note = e.note, velocity = 127, duration = -1, layer = 1, slice = 2 })
        end
    "#;
        let mut engine = make_engine(&store, zones, source, &modules);
        let audio = render_block(&mut engine, &[note_on(60)], 512);
        let peak = audio.iter().copied().map(f32::abs).fold(0.0f32, f32::max);
        assert!(
            peak > 0.5,
            "playNote(slice=2) must start at frame 24000 (+0.75) immediately, got peak={peak}"
        );
    }

    #[test]
    fn l2_lfo_extended_params_and_strict_dropped_param_counter() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zones = vec![dc_zone(&mut store, "lfo", 0.5, 0)];
        let tree = "return {params={},db=0,pan=0,layers={{params={Name='L1'},keygroups={{\
        params={Name='KG1'},group=0,modulations={{\
        params={Name='StepEnv',Freq='2',NumSteps='8'},lfo={'StepEnvelope',{0,0}}}}}}}}}";
        let modules = vec![("__program.lua".to_owned(), tree.to_owned())];
        let source = r#"
        function onInit()
            local lfo = Program.layers[1].keygroups[1].modulations[1]
            lfo:setParameter("Invert", true)
            lfo:setParameter("Bipolar", true)
            lfo:setParameter("NumSteps", 12)
            lfo:setParameter("Level0", 0.25)
            lfo:setParameter("Level3", 0.9)
            lfo:setParameter("ManualTrigger", true)
            local before_unknown = __dropped_param_count
            lfo:setParameter("CompletelyFakeParam", 42)
            print("dropped:" .. tostring(before_unknown) .. ":" .. tostring(__dropped_param_count))
        end
    "#;
        let before_global = kontra_lua::dropped_params_total();
        let engine = make_engine(&store, zones, source, &modules);
        assert_eq!(
            engine.last_message(),
            "dropped:0:1",
            "LFO Invert/Bipolar/NumSteps/Level*/ManualTrigger must forward (0 dropped), unknown param must increment counter"
        );
        assert!(
            kontra_lua::dropped_params_total() > before_global,
            "global dropped_params_total() atomic must increment on unknown setParameter"
        );
    }

    #[test]
    fn l2_runtime_channel_sample_rate_not_clobbered_by_audio_file_reply() {
        let rt = kontra_lua::RuntimeChannel::new();
        rt.set_sample_rate(96_000);
        // Simulate a decoded 44.1 kHz sample reply arriving from the control thread.
        assert!(rt.push_reply(RuntimeReply::simple(1, true, 44_100, 44_100, 1)));
        assert_eq!(
            rt.sample_rate(),
            96_000,
            "audio file sample_rate in RuntimeReply must NEVER overwrite host engine sample_rate"
        );
    }
}
