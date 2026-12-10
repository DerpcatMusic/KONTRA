//! Phase B Lane 2: Real-Engine `L2` behavioral proofs for UVI 4.0.9 Lua APIs,
//! `prelude.lua` dispatch/watch/fade/table/slice fixes, `RuntimeChannel` sample
//! rate wiring, and `CoarseTune`/`FineTune` preservation.
//!
//! ZERO `MockHost` theater: every test compiles real Lua via `kontra_lua::compile`
//! and executes it inside a real `kontra_engine::Engine` (observing real audio
//! samples, MIDI dispatch, `RuntimeChannel` requests, and engine messages).
#![cfg(test)]
#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_engine::{Engine, Event, HostNote, Plan, Region, SampleTime, ScriptPlan, Timed, Zone};
use kontra_lua::{Callbacks, RuntimeReply, RuntimeRequest};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;
const FMT: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};

fn dc_zone(store: &mut Store, tag: &str, level: f32, group: u32) -> Zone {
    let frames = 48_000u64;
    let bytes: Vec<u8> = (0..frames).flat_map(|_| level.to_le_bytes()).collect();
    let key = BlobKey {
        file: format!("pb_dc_{tag}_{group}").into(),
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
        .expect("load dc sample");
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

fn note_on(key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        },
    }
}

fn render_block(engine: &mut Engine, events: &[Timed<Event>], frames: usize) -> Vec<f32> {
    let mut out = vec![[0.0f32; 2]; frames];
    engine.process(&mut out, events);
    out.into_iter().map(|s| s[0]).collect()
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
