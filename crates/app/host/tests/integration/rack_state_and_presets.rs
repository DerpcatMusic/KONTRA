//! Rack state persistence, snapshots, native recalls, library relinking, CC learn, swap caching, and preset catalog tests.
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

    use kontra_engine::{Engine, Event, HostNote, Plan};
    use kontra_host::rack::{Mix, Part, Rack, RackAudio};
    use kontra_stream::Store;

    use super::support::{
        BLOCK, RATE, TempDir, make_part as part, new_rack as rack, rack_ch_note as note,
        rack_dc_engine as engine, rack_dc_plan as plan_of, rack_loudest as loudest,
        rack_out_level as level, rack_play as play, settle_browser as settle, sfz_library,
        wav_stereo_i16_bytes,
    };

    /// A DC part whose script loads a high-pass into insert 0 in `on init`
    /// and empties the slot again from `on note`, as Shreddage loads an EQ.
    fn effect_loading(store: &mut Store) -> Box<Engine> {
        let plan = effect_plan(store, 7, 0);
        Box::new(Engine::new(Arc::new(plan), store.client(), RATE))
    }

    /// A part's plan whose script loads effect type `init` (7, a high-pass;
    /// 0 empties) into insert slot 0 in `on init` and `note` on each note.
    fn effect_plan(store: &mut Store, init: u16, note: u16) -> Plan {
        use kontra_engine::ir;
        let mut plan = plan_of(store, 0.5);
        plan.inserts = vec![None];
        let high = ir::Filter {
            pass: ir::Pass::High,
            hz: 10_000.0,
            stages: 1,
            ladder: None,
            damping: [2.0; 3],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        };
        let ty = |id, effect| ir::SlotType {
            id,
            subtype: false,
            reads: 0,
            kind: id,
            effect,
            laws: Vec::new().into(),
            model: None,
        };
        let effect = super::support::fx(ir::EffectKind::Filter(high));
        plan.slot_shapes.types = vec![ty(0, None), ty(7, Some(effect))];
        let script = kontra_ksp::compile(
            &format!(
                "on init
                declare $a
                $a := set_engine_par($ENGINE_PAR_EFFECT_TYPE, {init}, -1, 0, 1)
            end on
            on note
                $a := set_engine_par($ENGINE_PAR_EFFECT_TYPE, {note}, -1, 0, 1)
            end on"
            ),
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        plan
    }

    /// A preset recalled by restarting the part's engine keeps the effects its
    /// script loaded since the part loaded: the restart's plan has them.
    #[test]
    fn a_restarted_recall_keeps_the_effects_a_script_loaded_after_init() {
        let (mut rack, mut audio) = rack();
        let plan = Arc::new(effect_plan(rack.store_mut(), 0, 7));
        let engine = Box::new(Engine::new(
            Arc::clone(&plan),
            rack.store_mut().client(),
            RATE,
        ));
        let base = Some(std::path::PathBuf::from("dc.nki"));
        let p = Part {
            path: base.clone(),
            source: base,
            plan: Some(plan),
            ..part("a")
        };
        rack.install(0, engine, p);
        play(&mut audio, &[(0, note(0))]);
        rack.tick();
        let high = |rack: &Rack| {
            let p = rack.parts()[0].as_ref().unwrap();
            let slot = p
                .plan
                .as_ref()
                .and_then(|plan| plan.inserts.first().cloned());
            (p.slot_types.clone(), slot.flatten().is_some())
        };
        // Type 7 is the plan's second slot type.
        let loaded = vec![(kontra_engine::ir::RackAt::Inserts, 0, 1)];
        assert_eq!(high(&rack).0, loaded, "the note's load is recorded");
        let preset = kontra_host::instrument::Preset {
            name: "b".into(),
            base: "dc.nki".into(),
            saved: Vec::new(),
            effects: false,
        };
        assert!(rack.recall(0, &preset, None));
        assert_eq!(high(&rack), (loaded, true), "the restart's plan has it");
    }

    #[test]
    fn an_effect_type_a_script_loads_is_built_off_audio_swapped_in_and_saved() {
        let (mut rack, mut audio) = rack();
        let e = effect_loading(rack.store_mut());
        rack.install(
            0,
            e,
            Part {
                path: Some("dc.nki".into()),
                ..part("a")
            },
        );
        // The high-pass from init holds the DC back; the note asks to empty it.
        let [held, _] = play(&mut audio, &[(0, note(0))]);
        assert!(held.abs() < 1e-3, "the init high-pass is not in: {held}");
        rack.tick();
        let [open, _] = play(&mut audio, &[]);
        assert!(
            (open - 0.5).abs() < 1e-3,
            "the emptied slot did not swap in: {open}"
        );
        let p = rack.parts()[0].as_ref().unwrap();
        assert_eq!(p.slot_types, [(kontra_engine::ir::RackAt::Inserts, 0, 0)]);
        // The old unit comes back to be freed here; the save carries the type.
        rack.tick();
        let saved = rack.save();
        let json = saved.write();
        assert_eq!(kontra_host::state::Saved::read(&json), saved);
        assert_eq!(saved.parts[0].slot_types.len(), 1, "{json}");
    }

    /// A part whose insert convolves with a unit response until its note-on script
    /// loads the plan's response "half" from `wav`, written as `name`; returns
    /// the rack after that note's block, the convolver still on the unit.
    fn loading_response(wav: &[u8], name: &str) -> (Rack, RackAudio) {
        use kontra_engine::{Response, ir};
        let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::write(&file, wav).unwrap();
        let (mut rack, mut audio) = rack();
        let mut plan = plan_of(rack.store_mut(), 0.5);
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Convolution {
            impulse: 0,
        }))];
        plan.impulses = vec![Some(Response {
            left: vec![1.0],
            right: vec![1.0],
        })];
        let law = ir::Impulse {
            sample: 0,
            reverse: false,
            normalize: None,
            predelay_ms: 0.0,
            cuts: None,
            envelope: None,
            mix: None,
            size: [1.0, 1.0],
            length: 1.0,
            window_whole: false,
            rate_divisor: 1.0,
            er_lr_boundary: None,
        };
        plan.impulse_laws = vec![("room".into(), law)];
        let sample = ir::Sample {
            name: "Half.wav".into(),
            file,
            offset: 0,
            len: None,
            channels: 0,
            frames: 0,
            rate: 0,
            keystream: None,
            raw: None,
        };
        plan.responses = vec![("half".into(), sample)];
        let script = kontra_ksp::compile(
            "on note
            load_ir_sample(\"Half.ncw\", 0, $NI_INSERT_BUS)
        end on",
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let plan = Arc::new(plan);
        let e = Box::new(Engine::new(
            Arc::clone(&plan),
            rack.store_mut().client(),
            RATE,
        ));
        let info = Part {
            path: Some("ir.nki".into()),
            plan: Some(plan),
            ..part("a")
        };
        rack.install(0, e, info);
        let [room, _] = play(&mut audio, &[(0, note(0))]);
        assert!((room - 0.5).abs() < 1e-3, "{room}");
        (rack, audio)
    }

    /// A recall reloads the response a script put into a convolution it made
    /// itself (no response yet, `Impulse::NONE`), prepared as a fresh one.
    #[test]
    fn a_recall_reloads_a_response_into_a_script_made_convolution() {
        use kontra_engine::ir;
        let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("rack-none.wav");
        std::fs::write(&file, half_wav()).unwrap();
        let (mut rack, _audio) = rack();
        let mut plan = plan_of(rack.store_mut(), 0.5);
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Convolution {
                impulse: ir::Impulse::NONE,
            },
            bypass: false,
            output: 1.0,
            dry: 1.0,
        })];
        plan.responses = vec![(
            "half".into(),
            ir::Sample {
                name: "Half.wav".into(),
                file,
                offset: 0,
                len: None,
                channels: 0,
                frames: 0,
                rate: 0,
                keystream: None,
                raw: None,
            },
        )];
        assert!(plan.load_response(ir::RackAt::Inserts, 0, "Half", RATE));
        let Some(Some(ir::Effect {
            kind: ir::EffectKind::Convolution { impulse },
            ..
        })) = plan.inserts.first()
        else {
            panic!("no convolution");
        };
        assert_eq!(*impulse, 0);
        assert_eq!(plan.impulse_laws[0].1, plan.slot_shapes.fresh_impulse());
    }

    fn half_wav() -> Vec<u8> {
        wav_stereo_i16_bytes(RATE, &[[16_384, 16_384]])
    }

    #[test]
    fn a_response_a_script_loads_later_is_decoded_off_audio_swapped_in_and_saved() {
        use kontra_engine::ir;
        let (mut rack, mut audio) = loading_response(&half_wav(), "rack-half.wav");
        rack.tick();
        let [half, _] = play(&mut audio, &[]);
        assert!(
            (half - 0.25).abs() < 1e-3,
            "the response did not swap in: {half}"
        );
        let p = rack.parts()[0].as_ref().unwrap();
        assert_eq!(p.slot_responses, [(ir::RackAt::Inserts, 0, "half".into())]);
        assert!(p.slot_types.is_empty(), "a response is no type");
        rack.tick();
        let saved = rack.save();
        let json = saved.write();
        assert_eq!(kontra_host::state::Saved::read(&json), saved);
        assert_eq!(saved.parts[0].slot_responses[0].name, "half", "{json}");
        // The file goes bad: a second load fails, the slot and the save keep "half".
        let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("rack-half.wav");
        std::fs::write(file, b"not a wav").unwrap();
        play(&mut audio, &[(0, note(0))]);
        rack.tick();
        // Two held notes through "half"; the unit room would give 1.0.
        let [still, _] = play(&mut audio, &[]);
        assert!((still - 0.5).abs() < 1e-3, "{still}");
        rack.tick();
        assert_eq!(rack.save(), saved);
    }

    #[test]
    fn a_response_that_fails_to_decode_keeps_the_slot_and_is_not_saved() {
        let (mut rack, mut audio) = loading_response(b"not a wav", "rack-bad.wav");
        rack.tick();
        let [out, _] = play(&mut audio, &[]);
        assert!((out - 0.5).abs() < 1e-3, "the slot changed: {out}");
        let p = rack.parts()[0].as_ref().unwrap();
        assert!(p.slot_responses.is_empty() && p.slot_types.is_empty());
        rack.tick();
        assert!(rack.save().parts[0].slot_responses.is_empty());
    }

    /// A Lua script's state comes back on reload even when restoring it waits:
    /// `onLoad` here, as UVI's layer loads do, finishes in a task after a
    /// `wait`. The save must hold what the task set, not what was there before.
    #[test]
    fn a_lua_state_restored_after_a_wait_saves_as_restored() {
        use kontra_engine::ir;
        let source = r#"
        local layer = "default"
        function onSave() return {layer = layer} end
        function onLoad(data) run(function() wait(50) layer = data.layer end) end
    "#;
        let instrument = |saved: Vec<String>| ir::Instrument {
            scripts: vec![ir::Script {
                name: "state".into(),
                slot: 0,
                dialect: ir::Dialect::Lua,
                source: source.into(),
                saved,
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            }],
            ..ir::Instrument::DEFAULT
        };
        let state = |rack: &Rack| {
            let saved = rack.saved_scripts(0);
            saved[0].iter().find(|s| s.starts_with("__state=")).cloned()
        };
        let saved = vec![r#"__state={["layer"]="chosen",}"#.to_owned()];
        let (mut rack, mut audio) = rack();
        rack.load_ir(0, instrument(saved.clone()), None).unwrap();
        // A save asked for every block, over 200 ms: the wait ends inside it.
        for _ in 0..40 {
            rack.tick();
            audio.process(BLOCK, &[]);
        }
        rack.tick();
        assert_eq!(state(&rack), Some(saved[0].clone()));
    }

    /// A million-cell persistent array is captured a budget of cells a block,
    /// never all in one; an idle script is not read again, and what a callback
    /// wrote reaches the save once the next capture is read.
    #[test]
    fn a_big_persistent_array_is_captured_over_blocks_and_saves_what_changed() {
        use kontra_engine::ir;
        let source = "on init
            declare %big[100000]
            make_persistent(%big)
            %big[99999] := 7
        end on
        on note
            %big[99999] := %big[99999] + 1
        end on";
        let instrument = ir::Instrument {
            scripts: vec![super::support::ksp_ir_script(0, source)],
            ..ir::Instrument::DEFAULT
        };
        let (mut rack, mut audio) = rack();
        rack.load_ir(0, instrument, None).unwrap();
        let last = |rack: &Rack| {
            let saved = rack.saved_scripts(0).concat();
            let big = saved.into_iter().find(|s| s.starts_with("%big "));
            big.and_then(|b| b.rsplit(' ').next().map(str::to_owned))
        };
        // Blocks until a capture is back: 100,000 cells at 128 a frame of a
        // 256-frame block take four.
        let captured = |rack: &mut Rack, audio: &mut RackAudio| {
            rack.tick();
            let before = last(rack);
            (1..=20)
                .find(|_| {
                    audio.process(BLOCK, &[]);
                    rack.tick();
                    last(rack) != before
                })
                .unwrap_or(0)
        };
        assert_eq!(captured(&mut rack, &mut audio), 4);
        assert_eq!(last(&rack).as_deref(), Some("7"));
        // Idle, the next capture reads nothing: back after one block.
        rack.tick();
        audio.process(BLOCK, &[]);
        rack.tick();
        assert_eq!(last(&rack).as_deref(), Some("7"));
        audio.process(BLOCK, &[(0, note(0))]);
        for _ in 0..8 {
            rack.tick();
            audio.process(BLOCK, &[]);
        }
        rack.tick();
        assert_eq!(last(&rack).as_deref(), Some("8"), "the note's write");
    }

    /// An instrument read from "a.nki" whose one script keeps `$knob` and
    /// counts, in `$marker`, init (5) and each persistence-changed (+1); its
    /// snapshot type is `kind`, its saved values `saved`. It does not call
    /// `read_persistent_var` there: Kontakt rejects it outside on init
    /// (conformance `place_read_persistent_var_pc`); the recalled value has landed.
    fn snapshot_of(kind: u8, saved: &[&str]) -> kontra_engine::ir::Instrument {
        use kontra_engine::ir;
        let source = format!(
            "on init
            set_snapshot_type({kind})
            declare ui_knob $knob (0, 127, 1)
            make_persistent($knob)
            declare $marker
            make_persistent($marker)
            $marker := 5
        end on
        on persistence_changed
            $marker := $marker + 1
        end on"
        );
        ir::Instrument {
            source_path: Some("a.nki".into()),
            scripts: vec![ir::Script {
                name: "s".into(),
                slot: 0,
                dialect: ir::Dialect::Ksp,
                source,
                saved: saved.iter().map(|&s| s.to_owned()).collect(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            }],
            ..ir::Instrument::DEFAULT
        }
    }

    /// Part 0's saved script values, as of a capture taken now.
    fn saved_now(rack: &mut Rack, audio: &mut RackAudio) -> Vec<String> {
        // A recall lends the engine and takes it back over a round of its own.
        for _ in 0..2 {
            rack.tick();
            audio.process(BLOCK, &[]);
        }
        rack.tick();
        rack.saved_scripts(0).concat()
    }

    /// KSP manual, `set_snapshot_type`: type 1 recalls without `on init` (the
    /// running script keeps its state), type 0 runs `on init` again; both run
    /// `on persistence_changed` after the values land, and both stop the part
    /// (a new generation). Neither reads or prepares the instrument again.
    #[test]
    fn a_snapshot_recalls_into_the_loaded_instrument_as_its_type_asks() {
        for (kind, marker, rebuilt) in [(1, "$marker 7", false), (0, "$marker 6", true)] {
            let (mut rack, mut audio) = rack();
            rack.load_ir(0, snapshot_of(kind, &[]), Some("a.nki".into()))
                .unwrap();
            audio.process(BLOCK, &[]);
            let p = rack.parts()[0].as_ref().unwrap();
            let (generation, plan) = (p.script.generation(), p.plan.clone().unwrap());
            let preset = kontra_host::instrument::Preset {
                name: "b".into(),
                base: "a.nki".into(),
                saved: vec![vec!["$knob 42".into()]],
                effects: false,
            };
            assert!(rack.recall(0, &preset, Some(std::path::Path::new("b.nksn"))));
            let saved = saved_now(&mut rack, &mut audio);
            let p = rack.parts()[0].as_ref().unwrap();
            assert!(
                saved.contains(&"$knob 42".to_owned()),
                "type {kind}: {saved:?}"
            );
            assert!(saved.contains(&marker.to_owned()), "type {kind}: {saved:?}");
            assert_eq!(p.path.as_deref(), Some(std::path::Path::new("b.nksn")));
            assert_ne!(p.script.generation(), generation, "type {kind}");
            // The plan is kept or copied, never prepared again from the file.
            let same = Arc::ptr_eq(p.plan.as_ref().unwrap(), &plan);
            assert_eq!(same, !rebuilt, "type {kind}");
            // The next snapshot recalls as well.
            assert!(rack.recall(0, &preset, None), "type {kind}: second recall");
        }
    }

    /// A native recall (a snapshot with effects) restarts from the base plan:
    /// base instrument-persistent values the snapshot does not save must stay
    /// (GGD Modern & Massive keeps its page/view state that way; losing it hid
    /// the whole drum page after picking a snapshot).
    #[test]
    fn a_native_recall_keeps_base_instrument_persistent_values() {
        use kontra_engine::ir;
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tools/kontakt-reference/scenarios/cutoff_mod.nki"
        );
        let fixture = std::path::Path::new(fixture);
        // anti-slop:allow-silent-return optional local reference fixture (absent in public mirror)
        if !fixture.is_file() {
            return;
        }
        let source = "on init
            set_snapshot_type(1)
            declare $view := 1
            make_instr_persistent($view)
            declare $knob := 1
            make_persistent($knob)
        end on
        on persistence_changed
        end on";
        let inst = ir::Instrument {
            source_path: Some("a.nki".into()),
            scripts: vec![ir::Script {
                name: "s".into(),
                slot: 0,
                dialect: ir::Dialect::Ksp,
                source: source.into(),
                saved: vec!["$view 3".into(), "$knob 1".into()],
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            }],
            ..ir::Instrument::DEFAULT
        };
        let (mut rack, mut audio) = self::rack();
        rack.load_ir(0, inst, Some("a.nki".into())).unwrap();
        audio.process(BLOCK, &[]);
        let generation = rack.parts()[0].as_ref().unwrap().script.generation();
        let preset = kontra_host::instrument::Preset {
            name: "b".into(),
            base: "a.nki".into(),
            // The snapshot saves only its own persistent variable; `$view` is
            // instrument-persistent in the base.
            saved: vec![vec!["$knob 42".into()]],
            effects: true,
        };
        assert!(rack.recall(0, &preset, Some(fixture)));
        let mut landed = false;
        for _ in 0..200 {
            rack.tick();
            audio.process(BLOCK, &[]);
            if rack.parts()[0].as_ref().unwrap().script.generation() != generation {
                landed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(landed, "native recall installs");
        let saved = saved_now(&mut rack, &mut audio);
        assert!(saved.contains(&"$knob 42".to_owned()), "{saved:?}");
        assert!(
            saved.contains(&"$view 3".to_owned()),
            "base persistent value kept: {saved:?}"
        );
    }

    /// A snapshot that saves effects is rebuilt off the rack and installed
    /// with them (here an instrument in the repo stands in for its file: its
    /// effects are what a recall reads), and any later recall supersedes one
    /// still being made: the part ends on the later pick.
    #[test]
    fn a_native_recall_installs_its_effects_and_a_later_recall_supersedes_it() {
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tools/kontakt-reference/scenarios/cutoff_mod.nki"
        );
        let fixture = std::path::Path::new(fixture);
        // anti-slop:allow-silent-return optional local reference fixture (absent in public mirror)
        if !fixture.is_file() {
            return;
        }
        let preset = |knob: &str, effects| kontra_host::instrument::Preset {
            name: "b".into(),
            base: "a.nki".into(),
            saved: vec![vec![format!("$knob {knob}")]],
            effects,
        };
        let inserts = |rack: &Rack| {
            let p = rack.parts()[0].as_ref().unwrap();
            p.plan.as_ref().unwrap().inserts.iter().flatten().count()
        };
        // Waits up to a second of ticks for the part's generation to move.
        let settled = |rack: &mut Rack, audio: &mut RackAudio, from: u64| {
            for _ in 0..200 {
                rack.tick();
                audio.process(BLOCK, &[]);
                if rack.parts()[0].as_ref().unwrap().script.generation() != from {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            false
        };
        let (mut rack, mut audio) = self::rack();
        rack.load_ir(0, snapshot_of(1, &[]), Some("a.nki".into()))
            .unwrap();
        audio.process(BLOCK, &[]);
        assert_eq!(inserts(&rack), 0);
        let generation = rack.parts()[0].as_ref().unwrap().script.generation();
        assert!(rack.recall(0, &preset("11", true), Some(fixture)));
        assert!(settled(&mut rack, &mut audio, generation), "it installs");
        assert!(inserts(&rack) > 0, "with the snapshot's effects");
        assert!(saved_now(&mut rack, &mut audio).contains(&"$knob 11".to_owned()));
        // A native recall, then a script-only one before it lands.
        let (mut rack, mut audio) = self::rack();
        rack.load_ir(0, snapshot_of(1, &[]), Some("a.nki".into()))
            .unwrap();
        audio.process(BLOCK, &[]);
        let generation = rack.parts()[0].as_ref().unwrap().script.generation();
        assert!(rack.recall(0, &preset("11", true), Some(fixture)));
        assert!(rack.recall(
            0,
            &preset("42", false),
            Some(std::path::Path::new("c.nksn"))
        ));
        // The script-only recall lands; the first never does.
        assert!(settled(&mut rack, &mut audio, generation));
        for _ in 0..50 {
            rack.tick();
            audio.process(BLOCK, &[]);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(inserts(&rack), 0, "the first never lands");
        let p = rack.parts()[0].as_ref().unwrap();
        assert_eq!(p.path.as_deref(), Some(std::path::Path::new("c.nksn")));
        assert!(saved_now(&mut rack, &mut audio).contains(&"$knob 42".to_owned()));
    }

    /// What a snapshot's effects report reaches the part they are installed
    /// in: here a snapshot whose file cannot be read lands its values and says
    /// why its effects are the base's.
    #[test]
    fn a_native_recall_reports_what_its_effects_could_not_carry() {
        let (mut rack, mut audio) = self::rack();
        rack.load_ir(0, snapshot_of(1, &[]), Some("a.nki".into()))
            .unwrap();
        audio.process(BLOCK, &[]);
        let generation = rack.parts()[0].as_ref().unwrap().script.generation();
        let preset = kontra_host::instrument::Preset {
            name: "b".into(),
            base: "a.nki".into(),
            saved: vec![vec!["$knob 9".into()]],
            effects: true,
        };
        assert!(rack.recall(0, &preset, Some(std::path::Path::new("/nowhere/b.nksn"))));
        for _ in 0..200 {
            rack.tick();
            audio.process(BLOCK, &[]);
            if rack.parts()[0].as_ref().unwrap().script.generation() != generation {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let p = rack.parts()[0].as_ref().unwrap();
        assert_ne!(p.script.generation(), generation, "it installs");
        let unread = p
            .diagnostics
            .iter()
            .any(|d| d.feature == "snapshot effects unread");
        assert!(unread, "{:?}", p.diagnostics);
    }

    /// A preset the player changed is saved as changed; picking a preset
    /// again (a recall) makes it the preset as saved.
    #[test]
    fn a_changed_preset_saves_as_changed_until_a_preset_is_picked() {
        let (mut rack, mut audio) = rack();
        rack.load_ir(0, snapshot_of(1, &[]), Some("a.nki".into()))
            .unwrap();
        audio.process(BLOCK, &[]);
        assert!(!rack.save().parts[0].modified, "a fresh load is the preset");
        rack.set_modified(0);
        assert!(rack.save().parts[0].modified);
        let preset = kontra_host::instrument::Preset {
            name: "b".into(),
            base: "a.nki".into(),
            saved: vec![vec!["$knob 42".into()]],
            effects: false,
        };
        assert!(rack.recall(0, &preset, Some(std::path::Path::new("b.nksn"))));
        assert!(
            !rack.save().parts[0].modified,
            "a picked preset is unchanged"
        );
    }

    /// A user preset renamed or deleted moves every part that plays it, by
    /// one path: renamed, they keep their changed mark; deleted, they play on
    /// as their base instrument, changed.
    #[test]
    fn a_renamed_or_deleted_user_preset_moves_every_part_playing_it() {
        use std::path::Path;
        let (mut rack, _audio) = rack();
        for part in [0, 1] {
            let instrument = snapshot_of(1, &[]);
            (rack.load_ir(part, instrument, Some("u/Mine.kontra".into()))).unwrap();
        }
        rack.set_modified(1);
        let playing = |rack: &Rack| {
            (rack.parts().iter().flatten())
                .map(|p| (p.path.clone().unwrap(), p.name.clone(), p.modified))
                .collect::<Vec<_>>()
        };
        rack.preset_moved(
            Path::new("u/Mine.kontra"),
            Some(Path::new("u/Yours.kontra")),
        );
        let yours = |modified| ("u/Yours.kontra".into(), "Yours".to_owned(), modified);
        assert_eq!(playing(&rack), [yours(false), yours(true)]);
        rack.preset_moved(Path::new("u/Yours.kontra"), None);
        // They keep the sound, named by their instrument, changed.
        let base = ("a.nki".into(), "a".to_owned(), true);
        assert_eq!(playing(&rack), [base.clone(), base]);
    }

    /// KSP manual (`save_array_str`, `load_array_str`): after `on init` both run
    /// asynchronously, then `on async_complete`; the file holds the array's
    /// name and its values, and a file naming another array loads nothing.
    /// Saves go to the rack's save folder, never into the library; a save that
    /// cannot be written reports 0. Only regular files no larger than a
    /// script resource are read.
    #[test]
    fn an_array_saved_by_path_loads_back_and_a_file_of_another_array_does_not() {
        use kontra_engine::ir;
        let scratch = TempDir::new("array-files");
        let dir = scratch.path().to_path_buf();
        std::fs::create_dir_all(dir.join("dir.nka")).unwrap();
        std::fs::write(dir.join("other.nka"), "%other\n7\n7\n7\n").unwrap();
        // Valid values, then (sparse) padding past the ceiling.
        std::fs::write(dir.join("huge.nka"), "%a\n4\n5\n6\n").unwrap();
        let huge = std::fs::OpenOptions::new()
            .write(true)
            .open(dir.join("huge.nka"));
        (huge.unwrap())
            .set_len(kontra_format_kontakt::RESOURCE_LIMIT + 1)
            .unwrap();
        let saves = dir.join("saves");
        let mine = saves.join(dir.strip_prefix("/").unwrap_or(&dir));
        std::fs::create_dir_all(&mine).unwrap();
        // A file where a save needs a folder: that save cannot be written.
        std::fs::write(mine.join("blocked.nka"), "").unwrap();
        let source = format!(
            "on init
            declare %a[3] := (1, 2, 3)
            declare $step
            declare $id
            declare $result
            make_persistent($result)
        end on
        on note
            $id := save_array_str(%a, \"{0}/a.nka\")
        end on
        on async_complete
            select $step
                case 0
                    $result := $NI_ASYNC_EXIT_STATUS
                    %a[0] := 9
                    %a[1] := 9
                    %a[2] := 9
                    $id := load_array_str(%a, \"{0}/a.nka\")
                case 1
                    $result := $result * 1000 + %a[0] * 100 + %a[1] * 10 + %a[2]
                    $id := load_array_str(%a, \"{0}/other.nka\")
                case 2
                    $result := $result * 10 + $NI_ASYNC_EXIT_STATUS + %a[0] - 1
                    $id := save_array_str(%a, \"{0}/blocked.nka/a.nka\")
                case 3
                    $result := $result * 10 + $NI_ASYNC_EXIT_STATUS
                    $id := load_array_str(%a, \"{0}/huge.nka\")
                case 4
                    $result := $result * 10 + $NI_ASYNC_EXIT_STATUS + %a[0] - 1
                    $id := load_array_str(%a, \"{0}/dir.nka\")
                case 5
                    $result := $result * 10 + $NI_ASYNC_EXIT_STATUS
            end select
            inc($step)
        end on",
            dir.display()
        );
        let instrument = ir::Instrument {
            scripts: vec![ir::Script {
                name: "s".into(),
                slot: 0,
                dialect: ir::Dialect::Ksp,
                source,
                saved: Vec::new(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            }],
            ..ir::Instrument::DEFAULT
        };
        let (mut rack, mut audio) = rack();
        rack.set_saves(saves.clone());
        rack.load_ir(0, instrument, None).unwrap();
        audio.process(BLOCK, &[(0, note(0))]);
        for _ in 0..16 {
            rack.tick();
            audio.process(BLOCK, &[]);
        }
        let saved = saved_now(&mut rack, &mut audio);
        let written = std::fs::read_to_string(mine.join("a.nka"));
        assert_eq!(written.unwrap(), "%a\n1\n2\n3\n");
        assert!(
            !dir.join("a.nka").exists(),
            "a save never writes the library"
        );
        // Saved 1; loaded back 123; wrong name 0; unwritable 0; huge 0; dir 0.
        assert!(saved.contains(&"$result 11230000".to_owned()), "{saved:?}");
    }

    /// KSP manual (`save_midi_file`, `load_midi_file`, `on async_complete`):
    /// outside `on init` both run asynchronously and report through
    /// `$NI_ASYNC_EXIT_STATUS`. A save writes the MIDI object into the rack's
    /// save folder (never the library); `load_midi_file` replaces the object
    /// with the file's events.
    #[test]
    fn a_midi_object_saves_and_a_midi_file_loads_after_init() {
        use kontra_engine::midi_file::{Area, Event, Smf, write};
        let scratch = TempDir::new("midi-files");
        let dir = scratch.path().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        let smf = Smf {
            events: vec![Event {
                command: 0x90,
                byte1: 64,
                byte2: 100,
                length: 240,
                ..Event::default()
            }],
            division: 480,
            tracks: 1,
            area: Area::WHOLE,
        };
        std::fs::write(dir.join("in.mid"), write(&smf).unwrap()).unwrap();
        let saves = dir.join("saves");
        let mine = saves.join(dir.strip_prefix("/").unwrap_or(&dir));
        std::fs::create_dir_all(&mine).unwrap();
        let source = format!(
            "on init
            declare $step
            declare $id
            declare $result
            make_persistent($result)
            mf_set_buffer_size(4)
        end on
        on note
            $id := mf_insert_event(0, 0, $MIDI_COMMAND_NOTE_ON, 60, 100)
            $id := save_midi_file(\"{0}/out.mid\")
        end on
        on async_complete
            select $step
                case 0
                    $result := $NI_ASYNC_EXIT_STATUS
                    $id := load_midi_file(\"{0}/in.mid\")
                case 1
                    mf_get_first(-1)
                    $result := $result * 10 + $NI_ASYNC_EXIT_STATUS
                    $result := $result * 1000 + mf_get_byte_one()
            end select
            inc($step)
        end on",
            dir.display()
        );
        let (mut rack, mut audio) = rack();
        rack.set_saves(saves.clone());
        let instrument = scripted(&dir.join("i.nki"), kontra_engine::ir::Dialect::Ksp, &source);
        rack.load_ir(0, instrument, None).unwrap();
        audio.process(BLOCK, &[(0, note(0))]);
        run(&mut rack, &mut audio, 16);
        let saved = saved_now(&mut rack, &mut audio);
        let written =
            std::fs::read(mine.join("out.mid")).expect("the save lands in the save folder");
        let back = kontra_engine::midi_file::read(&written).expect("a MIDI file");
        assert!(
            back.events
                .iter()
                .any(|e| e.command == 0x90 && e.byte1 == 60)
        );
        assert!(
            !dir.join("out.mid").exists(),
            "a save never writes the library"
        );
        // Saved 1, loaded 1, the loaded file's note 64.
        assert!(saved.contains(&"$result 11064".to_owned()), "{saved:?}");
    }

    /// Some blocks and ticks, for a script's waits and the control side.
    fn run(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) {
        for _ in 0..blocks {
            rack.tick();
            audio.process(BLOCK, &[]);
        }
    }

    /// An instrument at `source` with one script.
    fn scripted(
        source: &std::path::Path,
        dialect: kontra_engine::ir::Dialect,
        code: &str,
    ) -> kontra_engine::ir::Instrument {
        use kontra_engine::ir;
        ir::Instrument {
            source_path: Some(source.to_owned()),
            scripts: vec![ir::Script {
                name: "s".into(),
                slot: 0,
                dialect,
                source: code.to_owned(),
                saved: Vec::new(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            }],
            ..ir::Instrument::DEFAULT
        }
    }

    /// `save_array(%a, 0)` and `load_array(%a, 0)` ask for a file: the editor
    /// asks the player ([`Rack::pick`]) among the instrument's own saves, and
    /// the answer goes on as a save or load by path under them.
    #[test]
    fn an_array_saved_by_dialog_loads_back_from_the_file_picked() {
        use kontra_engine::ir;
        let scratch = TempDir::new("array-dialog");
        let saves = scratch.path().join("saves");
        let source = scratch.path().join("lib/x.nki");
        let code = "on init
            declare %perf[2] := (4, 5)
            declare $step
            declare $id
            declare $result
            make_persistent($result)
        end on
        on note
            $id := save_array(%perf, 0)
        end on
        on async_complete
            if ($step = 0)
                %perf[0] := 0
                $id := load_array(%perf, 0)
            else
                $result := $NI_ASYNC_EXIT_STATUS * 100 + %perf[0] * 10 + %perf[1]
            end if
            inc($step)
        end on";
        let (mut rack, mut audio) = rack();
        rack.set_saves(saves.clone());
        rack.load_ir(0, scripted(&source, ir::Dialect::Ksp, code), None)
            .unwrap();
        audio.process(BLOCK, &[(0, note(0))]);
        run(&mut rack, &mut audio, 4);
        let pick = rack.pick().expect("the save asks for a file");
        assert!(pick.save && pick.names.is_empty(), "{pick:?}");
        rack.picked(Some("Mine"));
        run(&mut rack, &mut audio, 4);
        let pick = rack.pick().expect("the load asks for a file");
        assert_eq!((pick.save, pick.names), (false, vec!["Mine".to_owned()]));
        rack.picked(Some("Mine"));
        let saved = saved_now(&mut rack, &mut audio);
        let own = saves.join(source.strip_prefix("/").unwrap_or(&source));
        let written = std::fs::read_to_string(own.join("Mine.nka"));
        assert_eq!(written.unwrap(), "%perf\n4\n5\n");
        assert!(saved.contains(&"$result 145".to_owned()), "{saved:?}");
    }

    /// A UVI script's own presets: `browseForFile` asks the editor, `saveState`
    /// is written under the instrument's saves, and a later load of the
    /// instrument reads it back as the bank's own file.
    #[test]
    fn a_script_preset_saved_to_disk_loads_after_a_reload() {
        use kontra_engine::ir;
        let scratch = TempDir::new("script-presets");
        let saves = scratch.path().join("saves");
        let source = scratch.path().join("lib/x.uvip");
        let code = r#"
        local air = Knob('air', 0, 0, 100)
        function onNote(e)
            browseForFile('save', 'Save', '', '*.VHFPreset', function(t)
                air.value = 40
                saveState(t.result)
            end)
        end"#;
        let (mut rack, mut audio) = rack();
        rack.set_saves(saves.clone());
        rack.load_ir(0, scripted(&source, ir::Dialect::Lua, code), None)
            .unwrap();
        audio.process(BLOCK, &[(0, note(0))]);
        run(&mut rack, &mut audio, 4);
        let pick = rack.pick().expect("browseForFile asks for a file");
        assert!(pick.save, "{pick:?}");
        rack.picked(Some("Mine"));
        run(&mut rack, &mut audio, 40);
        let own = saves.join(source.strip_prefix("/").unwrap_or(&source));
        let written = std::fs::read_to_string(own.join("Mine.VHFPreset")).expect("written");
        assert!(written.contains(r#"["air"]=40"#), "{written}");
        // Loaded again, the script opens the preset it saved.
        let reload =
            "local air = Knob('air', 0, 0, 100)\nfunction onInit() loadState('Mine.VHFPreset') end";
        rack.load_ir(0, scripted(&source, ir::Dialect::Lua, reload), None)
            .unwrap();
        let saved = saved_now(&mut rack, &mut audio);
        assert!(saved.iter().any(|e| e == "air=40"), "{saved:?}");
    }

    /// An install fades out the engine it replaces instead of cutting its
    /// sound dead, a second install before that fade ends keeps it fading, and
    /// the faded engines are freed off audio.
    #[test]
    fn an_install_fades_out_the_engine_it_replaces() {
        let (mut rack, mut audio) = rack();
        let a = engine(rack.store_mut(), 0.25);
        rack.install(0, a, part("a"));
        let [before, _] = play(&mut audio, &[(0, note(0))]);
        let silent = engine(rack.store_mut(), 0.0);
        rack.install(0, silent, part("b"));
        let again = engine(rack.store_mut(), 0.0);
        rack.install(0, again, part("c"));
        audio.process(BLOCK, &[]);
        let fading = level(&audio, 0);
        assert!(fading > 0.0 && fading < before, "{before} → {fading}");
        let [after, _] = play(&mut audio, &[]);
        assert!(after.abs() < 1e-6, "{after}");
        rack.tick();
    }

    /// A rack with no save folder (a test, a tool) writes nothing: a script's
    /// save reports 0 and no file appears anywhere.
    #[test]
    fn a_rack_without_a_save_folder_writes_nothing() {
        use kontra_engine::ir;
        let scratch = TempDir::new("no-saves");
        let at = scratch.path().join("a.nka");
        let source = format!(
            "on init
            declare %a[1] := (4)
            declare $id
            declare $status := 9
            make_persistent($status)
        end on
        on note
            $id := save_array_str(%a, \"{}\")
        end on
        on async_complete
            $status := $NI_ASYNC_EXIT_STATUS
        end on",
            at.display()
        );
        let instrument = ir::Instrument {
            scripts: vec![ir::Script {
                name: "s".into(),
                slot: 0,
                dialect: ir::Dialect::Ksp,
                source,
                saved: Vec::new(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            }],
            ..ir::Instrument::DEFAULT
        };
        let (mut rack, mut audio) = rack();
        rack.load_ir(0, instrument, None).unwrap();
        audio.process(BLOCK, &[(0, note(0))]);
        for _ in 0..4 {
            rack.tick();
            audio.process(BLOCK, &[]);
        }
        let saved = saved_now(&mut rack, &mut audio);
        assert!(saved.contains(&"$status 0".to_owned()), "{saved:?}");
        assert!(!at.exists(), "nothing written next to the path");
    }
    /// What an array loaded in `on init` holds after a save and a reload, its
    /// files changed in between (KSP manual, `load_array`, `load_array_str`,
    /// `read_persistent_var`): `load_array` makes its array persistent, so the
    /// saved values win unless `read_persistent_var` came before the load;
    /// `load_array_str` does not, so the file wins, even over a copy an older
    /// KONTRA saved. A text array saves each value on a line ended by a newline.
    #[test]
    fn arrays_loaded_in_init_reload_from_the_save_or_their_file() {
        use kontra_engine::ir;
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
        let source = format!(
            "on init
            declare !names[2]
            declare %plain[2]
            declare %shipped[2]
            declare %fresh[2]
            declare @seen
            declare $n
            make_persistent(@seen)
            make_persistent(!names)
            $n := load_array_str(!names, \"{0}/reload_names.nka\")
            $n := load_array_str(%plain, \"{0}/reload_plain.nka\")
            $n := load_array(%shipped, 2)
            read_persistent_var(%fresh)
            $n := load_array(%fresh, 2)
        end on
        on persistence_changed
            @seen := !names[0] & \" \" & !names[1] & \" \" & %plain[0] & \" \" & %plain[1]
            @seen := @seen & \" \" & %shipped[0] & \" \" & %shipped[1]
            @seen := @seen & \" \" & %fresh[0] & \" \" & %fresh[1]
        end on",
            dir.display()
        );
        let load = |names: &str, plain: &str, shipped: &str, fresh: &str, saved: Vec<String>| {
            std::fs::write(dir.join("reload_names.nka"), format!("!names\n{names}\n")).unwrap();
            std::fs::write(dir.join("reload_plain.nka"), format!("%plain\n{plain}\n")).unwrap();
            let data = |name: &str, values: &str| {
                let file = format!("%{name}\n{values}\n");
                (name.to_owned(), file.into_bytes())
            };
            let instrument = ir::Instrument {
                scripts: vec![ir::Script {
                    name: "s".into(),
                    slot: 0,
                    dialect: ir::Dialect::Ksp,
                    source: source.clone(),
                    saved,
                    data: vec![data("shipped", shipped), data("fresh", fresh)],
                    links: Vec::new(),
                    container: None,
                    player: false,
                    midi_channel: None,
                }],
                ..ir::Instrument::DEFAULT
            };
            let (mut rack, mut audio) = rack();
            rack.load_ir(0, instrument, None).unwrap();
            audio.process(BLOCK, &[]);
            saved_now(&mut rack, &mut audio)
        };
        let has = |saved: &[String], entry: &str| {
            assert!(saved.iter().any(|s| s == entry), "{entry:?} in {saved:?}");
        };

        let mut saved = load("first\nsecond", "3\n4", "5\n6", "7\n8", Vec::new());
        has(&saved, "@seen first second 3 4 5 6 7 8");
        has(&saved, "!names first\nsecond\n");
        has(&saved, "%shipped 5 6");
        assert!(saved.iter().all(|s| !s.starts_with("%plain ")), "{saved:?}");

        saved.push("%plain 1 2".into());
        let saved = load("new\nnewer", "30\n40", "50\n60", "70\n80", saved);
        has(&saved, "@seen first second 30 40 5 6 70 80");
    }

    /// A callback's `set_zone_par` calls reach the control side as one batch,
    /// are applied together to the part's plan off the audio thread, and swap
    /// in: the held note's zone left its group and fades, the next note-on plays
    /// the zone through its new group (gain 2) at its new key.
    #[test]
    fn a_callbacks_zone_edits_apply_together_off_audio_and_swap_in() {
        let (mut rack, mut audio) = rack();
        let store = rack.store_mut();
        let mut zones = plan_of(store, 0.5).zones;
        let mut other = zones[0].clone();
        (other.id, other.group, other.keys) = (1, 1, 100..=100);
        zones[0].keys = 60..=60;
        zones.push(other);
        let mut plan = Plan::new(zones, 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.groups[1].level.gain = 2.0;
        let script = kontra_ksp::compile(
            "on note
            if ($EVENT_NOTE = 60)
                set_zone_par(0, $ZONE_PAR_GROUP, 1)
                set_zone_par(0, $ZONE_PAR_LOW_KEY, 72)
                set_zone_par(0, $ZONE_PAR_HIGH_KEY, 72)
            end if
        end on",
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let plan = Arc::new(plan);
        let engine = Box::new(Engine::new(Arc::clone(&plan), store.client(), RATE));
        rack.install(
            0,
            engine,
            Part {
                plan: Some(plan),
                ..part("z")
            },
        );
        let [held, _] = play(&mut audio, &[(0, note(0))]);
        assert!((held - 0.5).abs() < 1e-3, "{held}");
        rack.tick();
        let p = rack.parts()[0].as_ref().unwrap();
        let zone = &p.plan.as_ref().unwrap().zones[0];
        assert_eq!((zone.group, zone.keys.clone()), (1, 72..=72));
        let [gone, _] = play(&mut audio, &[]);
        assert!(gone.abs() < 1e-4, "{gone}");
        let at = |key| match note(0) {
            Event::NoteOn {
                note,
                velocity,
                tune,
            } => Event::NoteOn {
                note: HostNote { key, ..note },
                velocity,
                tune,
            },
            e => e,
        };
        let [moved, _] = play(&mut audio, &[(0, at(72))]);
        assert!((moved - 1.0).abs() < 1e-3, "{moved}");
    }

    #[test]
    fn a_group_volume_a_knob_set_saves_and_reopens() {
        use kontra_engine::ir;
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("group-levels");
        let _ = std::fs::remove_dir_all(&dir);
        sfz_library(&dir, "");
        let sfz = dir.join("x.sfz");
        let mut instrument = kontra_host::instrument::read(&sfz).unwrap();
        instrument.scripts = vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: "on init
            declare ui_knob $mic(0, 1000000, 1)
            make_persistent($mic)
            set_engine_par($ENGINE_PAR_VOLUME, 0, 0, -1, -1)
        end on
        on ui_control ($mic)
            set_engine_par($ENGINE_PAR_VOLUME, $mic, 0, -1, -1)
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
        let levels = |rack: &mut Rack, audio: &mut RackAudio| {
            for _ in 0..8 {
                rack.tick();
                audio.process(BLOCK, &[]);
            }
            rack.save().parts[0].group_levels.clone().expect("levels")
        };
        let before = levels(&mut rack, &mut audio);
        rack.control(0, 0, None, 250_000.0, Default::default());
        let set = levels(&mut rack, &mut audio);
        assert_eq!(set.len(), before.len());
        assert!(
            (set[0][0] - before[0][0]).abs() > 0.01,
            "{before:?} {set:?}"
        );
        assert_eq!(set[0][1..], before[0][1..], "pan and tune keep");

        // Reopened, the group plays at the level the knob left.
        for gain in [set[0][0], 0.0] {
            let mut saved = rack.save();
            saved.parts[0].group_levels.as_mut().unwrap()[0][0] = gain;
            let saved = kontra_host::state::Saved::parse(&saved.write()).unwrap();
            let (mut again, mut audio) = self::rack();
            assert!(again.restore(&saved).is_empty());
            let back = levels(&mut again, &mut audio);
            assert!((back[0][0] - gain).abs() < 1e-5, "{gain}: {back:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Buttons switch an effect, and nothing in the script does it again at
    /// load (Noire's Reverb and Delay). The project keeps it, by name, and it
    /// sounds when the project reopens; what a note set is not kept, and a
    /// snapshot, whether it starts the scripts again or not, forgets it.
    #[test]
    fn an_effect_a_button_switched_saves_reopens_and_ends_with_a_snapshot() {
        use kontra_engine::ir;
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("effect-switch");
        let _ = std::fs::remove_dir_all(&dir);
        sfz_library(&dir, "");
        let gain = |level: f32| {
            Some(ir::Effect {
                kind: ir::EffectKind::Gain(level),
                bypass: true,
                output: 1.0,
                dry: 0.0,
            })
        };
        let play = |rack: &mut Rack, audio: &mut RackAudio| {
            for _ in 0..8 {
                rack.tick();
                audio.process(BLOCK, &[]);
            }
            audio.process(BLOCK, &[(0, note(0))]);
            let mut peak = 0.0f32;
            for _ in 0..8 {
                audio.process(BLOCK, &[]);
                for f in audio.output(0, BLOCK) {
                    peak = peak.max(f[0].abs());
                }
            }
            let off = Event::NoteOff(kontra_engine::HostPattern {
                port: 0,
                channel: 0,
                key: 60,
                id: -1,
                clap: true,
            });
            audio.process(BLOCK, &[(0, off)]);
            while audio.output(0, BLOCK).iter().any(|f| f[0].abs() > 1e-4) {
                audio.process(BLOCK, &[]);
            }
            for _ in 0..4 {
                rack.tick();
                audio.process(BLOCK, &[]);
            }
            rack.tick();
            peak
        };
        for kind in [0, 1] {
            let mut instrument = kontra_host::instrument::read(&dir.join("x.sfz")).unwrap();
            instrument.inserts = vec![gain(0.25), gain(1.0)];
            instrument.scripts = vec![ir::Script {
                name: "s".into(),
                slot: 0,
                dialect: ir::Dialect::Ksp,
                source: format!(
                    "on init
            set_snapshot_type({kind})
            declare ui_switch $on
            make_persistent($on)
        end on
        on ui_control ($on)
            wait(1)
            set_engine_par($ENGINE_PAR_EFFECT_BYPASS, 1 - $on, -1, 0, 1)
        end on
        on note
            set_engine_par($ENGINE_PAR_EFFECT_BYPASS, 0, -1, 1, 1)
        end on"
                ),
                saved: Vec::new(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            }];
            let file = dir.join(format!("x{kind}.kontra"));
            let spec = kontra_format_native::from_ir(&instrument, Some(&dir)).unwrap();
            std::fs::write(&file, kontra_format_native::to_binary(&spec).unwrap()).unwrap();

            let (mut first, mut audio) = rack();
            first.load(0, &file).unwrap();
            let off = play(&mut first, &mut audio);
            assert!(off > 0.0);
            assert_eq!(
                first.save().parts[0].engine_pars,
                [],
                "a note's own setting"
            );
            first.control(0, 0, None, 1.0, Default::default());
            let on = play(&mut first, &mut audio);
            assert!(on < off * 0.6, "the insert is on: {off} {on}");
            let saved = kontra_host::state::Saved::parse(&first.save().write()).unwrap();
            let kept: Vec<_> = (saved.parts[0].engine_pars.iter())
                .map(|p| (p.name.as_str(), p.at, p.value))
                .collect();
            assert_eq!(kept, [("$ENGINE_PAR_EFFECT_BYPASS", [-1, 0, 1], 0)]);

            let (mut again, mut audio) = rack();
            assert!(again.restore(&saved).is_empty());
            let reopened = play(&mut again, &mut audio);
            assert!((reopened - on).abs() < on * 0.05, "{on} {reopened}");
            assert_eq!(
                again.save().parts[0].engine_pars,
                saved.parts[0].engine_pars
            );

            let preset = kontra_host::instrument::Preset {
                name: "b".into(),
                base: file.clone(),
                saved: vec![vec!["$on 0".into()]],
                effects: false,
            };
            assert!(again.recall(0, &preset, None), "type {kind}");
            play(&mut again, &mut audio);
            assert_eq!(again.save().parts[0].engine_pars, [], "type {kind}");
            again.control(0, 0, None, 1.0, Default::default());
            play(&mut again, &mut audio);
            assert_eq!(
                again.save().parts[0].engine_pars,
                saved.parts[0].engine_pars,
                "type {kind}: the snapshot's own changes are kept"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An instrument whose buttons each switch an effect (a quarter of the
    /// level) on: one of the instrument, one of its only group, one of its
    /// second bus, and, two seconds late, the instrument's second.
    fn effect_buttons(dir: &std::path::Path) -> std::path::PathBuf {
        use kontra_engine::ir;
        let _ = std::fs::remove_dir_all(dir);
        sfz_library(dir, "");
        let gain = Some(ir::Effect {
            kind: ir::EffectKind::Gain(0.25),
            bypass: true,
            output: 1.0,
            dry: 0.0,
        });
        let mut instrument = kontra_host::instrument::read(&dir.join("x.sfz")).unwrap();
        instrument.inserts = vec![gain.clone(), gain.clone()];
        instrument.groups[0].inserts = vec![gain];
        let mut source = String::from("on init\n");
        for n in 0..4 {
            source += &format!("declare ui_switch $s{n}\nmake_persistent($s{n})\n");
        }
        source += "end on\n";
        for (n, wait, at) in [
            (0, "", "-1, 0, 1"),
            (1, "", "0, 0, -1"),
            (2, "", "-1, 0, $NI_BUS_OFFSET + 1"),
            (3, "wait(2000000)\n", "-1, 1, 1"),
        ] {
            source += &format!(
                "on ui_control ($s{n})\n{wait}set_engine_par($ENGINE_PAR_EFFECT_BYPASS, 1 - $s{n}, {at})\nend on\n"
            );
        }
        instrument.scripts = vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source,
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }];
        let file = dir.join("x.kontra");
        let spec = kontra_format_native::from_ir(&instrument, Some(dir)).unwrap();
        std::fs::write(&file, kontra_format_native::to_binary(&spec).unwrap()).unwrap();
        file
    }

    fn idle(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) {
        for _ in 0..blocks {
            rack.tick();
            audio.process(BLOCK, &[]);
        }
        rack.tick();
    }

    /// The level of a held note, which then ends.
    fn held_level(rack: &mut Rack, audio: &mut RackAudio) -> f32 {
        idle(rack, audio, 8);
        audio.process(BLOCK, &[(0, note(0))]);
        let mut peak = 0.0f32;
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
            peak = (audio.output(0, BLOCK).iter()).fold(peak, |p, f| p.max(f[0].abs()));
        }
        let off = Event::NoteOff(kontra_engine::HostPattern {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: true,
        });
        audio.process(BLOCK, &[(0, off)]);
        while audio.output(0, BLOCK).iter().any(|f| f[0].abs() > 1e-4) {
            audio.process(BLOCK, &[]);
        }
        idle(rack, audio, 8);
        peak
    }

    /// The level of `rack`'s project when it reopens.
    fn reopened(rack: &Rack) -> f32 {
        let saved = kontra_host::state::Saved::parse(&rack.save().write()).unwrap();
        let (mut again, mut audio) = self::rack();
        assert!(again.restore(&saved).is_empty());
        held_level(&mut again, &mut audio)
    }

    fn places(rack: &Rack) -> Vec<([i32; 3], i32)> {
        let part = &rack.save().parts[0];
        part.engine_pars.iter().map(|p| (p.at, p.value)).collect()
    }

    /// The mixer bypasses an effect a button switched on: the project reopens
    /// with it bypassed, until the button is used again.
    #[test]
    fn a_later_mixer_edit_and_not_the_button_before_it_is_what_reopens() {
        use kontra_protocol::mixer::{MixerRack, SlotEdit};
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("effect-mixer");
        let file = effect_buttons(&dir);
        for (button, at) in [(0, MixerRack::Inserts), (1, MixerRack::Group(0))] {
            let (mut rack, mut audio) = rack();
            rack.load(0, &file).unwrap();
            let plain = held_level(&mut rack, &mut audio);
            let about = |level: f32, by: f32| (level / (plain * by) - 1.0).abs() < 0.05;
            rack.control(0, 0, None, 1.0, Default::default());
            rack.control(0, 1, None, 1.0, Default::default());
            assert!(
                about(held_level(&mut rack, &mut audio), 1.0 / 16.0),
                "{at:?}"
            );
            rack.edit_slot(0, at, 0, SlotEdit::Bypass(true), 0);
            // No note follows: the project must not need one to keep it.
            idle(&mut rack, &mut audio, 8);
            let level_reopened = reopened(&rack);
            assert!(
                about(level_reopened, 0.25),
                "{at:?}: {plain} {level_reopened}"
            );
            assert_eq!(places(&rack).len(), 1, "{at:?}: the other button's stays");
            rack.control(0, button, None, 1.0, Default::default());
            idle(&mut rack, &mut audio, 8);
            let level_reopened = reopened(&rack);
            assert!(
                about(level_reopened, 1.0 / 16.0),
                "{at:?}: {plain} {level_reopened}"
            );
        }
        // Another effect in the slot is not the one the button switched.
        let (mut rack, mut audio) = rack();
        rack.load(0, &file).unwrap();
        idle(&mut rack, &mut audio, 8);
        rack.control(0, 0, None, 1.0, Default::default());
        idle(&mut rack, &mut audio, 8);
        assert_eq!(places(&rack), [([-1, 0, 1], 0)]);
        rack.swap_slot(0, MixerRack::Inserts, 0, None);
        idle(&mut rack, &mut audio, 8);
        assert_eq!(places(&rack), []);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The editor builds the engine again for a new bus: what the buttons
    /// switched still sounds and is still saved, and so is what they switch
    /// next, each by the place its bus or group has now.
    #[test]
    fn buttons_are_still_kept_after_the_editor_builds_the_part_again() {
        use kontra_protocol::edit::EditOp;
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("effect-editor");
        let file = effect_buttons(&dir);
        let (mut rack, mut audio) = rack();
        rack.load(0, &file).unwrap();
        let plain = held_level(&mut rack, &mut audio);
        rack.control(0, 0, None, 1.0, Default::default());
        idle(&mut rack, &mut audio, 8);
        let bus = |name: &str| EditOp::AddBus { name: name.into() };
        let edit = |rack: &mut Rack, op: EditOp| {
            assert!(rack.apply_edit(0, 0, op.clone(), op).is_some());
        };
        for name in ["a", "b"] {
            edit(&mut rack, bus(name));
        }
        let on = held_level(&mut rack, &mut audio);
        assert!(on < plain * 0.3, "it still sounds: {plain} {on}");
        rack.control(0, 1, None, 1.0, Default::default());
        idle(&mut rack, &mut audio, 8);
        let kept = [([-1, 0, 1], 0), ([0, 0, -1], 0)];
        assert_eq!(places(&rack), kept);
        edit(&mut rack, EditOp::AddGroup { name: "g".into() });
        edit(&mut rack, EditOp::RemoveGroup { group: 0 });
        assert_eq!(places(&rack), kept[..1]);
        rack.undo_edit(0);
        assert_eq!(places(&rack), kept, "the group is back");
        idle(&mut rack, &mut audio, 8);
        assert_eq!(places(&rack), kept);
        use kontra_protocol::mixer::MixerRack;
        rack.swap_slot(0, MixerRack::Bus(2), 0, Some(0));
        idle(&mut rack, &mut audio, 8);
        rack.control(0, 2, None, 1.0, Default::default());
        idle(&mut rack, &mut audio, 8);
        assert_eq!(places(&rack).last(), Some(&([-1, 0, 1025], 0)));
        edit(&mut rack, EditOp::RemoveBus { bus: 1 });
        idle(&mut rack, &mut audio, 8);
        assert_eq!(places(&rack).last(), Some(&([-1, 0, 1024], 0)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A button's callback waits and then switches its effect, with nothing
    /// played and nothing to see: the project has it all the same.
    #[test]
    fn an_effect_switched_after_a_wait_is_saved_without_a_note() {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("effect-late");
        let file = effect_buttons(&dir);
        let (mut rack, mut audio) = rack();
        rack.load(0, &file).unwrap();
        idle(&mut rack, &mut audio, 8);
        rack.control(0, 3, None, 1.0, Default::default());
        idle(&mut rack, &mut audio, 40);
        assert_eq!(places(&rack), [], "still waiting");
        idle(&mut rack, &mut audio, 3 * RATE as usize / BLOCK);
        assert_eq!(places(&rack), [([-1, 1, 1], 0)]);
        let captures = rack.captures_sent();
        idle(&mut rack, &mut audio, 100);
        assert_eq!(rack.captures_sent(), captures, "nothing more to read");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A button whose script keeps no value of its own switches a round robin:
    /// off, the group plays on every step; on, in its turn; and it reopens so.
    #[test]
    fn a_round_robin_a_button_switched_on_saves_and_reopens() {
        use kontra_engine::ir;
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("group-cycles");
        let _ = std::fs::remove_dir_all(&dir);
        sfz_library(&dir, "");
        let sfz = dir.join("x.sfz");
        let mut instrument = kontra_host::instrument::read(&sfz).unwrap();
        let place = |position| {
            vec![(
                ir::Join::And,
                ir::StartRule::RoundRobin {
                    scope: ir::RrScope::Global,
                    position,
                    length: 2,
                    random: false,
                    no_repeat: false,
                    release_redraws: false,
                },
            )]
        };
        instrument.groups.truncate(1);
        let mut second = instrument.groups[0].clone();
        second.volume_db = -200.0;
        second.start = place(1);
        instrument.groups[0].start = place(0);
        instrument.groups[0].cycling = Some(false);
        instrument.groups.push(second);
        instrument.scripts = vec![ir::Script {
            name: "s".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: "on init
            declare ui_button $rr
        end on
        on ui_control ($rr)
            _set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, $rr * 3, 0, 0, -1)
        end on"
                .into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        }];
        let sounds = |rack: &mut Rack, audio: &mut RackAudio| -> Vec<bool> {
            (0..4)
                .map(|_| {
                    rack.tick();
                    let heard = loudest(audio) > 1e-3;
                    play(
                        audio,
                        &[(
                            0,
                            Event::NoteOff(kontra_engine::HostPattern {
                                port: 0,
                                channel: 0,
                                key: 60,
                                id: -1,
                                clap: true,
                            }),
                        )],
                    );
                    heard
                })
                .collect()
        };
        let alternates = |s: &[bool]| s.windows(2).all(|w| w[0] != w[1]);
        let (mut rack, mut audio) = rack();
        rack.load_ir(0, instrument.clone(), Some(sfz)).unwrap();
        assert_eq!(sounds(&mut rack, &mut audio), [true; 4]);
        assert_eq!(rack.save().parts[0].group_cycles, None);

        rack.control(0, 0, None, 1.0, Default::default());
        let on_now = sounds(&mut rack, &mut audio);
        assert!(alternates(&on_now), "{on_now:?}");
        let saved = kontra_host::state::Saved::parse(&rack.save().write()).unwrap();
        assert_eq!(saved.parts[0].group_cycles, Some(vec![true, false]));

        rack.control(0, 0, None, 0.0, Default::default());
        assert_eq!(sounds(&mut rack, &mut audio), [true; 4]);
        assert_eq!(rack.save().parts[0].group_cycles, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_saved_state_loads_from_a_moved_library() {
        use kontra_host::browser::Browser;
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("relocate-state");
        let _ = std::fs::remove_dir_all(&dir);
        let (old, new) = (dir.join("hdd/Strings"), dir.join("ssd/Vendor/Strings"));
        sfz_library(&old, "");
        std::fs::create_dir_all(dir.join("ssd")).unwrap();
        let config = dir.join("config");
        let json = {
            let (mut rack, _audio) = rack();
            let mut b = Browser::open(Some(&config), None);
            b.add_root(dir.join("hdd"));
            b.add_root(dir.join("ssd"));
            settle(&mut b);
            assert_eq!(b.catalog.libraries.len(), 1);
            rack.know(&b);
            rack.load(0, &old.join("x.sfz")).unwrap();
            let saved = rack.save();
            assert_eq!(saved.ids.len(), 1);
            assert_eq!(saved.ids[0].relative, std::path::Path::new("x.sfz"));
            saved.write()
        };
        // Moved while the project was closed.
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::rename(&old, &new).unwrap();
        let mut b = Browser::open(Some(&config), None);
        assert_eq!(
            b.catalog.libraries.len(),
            1,
            "the index lists it before any scan"
        );
        let (mut part_rack, mut audio) = rack();
        part_rack.know(&b);
        let saved = kontra_host::state::Saved::parse(&json).unwrap();
        let failed = part_rack.restore(&saved);
        assert_eq!(failed.len(), 1, "not found yet: {failed:?}");
        assert!(failed[0].1.contains("moved or is missing"), "{failed:?}");
        // The scan finds it by identity; the waiting part loads from there.
        settle(&mut b);
        assert_eq!(b.prefs.moved, [(old.clone(), new.clone())]);
        assert_eq!(b.catalog.libraries[0].dir, new);
        part_rack.know(&b);
        assert_eq!(part_rack.save().parts[0].path, new.join("x.sfz"));
        assert!(loudest(&mut audio) > 1e-4, "{}", level(&audio, 1));
        // A fresh rack resolves the old state at once, through the index.
        let (mut again, _audio) = rack();
        again.know(&b);
        assert!(again.restore(&saved).is_empty());
        assert_eq!(again.save().parts[0].path, new.join("x.sfz"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn locate_relinks_by_identity_and_refuses_another_library() {
        use kontra_host::browser::Browser;
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("relocate-locate");
        let _ = std::fs::remove_dir_all(&dir);
        let (old, new, other) = (
            dir.join("drive/Lib"),
            dir.join("elsewhere/Lib"),
            dir.join("other/Other"),
        );
        sfz_library(&old, "");
        sfz_library(&other, "<region> sample=a.wav key=61\n");
        let mut b = Browser::open(Some(&dir.join("config")), None);
        b.add_root(dir.join("drive"));
        settle(&mut b);
        // Moved out of every root: offline, still listed.
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::rename(&old, &new).unwrap();
        b.rescan();
        settle(&mut b);
        assert_eq!(b.catalog.libraries.len(), 1);
        assert_eq!(b.catalog.libraries[0].offline.as_deref(), Some("not found"));
        // Another library: refused, and said.
        b.locate(0, other.clone());
        settle(&mut b);
        let lost = b.catalog.libraries.iter().find(|l| l.offline.is_some());
        assert!(
            lost.is_some_and(|l| l.dir == old),
            "{:?}",
            b.catalog.libraries
        );
        assert!(
            b.notices.iter().any(|n| n.contains("still missing")),
            "{:?}",
            b.notices
        );
        assert!(b.prefs.moved.is_empty());
        // The same library: relinked and remembered.
        let n = (b.catalog.libraries.iter())
            .position(|l| l.offline.is_some())
            .unwrap();
        b.locate(n, new.clone());
        settle(&mut b);
        assert!(b.catalog.libraries.iter().all(|l| l.offline.is_none()));
        assert!(
            (b.catalog.libraries.iter()).any(|l| l.dir == new && l.moved_from == [old.clone()])
        );
        assert_eq!(b.prefs.moved, [(old, new)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_states_without_identity_still_load_and_are_upgraded() {
        use kontra_host::browser::Browser;
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("relocate-old-state");
        let _ = std::fs::remove_dir_all(&dir);
        let lib = dir.join("libs/Lib");
        sfz_library(&lib, "");
        let mut b = Browser::open(Some(&dir.join("config")), None);
        b.add_root(dir.join("libs"));
        settle(&mut b);
        let path = lib.join("x.sfz").display().to_string();
        let json = format!(
            r#"{{"version": 1, "parts": [{{"part": 0, "path": {path:?}, "channel": 0,
        "output": 0, "gain": 1.0, "pan": 0.0, "solo": false, "mute": false}}]}}"#
        );
        let saved = kontra_host::state::Saved::parse(&json).unwrap();
        assert!(saved.ids.is_empty());
        let (mut rack, _audio) = rack();
        rack.know(&b);
        assert!(rack.restore(&saved).is_empty());
        assert_eq!(rack.save().ids.len(), 1, "saved again with identity");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A load waiting on a slow disk (a FIFO no one writes yet) holds no
    /// caller: `load` returns at once, the part is not free, and it saves as
    /// what it loads. A later load of the same part is the one that lands.
    #[cfg(unix)]
    #[test]
    fn a_load_blocked_on_the_disk_returns_at_once_and_the_latest_wins() {
        use std::time::{Duration, Instant};
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("slow-load");
        let _ = std::fs::remove_dir_all(&dir);
        sfz_library(&dir, "");
        let slow = dir.join("slow.sfz");
        let made = std::process::Command::new("mkfifo").arg(&slow).status();
        assert!(made.unwrap().success());
        let (mut rack, _audio) = rack();
        rack.load_in_background(|| {});
        let asked = Instant::now();
        rack.load(0, &slow).unwrap();
        assert!(
            asked.elapsed() < Duration::from_millis(500),
            "no wait on the read"
        );
        assert_eq!(rack.in_flight(), 1);
        assert_eq!(rack.free(), Some(1), "a loading part is not free");
        assert_eq!(rack.save().parts[0].path, slow, "it saves as what it loads");
        assert_eq!(rack.finish_loads(), (vec![], vec![]));
        let latest = dir.join("x.sfz");
        rack.load(0, &latest).unwrap();
        // The disk answers: every open of the FIFO reads the instrument. The
        // writer is left waiting for an open that never comes.
        std::thread::spawn(move || {
            for _ in 0..8 {
                let _ = std::fs::write(&slow, "<region> sample=a.wav key=72\n");
            }
        });
        let mut failed = Vec::new();
        let until = Instant::now() + Duration::from_secs(20);
        while rack.in_flight() > 0 && Instant::now() < until {
            failed.extend(rack.finish_loads().1);
            std::thread::yield_now();
        }
        failed.extend(rack.finish_loads().1);
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(rack.in_flight(), 0, "both loads ended");
        let part = rack.parts()[0].as_ref().expect("the latest load is in");
        assert_eq!(part.path.as_deref(), Some(latest.as_path()));
    }

    /// A restore whose instrument waits on a slow disk (a FIFO no one writes
    /// yet) returns at once, a save meanwhile keeps the part as the state
    /// had it, and its mix, mute and the rest apply once the load lands.
    #[cfg(unix)]
    #[test]
    fn a_restore_blocked_on_the_disk_returns_at_once_and_its_settings_land_after() {
        use kontra_host::state::{Saved, SavedPart};
        use std::time::{Duration, Instant};
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("slow-restore");
        let _ = std::fs::remove_dir_all(&dir);
        sfz_library(&dir, "");
        let slow = dir.join("slow.sfz");
        let made = std::process::Command::new("mkfifo").arg(&slow).status();
        assert!(made.unwrap().success());
        let mut part = SavedPart::new(0, slow.clone(), Mix::DEFAULT);
        (part.channel, part.gain, part.mute) = (3, 0.5, true);
        let (mut rack, _audio) = rack();
        rack.load_in_background(|| {});
        let asked = Instant::now();
        assert!(rack.restore(&Saved::new(vec![part.clone()])).is_empty());
        assert!(
            asked.elapsed() < Duration::from_millis(500),
            "no wait on the read"
        );
        assert_eq!(rack.in_flight(), 1);
        assert_eq!(rack.save().parts, [part.clone()], "a save keeps the part");
        // The disk answers: every open of the FIFO reads the instrument.
        std::thread::spawn(move || {
            for _ in 0..8 {
                let _ = std::fs::write(&slow, "<region> sample=a.wav key=60\n");
            }
        });
        let mut failed = Vec::new();
        let until = Instant::now() + Duration::from_secs(20);
        while rack.in_flight() > 0 && Instant::now() < until {
            failed.extend(rack.finish_loads().1);
            std::thread::yield_now();
        }
        assert!(failed.is_empty(), "{failed:?}");
        let p = rack.parts()[0].as_ref().expect("the restored part is in");
        assert_eq!((p.mix.channel, p.mix.gain, p.mute), (3, 0.5, true));
    }

    #[test]
    fn midi_cc_learn_arm_bind_drive_save_restore_unlearn() {
        use kontra_host::rack::ir;
        use kontra_host::state::Saved;
        let (mut rack, mut audio) = rack();
        let script = r#"
on init
    make_perfview
    declare ui_knob $cutoff (0, 1000, 1)
    declare ui_button $latch_btn
    $cutoff := 100
end on
"#;
        let inst = ir::Instrument {
            name: "Learn Synth".into(),
            scripts: vec![super::support::ksp_ir_script(0, script)],
            ..ir::Instrument::DEFAULT
        };
        rack.load_ir(0, inst, Some(std::path::PathBuf::from("learn.nki")))
            .expect("load_ir");

        let (knob_idx, btn_idx) = {
            let tree = rack.parts()[0]
                .as_ref()
                .unwrap()
                .view
                .as_ref()
                .unwrap()
                .tree();
            let k = tree
                .widgets
                .iter()
                .position(|w| w.name == "$cutoff")
                .unwrap();
            let b = tree
                .widgets
                .iter()
                .position(|w| w.name == "$latch_btn")
                .unwrap();
            (k, b)
        };

        // Latching ui_button must NOT be armable for MIDI CC Learn.
        assert!(
            !rack.arm_cc_learn(0, btn_idx, None),
            "ui_button must be excluded from MIDI CC Learn"
        );
        assert!(rack.cc_learn_armed().is_none());

        // Arm the knob -> send incoming CC #74 on audio -> poll binds CC #74.
        assert!(rack.arm_cc_learn(0, knob_idx, None));
        assert_eq!(rack.cc_learn_armed(), Some((0, "$cutoff", None)));

        let cc74_mid = Event::midi1(0xB0, 74, 64);
        audio.process(64, &[(0, cc74_mid)]);
        rack.tick();
        assert!(
            rack.cc_learn_armed().is_none(),
            "learning disarms on first CC"
        );
        assert_eq!(rack.cc_binding_for(0, "$cutoff", None), Some(74));

        // Incoming CC #74 at 127 drives $cutoff live to 1000.
        audio.process(64, &[(0, Event::midi1(0xB0, 74, 127))]);
        rack.tick();
        audio.process(64, &[]);
        rack.tick();
        let val = rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree()
            .widgets[knob_idx]
            .number();
        assert!(
            (val - 1000.0).abs() < 1.0,
            "expected CC 74=127 -> 1000, got {val}"
        );

        // Save/Restore JSON preserves CC bindings.
        let saved_json = rack.save().write();
        let parsed = Saved::parse(&saved_json).expect("parse saved state");
        assert_eq!(parsed.cc_bindings.len(), 1);
        assert_eq!(parsed.cc_bindings[0].cc, 74);
        assert_eq!(parsed.cc_bindings[0].widget, "$cutoff");

        // Unlearn removes the binding and stops CC #74 from driving the knob.
        assert!(rack.unlearn_cc(0, "$cutoff", None));
        assert_eq!(rack.cc_binding_for(0, "$cutoff", None), None);
        audio.process(64, &[(0, Event::midi1(0xB0, 74, 0))]);
        rack.tick();
        audio.process(64, &[]);
        rack.tick();
        let val_after = rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree()
            .widgets[knob_idx]
            .number();
        assert!(
            (val_after - 1000.0).abs() < 1.0,
            "after unlearn, CC 74=0 must not move $cutoff, got {val_after}"
        );
    }

    #[test]
    fn ui_label_midi_drag_out_exports_temp_mid_file() {
        use kontra_host::rack::ir;
        let (mut rack, mut audio) = rack();
        let script = r#"
on init
    make_perfview
    declare ui_label $drag (1, 1)
    set_control_par(get_ui_id($drag), $CONTROL_PAR_DND_BEHAVIOUR, 1)
    set_control_par(get_ui_id($drag), $CONTROL_PAR_MIDI_EXPORT_AREA_IDX, 0)
    mf_insert_event(0, 0, $MIDI_COMMAND_NOTE_ON, 60, 100)
    mf_insert_event(0, 480, $MIDI_COMMAND_NOTE_OFF, 60, 0)
    mf_set_export_area("My Groove", 0, 480, -1, -1)
end on
"#;
        let inst = ir::Instrument {
            name: "Midi Drag".into(),
            scripts: vec![super::support::ksp_ir_script(0, script)],
            ..ir::Instrument::DEFAULT
        };
        rack.load_ir(0, inst, None).expect("load_ir");
        let tree = rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree();
        let label = tree.widgets.iter().find(|w| w.name == "$drag").unwrap();
        assert_eq!(label.active_index, Some(0));

        assert!(rack.request_midi_export(0, 0));
        audio.process(64, &[]);
        rack.tick();
        let exported = rack
            .take_exported_midi()
            .expect("MIDI drag-out export must produce a temp .mid file");
        assert_eq!(
            exported.file_name().and_then(|n| n.to_str()),
            Some("My Groove.mid"),
            "drag-out file keeps the export-area name"
        );
        let bytes = std::fs::read(&exported).expect("read exported .mid");
        assert_eq!(bytes.get(..4), Some(&b"MThd"[..]));
        let _ = std::fs::remove_file(&exported);
    }

    #[test]
    fn midi_cc_learn_routes_menus_with_more_than_16_items() {
        use kontra_host::rack::ir;
        let (mut rack, mut audio) = rack();
        let mut script = String::from("on init\n  make_perfview\n  declare ui_menu $big\n");
        for i in 0..24 {
            script.push_str(&format!("  add_menu_item($big, \"Item {i}\", {i})\n"));
        }
        script.push_str("end on\n");
        let inst = ir::Instrument {
            name: "BigMenuCC".into(),
            scripts: vec![super::support::ksp_ir_script(0, script)],
            ..ir::Instrument::DEFAULT
        };
        rack.load_ir(0, inst, None).expect("load_ir");
        let w_idx = rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree()
            .widgets
            .iter()
            .position(|w| w.name == "$big")
            .expect("find $big menu");

        assert!(rack.arm_cc_learn(0, w_idx, None));
        audio.process(64, &[(0, Event::midi1(0xB0, 21, 127))]);
        rack.tick();
        assert_eq!(rack.cc_bindings().len(), 1);

        // Send CC 21 = 127 after binding: menu must actually move to max item (23) rather than dropping silently.
        audio.process(64, &[(0, Event::midi1(0xB0, 21, 127))]);
        rack.tick();
        audio.process(64, &[]);
        rack.tick();
        let val = rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree()
            .widgets[w_idx]
            .number();
        assert!(
            (val - 23.0).abs() < 1e-3,
            "learned >16-item menu must respond to MIDI CC 21=127 -> 23, got {val}"
        );
    }
}

mod swap {
    use std::path::Path;
    use std::time::Instant;

    use kontra_host::instrument::{script_compiles, thread_script_compiles};
    use kontra_host::rack::Rack;
    use kontra_stream::{Store, StoreConfig, pinned_bytes_read};

    /// One instrument of a library whose instruments share `source`.
    fn sharing(name: &str, source: &str) -> kontra_engine::ir::Instrument {
        use kontra_engine::ir;
        ir::Instrument {
            name: name.into(),
            scripts: vec![super::support::ksp_ir_script(0, source)],
            ..ir::Instrument::DEFAULT
        }
    }

    #[test]
    fn another_instrument_with_the_same_script_compiles_nothing() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = "on init\n  declare ui_knob $swap_cache (0, 100, 1)\n  make_persistent($swap_cache)\nend on";
        let other = "on init\n  declare ui_knob $swap_cache_other (0, 100, 1)\nend on";
        let build = |store: &mut Store, name, source| {
            let before = thread_script_compiles();
            let loaded = kontra_host::instrument::build(sharing(name, source), 48_000, store);
            assert_eq!(loaded.plan.scripts.len(), 1);
            thread_script_compiles() - before
        };
        assert_eq!(build(&mut store, "Legato", source), 1);
        assert_eq!(build(&mut store, "Sustained", source), 0);
        assert_eq!(build(&mut store, "Other", other), 1);
    }

    fn kontakt_dir() -> Option<std::path::PathBuf> {
        std::env::var_os("KONTRA_KONTAKT_DIR").map(std::path::PathBuf::from)
    }

    fn uvi_dir() -> Option<std::path::PathBuf> {
        std::env::var_os("KONTRA_UVI_DIR").map(std::path::PathBuf::from)
    }

    fn step(rack: &mut Rack, what: &str, path: &str) {
        let path = Path::new(path);
        let (c, b, t) = (script_compiles(), pinned_bytes_read(), Instant::now());
        let generation = |rack: &Rack| rack.parts()[0].as_ref().map(|p| p.script.generation());
        let installed = generation(rack);
        let revision = |rack: &Rack| {
            rack.parts()[0]
                .as_ref()
                .and_then(|p| p.view.as_ref())
                .map(|v| v.revision)
        };
        let before = revision(rack);
        rack.load(0, path).unwrap();
        eprintln!(
            "{what:<28} {:>8.1} ms  compiles {:>2}  read {:>10} B  install {:?}->{:?}  view {:?}->{:?}",
            t.elapsed().as_secs_f64() * 1e3,
            script_compiles() - c,
            pinned_bytes_read() - b,
            installed,
            generation(rack),
            before,
            revision(rack),
        );
    }

    #[test]
    #[ignore = "real libraries; a measurement"]
    fn what_each_swap_costs() {
        let (Some(k_dir), Some(u_dir)) = (kontakt_dir(), uvi_dir()) else {
            return;
        };
        if !k_dir.exists() {
            return;
        }
        let k = k_dir.to_string_lossy();
        let u = u_dir.to_string_lossy();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(48_000, store, 512);
        let as_ = format!("{k}/ANALOG STRINGS");
        let dolce = format!("{k}/Audio Imperia Dolce/Instruments/01 7 1st Violins");
        let ao = std::env::var("KONTRA_UVI_TEST_BANK")
            .unwrap_or_else(|_| format!("{u}/Augmented Orchestra/Augmented Orchestra.ufs"));
        let ufs = Path::new(&ao);
        let programs = kontra_format_uvi::programs(ufs).unwrap_or_default();
        eprintln!(
            "AO programs: {:?}",
            programs.iter().take(4).collect::<Vec<_>>()
        );
        step(
            &mut rack,
            "kontakt: first load",
            &format!("{as_}/Instruments/ANALOG STRINGS.nki"),
        );
        step(
            &mut rack,
            "kontakt: snapshot",
            &format!("{as_}/Snapshots/ANALOG STRINGS/Factory/9001 Punch.nksn"),
        );
        step(
            &mut rack,
            "kontakt: snapshot 2",
            &format!("{as_}/Snapshots/ANALOG STRINGS/Factory/A Bit Indie.nksn"),
        );
        step(
            &mut rack,
            "kontakt: other library",
            &format!("{dolce}/Dolce - 01 7 1st Violins - Legato.nki"),
        );
        step(
            &mut rack,
            "kontakt: same library",
            &format!("{dolce}/Dolce - 02 7 1st Violins - Sustained.nki"),
        );
        step(
            &mut rack,
            "kontakt: same again",
            &format!("{dolce}/Dolce - 03 7 1st Violins - Sustained Con Sordino.nki"),
        );
        let mut uvi = programs.iter().map(|p| format!("{ao}/{p}"));
        if let (Some(a), Some(b)) = (uvi.next(), uvi.next()) {
            step(&mut rack, "uvi: other library", &a);
            step(&mut rack, "uvi: same bank", &b);
        }
        step(
            &mut rack,
            "uvi: other bank",
            &format!("{u}/VWinds - Clarinets/VWinds-BbClarinet.ufs/Presets/Bb Clarinet.uvip"),
        );
    }

    #[test]
    #[ignore = "real libraries; a measurement"]
    fn where_a_swap_spends_its_time() {
        let (Some(k_dir), Some(u_dir)) = (kontakt_dir(), uvi_dir()) else {
            return;
        };
        if !k_dir.exists() {
            return;
        }
        let k = k_dir.to_string_lossy();
        let u = u_dir.to_string_lossy();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let dolce = format!("{k}/Audio Imperia Dolce/Instruments/01 7 1st Violins");
        let ao = std::env::var("KONTRA_UVI_TEST_BANK").map_or_else(
        |_| {
            format!(
                "{u}/Augmented Orchestra/Augmented Orchestra.ufs/Presets/00 Orchestra/01 Strings"
            )
        },
        |b| format!("{b}/Presets/00 Orchestra/01 Strings"),
    );
        let mut held = Vec::new();
        for path in [
            format!("{dolce}/Dolce - 01 7 1st Violins - Legato.nki"),
            format!("{dolce}/Dolce - 02 7 1st Violins - Sustained.nki"),
            format!("{ao}/V Strings Bartok.uvip"),
            format!("{ao}/V Strings Col Legno.uvip"),
        ] {
            let t = Instant::now();
            let (instrument, timings) =
                kontra_format::timing::collect(|| kontra_host::instrument::read(Path::new(&path)));
            let total_read = t.elapsed();
            let loaded = kontra_host::instrument::build(instrument.unwrap(), 48_000, &mut store);
            eprintln!(
                "{:<50} read {:?} translate {:?} (all {total_read:?}) build {:?}",
                Path::new(&path).file_name().unwrap().to_string_lossy(),
                timings.read,
                timings.translate,
                loaded.timings,
            );
            let mut phases: Vec<(&str, std::time::Duration, usize)> = Vec::new();
            for &(phase, took) in &timings.phases {
                match phases.iter_mut().find(|p| p.0 == phase) {
                    Some(p) => (p.1, p.2) = (p.1 + took, p.2 + 1),
                    None => phases.push((phase, took, 1)),
                }
            }
            for (phase, took, n) in phases {
                eprintln!("    {phase:<40} {took:?} ({n}x)");
            }
            held.push(loaded);
        }
    }

    /// A snapshot the part cannot recall (here, into an empty part) decodes
    /// its base and reads on the loader thread: `load` returns at once, and
    /// a second snapshot superseding it is the one that lands.
    #[test]
    fn a_snapshot_load_reads_on_the_loader_thread() {
        use std::time::Duration;
        let Some(k_dir) = kontakt_dir() else {
            return;
        };
        let factory = format!(
            "{}/ANALOG STRINGS/Snapshots/ANALOG STRINGS/Factory",
            k_dir.to_string_lossy()
        );
        let (first, latest) = (
            format!("{factory}/9001 Punch.nksn"),
            format!("{factory}/A Bit Indie.nksn"),
        );
        if !Path::new(&first).exists() {
            return;
        }
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(48_000, store, 512);
        rack.load_in_background(|| {});
        let asked = Instant::now();
        rack.load(0, Path::new(&first)).unwrap();
        rack.load(0, Path::new(&latest)).unwrap();
        assert!(
            asked.elapsed() < Duration::from_millis(200),
            "the control thread decodes nothing: {:?}",
            asked.elapsed()
        );
        assert!(rack.parts()[0].is_none() && rack.in_flight() == 1);
        let until = Instant::now() + Duration::from_secs(120);
        let mut failed = Vec::new();
        while rack.in_flight() > 0 && Instant::now() < until {
            failed.extend(rack.finish_loads().1);
            std::thread::yield_now();
        }
        failed.extend(rack.finish_loads().1);
        assert!(failed.is_empty(), "{failed:?}");
        let part = rack.parts()[0].as_ref().expect("the latest snapshot is in");
        assert_eq!(part.path.as_deref(), Some(Path::new(&latest)));
    }

    /// Swapping back to an instrument the process loaded a moment ago: the
    /// translation and the sample heads are reused, so only its scripts run.
    #[test]
    #[ignore = "real libraries; a measurement"]
    fn a_swap_back_reads_and_translates_nothing() {
        use kontra_host::instrument::reads_translated;
        let Some(k_dir) = kontakt_dir() else {
            return;
        };
        let k = k_dir.to_string_lossy();
        let areia = format!(
            "{k}/Areia 1.2.0 [Audio Imperia]/Instruments/01 Core Technique Patches/07 Areia - Full Ens - Core Techniques.nki"
        );
        let analog =
            format!("{k}/ANALOG STRINGS/Snapshots/ANALOG STRINGS/Factory/Spatial Recognition.nksn");
        let afflatus = format!(
            "{k}/Afflatus Chapter II Brass/Instruments/1. Ensembles/Multi Instruments/Bass Trombone Cimbasso Tuba KS.nki"
        );
        if !Path::new(&areia).exists() {
            return;
        }
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        store.share_pages_in_process();
        let (mut rack, mut audio) = Rack::new(48_000, store, 512);
        for (what, path) in [
            ("areia", &areia),
            ("analog", &analog),
            ("areia again", &areia),
            ("afflatus", &afflatus),
            ("afflatus again", &afflatus),
            ("analog again", &analog),
            ("areia third", &areia),
        ] {
            let translated = reads_translated();
            step(&mut rack, what, path);
            eprintln!("    translated {}", reads_translated() - translated);
            // The audio side takes the new part and lets go of the old one.
            audio.process(512, &[]);
            audio.process(512, &[]);
            rack.tick();
        }
    }
}

mod presets {
    use std::path::{Path, PathBuf};

    use kontra_host::rack::{Rack, RackAudio};
    use kontra_library::{Cache, Catalog, Progress, Root};

    use super::support::{new_rack as rack, pump};

    /// The catalog the browser shows for the library at `dir`.
    fn catalog(dir: &Path) -> Catalog {
        let roots = [Root {
            path: dir.to_owned(),
            single: true,
            auto: false,
        }];
        let programs = |b: &Path| kontra_format_uvi::programs(b).map_err(|e| e.to_string());
        kontra_library::scan(
            &roots,
            &Progress::default(),
            &mut Cache::default(),
            &programs,
        )
        .expect("not canceled")
    }

    /// Values a restore leaves different by design, by library and saved
    /// name, and why. Any other difference fails the survey.
    const EXPECTED: &[(&str, &[&str], &str)] = &[
        (
            "Conflux",
            &[
                "$MAX_KEY",
                "$portamento",
                "$portamento_knob",
                "$mono",
                "$legato",
                "$mono_mode_knob",
                "$glide_abs",
                "$glide_rel",
                "$porta_combi_knob",
                "$auto",
            ],
            "its Mono & Glide script takes these from the PGS keys the main script sets after the snapshot's values land",
        ),
        (
            "Conflux",
            &["!gui__fx__param_labels", "!gui__fx__param_shortnames"],
            "label tables its `on init` refills for the effects it loads, over the saved strings",
        ),
    ];

    /// A saved value's name: Kontakt's `name value`, UVI's `name=value`.
    fn name_of(saved: &str) -> &str {
        saved.split([' ', '=']).next().unwrap_or(saved)
    }

    /// Whether `held` holds what `saved` saved.
    fn holds(held: &str, saved: &str) -> bool {
        // An array the file saved shorter than the script now declares keeps
        // its saved cells and the declared rest: the saved ones count.
        let prefix = held.starts_with(saved) && held.as_bytes().get(saved.len()) == Some(&b' ');
        // A UVI widget saves its value as an f32, written in either notation
        // (`6.3656972e-07`, `6.365697e-7`): the same f32 once parsed, exactly.
        let same_f32 = match (held.split_once('='), saved.split_once('=')) {
            (Some((hn, hv)), Some((sn, sv))) => {
                hn == sn
                    && matches!((hv.parse::<f32>(), sv.parse::<f32>()), (Ok(x), Ok(y)) if x == y)
            }
            _ => false,
        };
        held == saved || prefix || same_f32
    }

    /// One saved value the restored part holds differently.
    struct Off {
        slot: usize,
        saved: String,
        held: Option<String>,
    }

    /// What `path`, applied to part 0, leaves its script slots holding that
    /// its file saved differently, each slot against its own: (those values,
    /// how many it saved).
    fn restore(
        rack: &mut Rack,
        audio: &mut RackAudio,
        path: &Path,
    ) -> Result<(Vec<Off>, usize), String> {
        rack.load(0, path).map_err(|e| e.to_string())?;
        let _ = pump(rack, audio, 16);
        let held = rack.saved_scripts(0);
        let file =
            kontra_host::instrument::read_saved(path, &[], &[]).map_err(|e| e.to_string())?;
        if held.len() != file.scripts.len() {
            return Err(format!(
                "{} script slots held, {} saved",
                held.len(),
                file.scripts.len()
            ));
        }
        resaved(rack, audio, path, &held)?;
        let mut off = Vec::new();
        let mut count = 0;
        for (script, held) in file.scripts.iter().zip(&held) {
            count += script.saved.len();
            for v in script
                .saved
                .iter()
                .filter(|v| !held.iter().any(|h| holds(h, v)))
            {
                off.push(Off {
                    slot: script.slot,
                    saved: v.clone(),
                    held: held.iter().find(|h| name_of(h) == name_of(v)).cloned(),
                });
            }
        }
        Ok((off, count))
    }

    /// `KONTRA_PRESET_SAVE`: a folder to save each restored snapshot into.
    /// The saved file, loaded again, must hold `held` and the same instrument.
    fn resaved(
        rack: &mut Rack,
        audio: &mut RackAudio,
        path: &Path,
        held: &[Vec<String>],
    ) -> Result<(), String> {
        let Some(dir) = std::env::var_os("KONTRA_PRESET_SAVE").map(PathBuf::from) else {
            return Ok(());
        };
        if !has_ext(path, "nksn") {
            return Ok(());
        }
        let to = dir.join("resaved.nksn");
        rack.save_snapshot(0, &to)
            .map_err(|e| format!("save: {e}"))?;
        let base = kontra_format_kontakt::preset(path, &[])
            .map_err(|e| e.to_string())?
            .base;
        // The instrument but its saved values, which hold what `on init` made.
        let shape = |p: &Path| -> Result<String, String> {
            let mut ir = kontra_host::instrument::read_saved(p, &[], std::slice::from_ref(&base))
                .map_err(|e| format!("{}: {e}", p.display()))?;
            (ir.name, ir.source_path, ir.library_path) = (String::new(), None, None);
            ir.scripts.iter_mut().for_each(|s| s.saved.clear());
            Ok(format!("{ir:?}"))
        };
        if shape(path)? != shape(&to)? {
            return Err("resaved: the instrument differs".into());
        }
        let ir = kontra_host::instrument::read_saved(&to, &[], std::slice::from_ref(&base))
            .map_err(|e| e.to_string())?;
        rack.load_ir(0, ir, Some(to.clone()))
            .map_err(|e| e.to_string())?;
        let _ = pump(rack, audio, 16);
        let again = rack.saved_scripts(0);
        std::fs::remove_file(&to).map_err(|e| e.to_string())?;
        match (held.iter().flatten()).find(|h| !again.iter().flatten().any(|a| a == *h)) {
            Some(lost) => Err(format!("resaved: {lost:.120} is not held again")),
            None => Ok(()),
        }
    }

    /// `KONTRA_PRESET_LIBRARIES`: library folders (a UVI bank's folder too),
    /// separated by `|`. `KONTRA_PRESET_LIMIT` caps the presets read per
    /// instrument or bank; the report says how many it left out.
    #[test]
    #[ignore = "reads real libraries on this machine"]
    fn every_preset_lists_under_its_instrument_and_restores_its_values() {
        let Ok(dirs) = std::env::var("KONTRA_PRESET_LIBRARIES") else {
            return;
        };
        let limit = std::env::var("KONTRA_PRESET_LIMIT")
            .ok()
            .and_then(|l| l.parse().ok())
            .unwrap_or(usize::MAX);
        let detail = std::env::var_os("KONTRA_PRESET_DETAIL").is_some();
        let mut failures = Vec::new();
        for dir in dirs.split('|').map(PathBuf::from) {
            for library in catalog(&dir).libraries {
                let presets = &library.presets;
                let multis = (presets.iter()).filter(|p| has_ext(p, "nkm")).count();
                // Browsing: each instrument with its snapshots, and the
                // snapshots no instrument of the library claims.
                let instruments: Vec<usize> = (0..presets.len())
                    .filter(|&n| !has_ext(&presets[n], "nksn") && !has_ext(&presets[n], "nkm"))
                    .collect();
                let owner = |n: usize| kontra_ui_model::preset_owner(&library.dir, &presets[n]);
                // Each snapshot under the first instrument it names, once.
                let mut groups: Vec<(usize, Vec<usize>)> =
                    instruments.iter().map(|&n| (n, Vec::new())).collect();
                let mut unclaimed = 0;
                for k in (0..presets.len()).filter(|&k| has_ext(&presets[k], "nksn")) {
                    let mine = owner(k);
                    match (groups.iter_mut()).find(|(n, _)| mine.is_some() && owner(*n) == mine) {
                        Some((_, own)) => own.push(k),
                        None => unclaimed += 1,
                    }
                }
                let snapshots = (presets.iter()).filter(|p| has_ext(p, "nksn")).count();
                println!(
                    "{}: {} presets, {} instruments, {snapshots} snapshots ({} under their instrument), {multis} multis",
                    library.name,
                    presets.len(),
                    instruments.len(),
                    snapshots - unclaimed,
                );
                if unclaimed > 0 {
                    failures.push(format!(
                        "{}: {unclaimed} snapshots under no instrument",
                        library.name
                    ));
                }
                // The header lists each instrument with exactly its own.
                for (n, own) in &groups {
                    let family = kontra_ui_model::preset_family(&library.dir, presets, Some(*n));
                    let listed = (family.iter()).filter(|&&k| has_ext(&presets[k], "nksn"));
                    if !own.is_empty() && !listed.eq(own.iter()) {
                        failures.push(format!(
                            "{}: the header lists other snapshots",
                            presets[*n].display()
                        ));
                    }
                }
                // Restoring: snapshots over their loaded instrument, the
                // rest (UVI programs, instruments, multis) each on its own.
                let (mut read, mut left, mut values, mut off_total, mut explained) =
                    (0, 0, 0, 0, 0);
                for (n, own) in &groups {
                    let (mut rack, mut audio) = rack();
                    let instrument = &presets[*n];
                    let mut each = vec![instrument.clone()];
                    each.extend(own.iter().map(|&k| presets[k].clone()));
                    left += each.len().saturating_sub(limit);
                    // `KONTRA_PRESET_ONLY`: the instrument and the presets whose
                    // path holds one of these `;`-separated words.
                    let only = std::env::var("KONTRA_PRESET_ONLY").ok();
                    let wanted = |p: &&PathBuf| {
                        only.as_deref().is_none_or(|o| {
                            (*p == instrument && !own.is_empty())
                                || o.split(';').any(|w| p.to_string_lossy().contains(w))
                        })
                    };
                    for path in each.iter().filter(wanted).take(limit) {
                        read += 1;
                        match restore(&mut rack, &mut audio, path) {
                            Ok((off, saved)) => {
                                values += saved;
                                let expected = |o: &&Off| {
                                    (EXPECTED.iter()).any(|(lib, names, _)| {
                                        library.name.contains(lib)
                                            && names.contains(&name_of(&o.saved))
                                    })
                                };
                                let (known, unexplained): (Vec<&Off>, Vec<&Off>) =
                                    off.iter().partition(expected);
                                explained += known.len();
                                off_total += unexplained.len();
                                for o in &unexplained {
                                    failures.push(format!(
                                        "{} slot {}: saved {:.120}, held {:.120}",
                                        path.display(),
                                        o.slot,
                                        o.saved,
                                        o.held.as_deref().unwrap_or("(none)")
                                    ));
                                }
                                if detail {
                                    for o in &known {
                                        println!(
                                            "    expected, slot {}: saved {:.120}, held {:.120}",
                                            o.slot,
                                            o.saved,
                                            o.held.as_deref().unwrap_or("(none)")
                                        );
                                    }
                                }
                            }
                            Err(e) => failures.push(format!("{}: {e}", path.display())),
                        }
                    }
                }
                for path in (presets.iter()).filter(|p| has_ext(p, "nkm")).take(limit) {
                    read += 1;
                    let (mut rack, _audio) = rack();
                    if let Err(e) = rack.load(0, path) {
                        failures.push(format!("{}: {e}", path.display()));
                    }
                    let notices = rack.take_notices();
                    if !notices.is_empty() {
                        println!("  {}: {notices:?}", path.display());
                    }
                }
                left += multis.saturating_sub(limit);
                println!(
                    "  read {read}, left out {left}; {values} saved values, {explained} differ as expected, {off_total} unexplained"
                );
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    fn has_ext(p: &Path, ext: &str) -> bool {
        p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
    }
}
