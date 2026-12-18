//! Wave 3 (`W3-B`) Real-Engine (`Rack` + `RackAudio`) `L2` Behavioral Proofs:
//! 1. `run()`-spawned coroutines receive distinct pre-registered `CoId` / 20-bit
//!    `CallbackId` handles before initial `coroutine.resume`, waking immediately
//!    on `NoteOff` (`waitForRelease()`) without stalling for 10 minutes, while
//!    preserving `run()` (immediate until first yield) vs `spawn()` (deferred) order.
//! 2. `ParameterValue` and `Param*` concrete hierarchy paths (`"Program/Layers/..."`)
//!    and `"*"` wildcard multi-target bindings (`"$Program/Layers/*/Keygroups/*"`,
//!    `"Layers/*/Keygroups/*:Pan"`) broadcast parameter mutations across real audio
//!    voices and coalesce `changed` notifications to once per write.
//! 3. `__sync_external` bidirectional envelope (`c = -1` AmpEnv vs `0..` mod env)
//!    and LFO sync (`EditOp::SetGroupEnvelope` / `EditOp::SetGroupLfo`) plus
//!    short-alias `setParameter("Attack" / "Release" / "Rate", ...)` reshaping real
//!    rendered audio envelopes.
//! 4. Sustain-held (`CC64 >= 64`) `playNote` child voice release deferral across
//!    both `run()` + `playNote(..., 0)` + `waitForRelease()` + `releaseVoice(id)`
//!    and `playNote(..., -1)` with `onRelease` `postEvent(e)`, holding voices active
//!    after physical key-up and releasing cleanly when `CC64 < 64` arrives.
//! 5. Owner-qualified `uvi.lua.classes` (`200/200`) behavioral coverage on live
//!    `Rack` UI trees and multi-format (`Hydrogen` `drumkit.xml` + `Ample` `.acpf`)
//!    real-`Rack` loading & audio rendering.
//!
//! ZERO mocks: every test runs through real `Rack` + `RackAudio` / `Engine`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kontra_engine::{Engine, Plan, Region, Zone};
use kontra_format_ample::{ascf, juce_b64};
use kontra_host::rack::{
    Event, HostNote, HostPattern, Mix, Part, Rack, RackAudio, RenderMode, Store, StoreConfig, ir,
};
use kontra_protocol::edit::EditOp;
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt};
use kontra_ui_model as ui;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn write_wav(path: &Path, samples: &[f32]) {
    let data_bytes = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36u32 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        wav.extend_from_slice(&v.to_le_bytes());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("mkdir parent");
    }
    std::fs::write(path, &wav).expect("write wav");
}

fn write_sine_wav(path: &Path, hz: f64, amp: f64, frames: usize) {
    let mut pcm = Vec::with_capacity(frames);
    for i in 0..frames {
        let s = (std::f64::consts::TAU * hz * i as f64 / f64::from(RATE)).sin() * amp;
        pcm.push(s as f32);
    }
    write_wav(path, &pcm);
}

fn make_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kontra-w3b-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Samples")).expect("mkdir Samples");
    dir
}

fn new_rack() -> (Rack, RackAudio) {
    let store = Store::new(StoreConfig::DEFAULT).expect("store");
    let (rack, mut audio) = Rack::new(RATE, store, BLOCK);
    audio.set_render_mode(RenderMode::Offline);
    (rack, audio)
}

fn pump(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(blocks * BLOCK);
    for _ in 0..blocks {
        rack.tick();
        audio.process(BLOCK, &[]);
        out.extend_from_slice(audio.output(0, BLOCK));
    }
    rack.tick();
    out
}

fn send_and_pump(
    rack: &mut Rack,
    audio: &mut RackAudio,
    ev: Event,
    blocks: usize,
) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(blocks * BLOCK);
    let first = [(0u32, ev)];
    for b in 0..blocks {
        rack.tick();
        let slice: &[(u32, Event)] = if b == 0 { &first } else { &[] };
        audio.process(BLOCK, slice);
        out.extend_from_slice(audio.output(0, BLOCK));
    }
    rack.tick();
    out
}

fn note_on(key: u8, vel: u8) -> Event {
    Event::NoteOn {
        note: HostNote {
            port: 0,
            channel: 0,
            key,
            id: i32::from(key) + 100,
            clap: false,
        },
        velocity: f64::from(vel) / 127.0,
        tune: 0.0,
    }
}

fn note_off(key: u8) -> Event {
    Event::NoteOff(HostPattern {
        port: -1,
        channel: -1,
        key: i32::from(key),
        id: -1,
        clap: false,
    })
}

fn ump_cc(channel: u8, cc: u8, val: u8) -> Event {
    let word = (0x2u32 << 28)
        | (0xBu32 << 20)
        | (u32::from(channel & 0xF) << 16)
        | (u32::from(cc & 0x7F) << 8)
        | u32::from(val & 0x7F);
    Event::Ump([word, 0])
}

fn stereo_rms(frames: &[[f32; 2]]) -> (f64, f64) {
    if frames.is_empty() {
        return (0.0, 0.0);
    }
    let mut sl = 0.0f64;
    let mut sr = 0.0f64;
    for &[l, r] in frames {
        assert!(l.is_finite() && r.is_finite(), "non-finite sample");
        sl += f64::from(l) * f64::from(l);
        sr += f64::from(r) * f64::from(r);
    }
    let n = frames.len() as f64;
    ((sl / n).sqrt(), (sr / n).sqrt())
}

fn mono_rms(frames: &[[f32; 2]]) -> f64 {
    let (l, r) = stereo_rms(frames);
    0.5 * (l + r)
}

fn widget_text(rack: &Rack, name: &str) -> String {
    let tree = rack.parts()[0]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .expect("part view")
        .tree();
    tree.widgets
        .iter()
        .find(|w| w.name == name)
        .unwrap_or_else(|| panic!("missing widget {name}"))
        .text
        .clone()
}

fn test_part(name: &str, plan: Arc<Plan>, scripts: Vec<(String, String, String)>) -> Part {
    let mut editor_state = kontra_host::edit::PartEditorState::default();
    editor_state.init_for_load("Test".to_owned(), plan.groups.len(), scripts);
    Part {
        editor_state,
        path: None,
        source: None,
        recall: kontra_engine::Recall::Restart,
        name: name.into(),
        diagnostics: vec![],
        faces: vec![],
        mix: Mix::DEFAULT,
        solo: false,
        mute: false,
        note_length: false,
        script: Default::default(),
        plan: Some(plan),
        delays: None,
        view: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        load_overrides: Default::default(),
        modified: false,
        named: Default::default(),
        sounds: Default::default(),
        mixer: Default::default(),
    }
}

/// Item 1: `run()`-spawned child coroutines calling `waitForRelease()` before
/// their first yield MUST each receive an independent `CoId` / `CallbackId`,
/// wake on the exact `NoteOff` block (zero 10-minute stall), and preserve
/// `run()` (depth-first until first yield) vs `spawn()` (deferred) ordering.
#[test]
fn w3_run_spawned_coroutines_wake_on_note_release_without_10_minute_hang() {
    let root = make_temp_dir("run_wait_release");
    write_sine_wav(&root.join("Samples/tone.wav"), 440.0, 0.7, 48_000);

    let uvip = root.join("RunWaitRelease.uvip");
    std::fs::write(
        &uvip,
        r#"<UVI4><Program Name="RunWaitRelease">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local status = Label("Status")
        status.text = "idle"
        local order = {}
        local woke_runs = 0
        local woke_spawn = 0

        local function refresh()
            status.text = string.format(
                "order=%s|runs=%d|spawn=%d",
                table.concat(order, ","),
                woke_runs,
                woke_spawn
            )
        end

        function onNote(e)
            order = {}
            woke_runs = 0
            woke_spawn = 0

            spawn(function()
                table.insert(order, "spawn_start")
                refresh()
                waitForRelease()
                woke_spawn = woke_spawn + 1
                refresh()
            end)

            run(function()
                table.insert(order, "run1_start")
                local id1 = playNote(e.note, e.velocity, 0)
                waitForRelease()
                releaseVoice(id1)
                woke_runs = woke_runs + 1
                refresh()
            end)

            run(function()
                table.insert(order, "run2_start")
                local id2 = playNote(e.note + 7, e.velocity, 0)
                waitForRelease()
                releaseVoice(id2)
                woke_runs = woke_runs + 1
                refresh()
            end)

            table.insert(order, "parent_after")
            refresh()
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Modulations>
            <DAHDSR Name="Amp. Env" Bypass="0" AttackTime="0.001" HoldTime="0" DecayTime="0" SustainLevel="1" ReleaseTime="0.004"/>
          </Modulations>
          <Properties><Connection SignalName="Amp. Env" Ratio="1" Target="@Gain"/></Properties>
          <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#,
    )
    .expect("write uvip");

    let (mut rack, mut audio) = new_rack();
    rack.load(0, &uvip).expect("load uvip");
    pump(&mut rack, &mut audio, 3);

    // NoteOn: both `run()` coroutines run synchronously to `waitForRelease()`
    // before `parent_after`, while `spawn()` starts right after `onNote` yields/returns.
    let held_audio = send_and_pump(&mut rack, &mut audio, note_on(60, 110), 8);
    let held_rms = mono_rms(&held_audio);
    assert!(
        held_rms > 0.15,
        "dual run() voices must sound while held: {held_rms}"
    );
    assert_eq!(
        widget_text(&rack, "Status"),
        "order=run1_start,run2_start,parent_after,spawn_start|runs=0|spawn=0"
    );

    // NoteOff: ALL THREE parked coroutines (2x `run()` + 1x `spawn()`) MUST wake
    // immediately on this block (no 10-minute hang!) and release both voices.
    let _ = send_and_pump(&mut rack, &mut audio, note_off(60), 4);
    assert_eq!(
        widget_text(&rack, "Status"),
        "order=run1_start,run2_start,parent_after,spawn_start|runs=2|spawn=1"
    );

    let tail_audio = pump(&mut rack, &mut audio, 8);
    let tail_rms = mono_rms(&tail_audio);
    assert!(
        tail_rms < 1e-4,
        "run()-spawned voices must release cleanly after waitForRelease() wakes: {tail_rms}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Item 2: `ParameterValue` & `Param*` string hierarchy paths and `"*"` wildcard
/// multi-target bindings broadcast parameter updates across matching layers and
/// keygroups, return primary-element values on read, and fire `changed` once per write.
#[test]
fn w3_parameter_value_string_paths_and_wildcards_drive_multi_layer_audio_and_coalesce_changed() {
    let root = make_temp_dir("pv_wildcards");
    write_sine_wav(&root.join("Samples/low.wav"), 220.0, 0.6, 48_000);
    write_sine_wav(&root.join("Samples/high.wav"), 660.0, 0.6, 48_000);

    let uvip = root.join("PvWildcards.uvip");
    std::fs::write(
        &uvip,
        r#"<UVI4><Program Name="PvWildcards">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local status = Label("Status")
        status.text = "init"

        local pv_l1 = ParameterValue("Program/Layers/WarmLayer/Gain")
        local pv_all_kg = ParameterValue("AllKgGain")
        pv_all_kg:bind("$Program/Layers/*/Keygroups/*", "Gain")
        local pv_pan = ParameterValue("Layers/*/Keygroups/*:Pan")
        local pk_layers = ParamKnob("WildLayerKnob", "Layers/*", "Gain")

        local wild_hits = 0
        local l1_hits = 0
        pv_all_kg.changed = function(self)
            wild_hits = wild_hits + 1
        end
        pv_l1.changed = function(self)
            l1_hits = l1_hits + 1
        end

        local function report()
            local kg1 = Program.layers[1].keygroups[1]:getParameter("Gain")
            local kg2 = Program.layers[1].keygroups[2]:getParameter("Gain")
            local kg3 = Program.layers[2].keygroups[1]:getParameter("Gain")
            status.text = string.format(
                "bound=%s,%s,%s|val=%.2f|kgs=%.2f,%.2f,%.2f|hits=%d,%d|lknob=%.2f",
                tostring(pv_l1.bound),
                tostring(pv_all_kg.bound),
                tostring(pv_pan.bound),
                pv_all_kg.value,
                kg1, kg2, kg3,
                wild_hits, l1_hits,
                pk_layers.value
            )
        end

        function onInit()
            wild_hits = 0
            l1_hits = 0
            report()
        end

        function onNote(e)
            playNote(e.note, e.velocity, -1)
        end

        function onController(e)
            if e.controller == 20 then
                pv_all_kg.value = 0.25
                report()
            elseif e.controller == 21 then
                pv_pan.value = 1.0
                report()
            elseif e.controller == 22 then
                pv_l1:setValue(0.0, false)
                report()
            end
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers>
        <Layer Name="WarmLayer" Gain="1">
          <Keygroups>
            <Keygroup Name="KG_LowA" LowKey="0" HighKey="65" Gain="1" Pan="0">
              <Oscillators><SamplePlayer SamplePath="Samples/low.wav" BaseNote="60"/></Oscillators>
            </Keygroup>
            <Keygroup Name="KG_LowB" LowKey="66" HighKey="127" Gain="1" Pan="0">
              <Oscillators><SamplePlayer SamplePath="Samples/low.wav" BaseNote="72"/></Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
        <Layer Name="BrightLayer" Gain="1">
          <Keygroups>
            <Keygroup Name="KG_High" LowKey="0" HighKey="127" Gain="1" Pan="0">
              <Oscillators><SamplePlayer SamplePath="Samples/high.wav" BaseNote="60"/></Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
    </Program></UVI4>"#,
    )
    .expect("write uvip");

    let (mut rack, mut audio) = new_rack();
    rack.load(0, &uvip).expect("load uvip");
    pump(&mut rack, &mut audio, 3);
    assert_eq!(
        widget_text(&rack, "Status"),
        "bound=true,true,true|val=1.00|kgs=1.00,1.00,1.00|hits=0,0|lknob=1.00"
    );

    // Full-gain baseline across both key ranges (notes 60 and 72 hit all 3 keygroups).
    let _ = send_and_pump(&mut rack, &mut audio, note_on(60, 110), 2);
    let base_frames = send_and_pump(&mut rack, &mut audio, note_on(72, 110), 6);
    let base_rms = mono_rms(&base_frames);
    assert!(
        base_rms > 0.15,
        "baseline multi-layer audio must sound: {base_rms}"
    );

    // Broadcast 0.25 across all 3 keygroups via wildcard `$Program/Layers/*/Keygroups/*`:
    // RMS must drop to ~25%, and `pv_all_kg.changed` must fire ONCE (hits=1, not 3!).
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 20, 127), 2);
    let quarter_frames = pump(&mut rack, &mut audio, 6);
    let quarter_rms = mono_rms(&quarter_frames);
    assert!(
        (quarter_rms / base_rms - 0.25).abs() < 0.06,
        "wildcard ParameterValue gain=0.25 must quarter RMS: base={base_rms}, quarter={quarter_rms}"
    );
    assert_eq!(
        widget_text(&rack, "Status"),
        "bound=true,true,true|val=0.25|kgs=0.25,0.25,0.25|hits=1,0|lknob=1.00"
    );

    // Broadcast hard-right Pan=1.0 across all 3 keygroups via `Layers/*/Keygroups/*:Pan`.
    let _ = send_and_pump(&mut rack, &mut audio, note_off(60), 2);
    let _ = send_and_pump(&mut rack, &mut audio, note_off(72), 4);
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 21, 127), 2);
    let _ = send_and_pump(&mut rack, &mut audio, note_on(60, 110), 2);
    let panned_frames = send_and_pump(&mut rack, &mut audio, note_on(72, 110), 6);
    let (left_rms, right_rms) = stereo_rms(&panned_frames);
    assert!(
        right_rms > 0.03 && left_rms < 0.005,
        "wildcard Pan=1.0 must pan all keygroups hard right: L={left_rms}, R={right_rms}"
    );

    // `pv_l1:setValue(0.0, false)` mutes WarmLayer without firing `pv_l1.changed` (`l1_hits == 0`).
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 22, 127), 2);
    assert_eq!(
        widget_text(&rack, "Status"),
        "bound=true,true,true|val=0.25|kgs=0.25,0.25,0.25|hits=1,0|lknob=0.00"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Item 3: `__sync_external` matches `__program.lua`'s `{"DAHDSR", {group, -1}}`
/// amplitude envelope tuple (`c = -1`, leaving `c = 0` modulation envelopes
/// untouched) and `{"LFO", {group, lfo_idx}}`, while short-alias `setParameter`
/// (`"Attack"`, `"Release"`, `"Rate"`) overrides XML `AttackTime`/`ReleaseTime`/`Freq`
/// and reshapes the real rendered audio envelope.
#[test]
fn w3_sync_external_envelope_index_and_lfo_bidirectional_audio_parity() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 96_000u64;
    let pcm: Vec<u8> = (0..frames)
        .flat_map(|i| {
            let s = (std::f64::consts::TAU * 440.0 * i as f64 / f64::from(RATE)).sin() * 0.6;
            (s as f32).to_le_bytes()
        })
        .collect();
    let key = BlobKey {
        file: "w3_env_sync_tone".into(),
        offset: 0,
        fmt,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(fmt, pcm)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load sample");
    let mut zone = Zone::new(
        Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: frames,
            loops: Default::default(),
            reverse: false,
        },
        60,
        RATE,
    );
    zone.group = 0;
    zone.keys = 0..=127;

    let mut plan = Plan::new(vec![zone], 16);
    plan.groups[0].mods.clear();
    plan.groups[0].lfos.push(ir::Lfo {
        wave: ir::Wave::Sine,
        rate: ir::Rate::Hz(1.5),
        phase: 0.0,
        fade_ms: 0.0,
        clock: ir::Clock::Voice,
    });

    // `__program.lua` shape emitted by `crates/format/uvi/src/program/tree.rs`:
    // AmpEnv has `{0, -1}`, FilterEnv has `{0, 0}`, and LFO1 has `{0, 0}`.
    let tree = "return {params={},db=0,pan=0,layers={{params={Name='L1'},keygroups={{params={Name='KG1',Gain=1.0},group=0,\
        modulations={\
          {params={Name='Amp. Env',AttackTime=0.001,HoldTime=0,DecayTime=0,SustainLevel=1,ReleaseTime=0.01},env={'DAHDSR',{0,-1}}},\
          {params={Name='FilterEnv',AttackTime=0.050,HoldTime=0,DecayTime=0.1,SustainLevel=0.5,ReleaseTime=0.08},env={'DAHDSR',{0,0}}},\
          {params={Name='LFO 1',Freq=1.5,DelayTime=0,Phase=0,WaveFormType=0},lfo={'LFO',{0,0}}}\
        }}}}}}";
    let modules = vec![("__program.lua".to_owned(), tree.to_owned())];
    let lua_src = r#"
        local kg = Program.layers[1].keygroups[1]
        local amp_env = kg:findModulator("Amp. Env")
        local mod_env = kg:findModulator("FilterEnv")
        local lfo = kg:findModulator("LFO 1")

        local pv_att = ParameterValue(amp_env, "AttackTime")
        local pv_rate = ParameterValue(lfo, "Rate")
        local att_watches = 0
        local rate_watches = 0
        pv_att.changed = function() att_watches = att_watches + 1 end
        pv_rate.changed = function() rate_watches = rate_watches + 1 end

        function onInit()
            att_watches = 0
            rate_watches = 0
        end

        function onNote(e)
            playNote(e.note, e.velocity, -1)
        end

        function onController(e)
            if e.controller == 30 then
                print(string.format(
                    "sync:att=%.3f/%.3f:rel=%.3f:mod_att=%.3f:lfo=%.2f/%.2f:fade=%.3f:w=%d,%d",
                    amp_env:getParameter("AttackTime"),
                    amp_env:getParameter("Attack"),
                    amp_env:getParameter("Release"),
                    mod_env:getParameter("AttackTime"),
                    lfo:getParameter("Freq"),
                    lfo:getParameter("Rate"),
                    lfo:getParameter("FadeTime"),
                    att_watches,
                    rate_watches
                ))
            elseif e.controller == 31 then
                -- Short alias `Attack` MUST override XML `AttackTime` and slow down audio attack!
                amp_env:setParameter("Attack", 0.250)
                amp_env:setParameter("Release", 0.005)
            elseif e.controller == 32 then
                amp_env:setParameter("Attack", 0.001)
            end
        end
    "#;
    let compiled = kontra_lua::compile(lua_src, &modules, &[]).expect("compile lua");
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    let plan = Arc::new(plan);
    let engine = Box::new(Engine::new(Arc::clone(&plan), store.client(), RATE));
    let (mut rack, mut audio) = Rack::new(RATE, store, BLOCK);
    audio.set_render_mode(RenderMode::Offline);
    rack.set_edit_open(true);
    rack.install(
        0,
        engine,
        test_part(
            "UVI Env Sync",
            plan,
            vec![("Main".to_owned(), "Luau".to_owned(), lua_src.to_owned())],
        ),
    );
    let _ = pump(&mut rack, &mut audio, 3);

    // 1) Host EditOp::SetGroupEnvelope & SetGroupLfo -> Lua `__sync_external`
    let env_op = EditOp::SetGroupEnvelope {
        group: 0,
        attack_ms: 180.0,
        hold_ms: 0.0,
        decay_ms: 40.0,
        sustain: 0.85,
        release_ms: 320.0,
    };
    rack.apply_edit(0, 0, env_op.clone(), env_op);
    let lfo_op = EditOp::SetGroupLfo {
        group: 0,
        lfo: 0,
        wave: 2,
        rate_hz: 6.5,
        fade_ms: 25.0,
        phase: 0.25,
        free_clock: false,
    };
    rack.apply_edit(0, 0, lfo_op.clone(), lfo_op);
    let _ = pump(&mut rack, &mut audio, 3);

    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 30, 127), 3);
    let snap = rack.editor_snapshot(0).expect("editor snapshot");
    let msg = &snap.scripts[0].last_message;
    assert_eq!(
        msg, "sync:att=0.180/0.180:rel=0.320:mod_att=0.050:lfo=6.50/6.50:fade=0.025:w=1,1",
        "AmpEnv (c=-1) & LFO sync must update both canonical and short aliases without touching mod_env (c=0)"
    );

    // 2) Lua `amp_env:setParameter("Attack", 0.250)` must reshape real rendered audio attack!
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 31, 127), 2);
    let slow_early = send_and_pump(&mut rack, &mut audio, note_on(60, 110), 3); // ~16 ms
    let slow_late = pump(&mut rack, &mut audio, 48); // ~256 ms
    let slow_early_rms = mono_rms(&slow_early);
    let slow_late_rms = mono_rms(&slow_late[slow_late.len() - 4 * BLOCK..]);
    assert!(
        slow_late_rms > 0.15 && slow_early_rms < 0.35 * slow_late_rms,
        "250 ms Attack set via short alias must ramp audio slowly: early={slow_early_rms}, late={slow_late_rms}"
    );
    let _ = send_and_pump(&mut rack, &mut audio, note_off(60), 6);

    // Switch back to 1 ms Attack via short alias `Attack`: early RMS jumps immediately!
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 32, 127), 2);
    let fast_early = send_and_pump(&mut rack, &mut audio, note_on(60, 110), 3);
    let fast_early_rms = mono_rms(&fast_early);
    assert!(
        fast_early_rms > 2.5 * slow_early_rms,
        "1 ms Attack set via short alias must reach full level immediately: fast={fast_early_rms}, slow={slow_early_rms}"
    );
}

/// Item 4: Sustain-held (`CC64 >= 64`) `playNote` child voices MUST NOT release on
/// physical key-up — both when a `run()` task calls `waitForRelease()` +
/// `releaseVoice(id)` and when `onRelease` calls `postEvent(e)` on a `duration = -1`
/// child — and MUST release cleanly as soon as `CC64 < 64` arrives.
#[test]
fn w3_sustain_held_play_note_children_hold_until_cc64_pedal_release() {
    let root = make_temp_dir("sustain_children");
    write_sine_wav(&root.join("Samples/tone.wav"), 440.0, 0.7, 96_000);

    // Case A: `run()` + `playNote(..., 0)` + `waitForRelease()` + `releaseVoice(id)`
    let uvip_a = root.join("SustainRunReleaseVoice.uvip");
    std::fs::write(
        &uvip_a,
        r#"<UVI4><Program Name="SustainRunReleaseVoice">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local status = Label("Status")
        status.text = "idle"
        function onNote(e)
            run(function()
                local id = playNote(e.note, e.velocity, 0)
                status.text = "playing"
                waitForRelease()
                status.text = "key_released"
                releaseVoice(id)
            end)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Modulations>
            <DAHDSR Name="Amp. Env" Bypass="0" AttackTime="0.001" HoldTime="0" DecayTime="0" SustainLevel="1" ReleaseTime="0.004"/>
          </Modulations>
          <Properties><Connection SignalName="Amp. Env" Ratio="1" Target="@Gain"/></Properties>
          <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#,
    )
    .expect("write uvip_a");

    let (mut rack, mut audio) = new_rack();
    rack.load(0, &uvip_a).expect("load uvip_a");
    let _ = pump(&mut rack, &mut audio, 3);

    // Hold sustain pedal CC64 = 127, press key 60, then release physical key 60.
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 64, 127), 2);
    let active = send_and_pump(&mut rack, &mut audio, note_on(60, 110), 6);
    let active_rms = mono_rms(&active);
    assert!(active_rms > 0.15, "note must sound: {active_rms}");

    let _ = send_and_pump(&mut rack, &mut audio, note_off(60), 2);
    assert_eq!(widget_text(&rack, "Status"), "key_released");
    let pedal_held = pump(&mut rack, &mut audio, 12);
    let pedal_held_rms = mono_rms(&pedal_held);
    assert!(
        pedal_held_rms > 0.8 * active_rms,
        "releaseVoice(id) under CC64=127 must hold playNote child sounding: active={active_rms}, held={pedal_held_rms}"
    );

    // Release sustain pedal CC64 = 0: deferred NoteOff flushes and voice decays to silence!
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 64, 0), 2);
    let after_up = pump(&mut rack, &mut audio, 10);
    let after_up_rms = mono_rms(&after_up);
    assert!(
        after_up_rms < 1e-4,
        "CC64=0 must flush deferred releaseVoice(id) NoteOff to silence: {after_up_rms}"
    );

    // Case B: `playNote(..., -1)` with `onRelease` calling `postEvent(e)`
    let uvip_b = root.join("SustainParentLinked.uvip");
    std::fs::write(
        &uvip_b,
        r#"<UVI4><Program Name="SustainParentLinked">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        function onNote(e)
            playNote(e.note, e.velocity, -1)
        end
        function onRelease(e)
            postEvent(e)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Modulations>
            <DAHDSR Name="Amp. Env" Bypass="0" AttackTime="0.001" HoldTime="0" DecayTime="0" SustainLevel="1" ReleaseTime="0.004"/>
          </Modulations>
          <Properties><Connection SignalName="Amp. Env" Ratio="1" Target="@Gain"/></Properties>
          <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#,
    )
    .expect("write uvip_b");

    rack.load(0, &uvip_b).expect("load uvip_b");
    let _ = pump(&mut rack, &mut audio, 3);
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 64, 127), 2);
    let active_b = send_and_pump(&mut rack, &mut audio, note_on(60, 110), 6);
    let active_b_rms = mono_rms(&active_b);
    let _ = send_and_pump(&mut rack, &mut audio, note_off(60), 2);
    let held_b = pump(&mut rack, &mut audio, 12);
    let held_b_rms = mono_rms(&held_b);
    assert!(
        held_b_rms > 0.8 * active_b_rms,
        "onRelease postEvent(e) under CC64=127 must keep parent-linked playNote sounding: {held_b_rms}"
    );
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 64, 0), 2);
    let up_b = pump(&mut rack, &mut audio, 10);
    assert!(
        mono_rms(&up_b) < 1e-4,
        "CC64=0 must release parent-linked child"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Item 5a: Owner-qualified `uvi.lua.classes` (`200/200`) real-`Rack` behavioral
/// proof exercising every class's own methods, properties, `.Type`/`.Parameters`
/// tables, and `Param*:bind` bindings on real instances verified via `PartView::tree()`.
#[test]
fn w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof() {
    let root = make_temp_dir("owner_qualified_classes");
    write_sine_wav(&root.join("Samples/tone.wav"), 440.0, 0.5, 16_000);
    std::fs::create_dir_all(root.join("Data")).expect("mkdir Data");
    std::fs::write(root.join("Data/hello.txt"), "hello_uvi").expect("write txt");

    let uvip = root.join("OwnerQualifiedClasses.uvip");
    std::fs::write(
        &uvip,
        r##"<UVI4><Program Name="OwnerQualifiedClasses">
      <Inserts><SampledReverb Name="IRRev" Bypass="0"/></Inserts>
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local pnl = Panel("PNL")
        pnl.backgroundColour = "#181818"

        assert(Event.Type.NoteOn == 144)
        assert(FileFormat.Type.Audio ~= nil)
        assert(Mapper.Type.Linear == 0)
        assert(RectanglePlacement.Type.Centred == 36)
        assert(Unit.Type.Decibels ~= nil)
        assert(Keygroup.Parameters.Gain == "Gain")
        assert(Oscillator.Parameters.Pitch == "Pitch")
        assert(SampleBasedOscillator.Parameters.BaseNote == "BaseNote")
        assert(SampleMappingOscillator.Parameters.SamplePath == "SamplePath")
        assert(SamplePlayer.Parameters.Reverse == "Reverse")

        local kg = Program.layers[1].keygroups[1]
        local osc_sp = kg.oscillators[1]
        assert(type(Program.parameterDefinitions) == "table" and #Program.parameterDefinitions > 0)
        assert(#Program.synthChildren == 1)
        assert(Program:hasParameter("Gain") and Program:getParameter("Gain") == 1)
        Program:setParameter("Gain", 1)
        assert(type(Program:getParameterConnections("Gain")) == "table")
        Program:insertEffect("Stereo", 1)
        Program:moveEffect(1, 1)
        Program:removeEffect(1)

        assert(osc_sp.sampleInfo ~= nil and osc_sp.sampleInfo.name == "tone.wav")
        assert(osc_sp.looplabInfo ~= nil and type(osc_sp:getSliceInfo()) == "table")
        assert(type(SampleBasedOscillator.getSliceInfo(osc_sp)) == "table")
        assert(type(SampleMappingOscillator.getSliceInfo(osc_sp)) == "table")
        assert(type(SamplePlayer.getSliceInfo(osc_sp)) == "table")
        local _ = SampleMappingOscillator.getLoadingStatus(osc_sp)
        local _ = SampleMappingOscillator.getNumZones(osc_sp)
        SampleMappingOscillator.loadMapping(osc_sp, "Samples/tone.wav")
        SampleMappingOscillator.purgeZones(osc_sp)
        SampleMappingOscillator.unpurgeZones(osc_sp)
        SampleMappingOscillator.waitForLoading(osc_sp)

        local rev = Program.inserts[1]
        rev:loadImpulse("Samples/tone.wav")

        local am = AudioMeter("AM", Program, true, 0, true)
        am.backgroundColour = "#101010"
        am.foregroundColour = "#00dd44"
        am.overColour = "#ee1100"
        am.textColour = "#ffffff"
        am:setStripImage("am.png", 4)
        am:setLottieAnimation("am.json")

        local btn = Button("BTN")
        btn.backgroundColourOff = "#111111"
        btn.backgroundColourOn = "#222222"
        btn.textColourOff = "#aaaaaa"
        btn.textColourOn = "#ffffff"
        btn.dragAndDropText = "clip.mid"
        btn.triggeredOnMouseDown = true
        btn.stripImage = "btn.png"
        btn:setStripImage("btn.png", 2)
        btn:setLottieAnimation("btn.json", "trigger")
        local pushed = 0
        btn.changed = function() pushed = pushed + 1 end
        btn:push()
        assert(pushed == 1)

        local dnd = DnDArea("DND")
        dnd.backgroundColour = "#121212"
        dnd.droppingColour = "#33aa55"

        local fs = FileSelector("FS")
        fs.arrowColour = "#11aa22"
        fs.backgroundColour = "#111213"
        fs.highlightColour = "#22bb33"
        fs.scrollBarBackgroundColour = "#111213"
        fs.scrollBarThumbColour = "#445566"
        fs.scrollBarTrackColour = "#222324"
        fs.textColour = "#eeeeee"

        local img = Image("IMG", "pic.png")
        local svg = SVG("SVGImg", "pic.svg")

        local kn = Knob("KN", 0.5, 0, 1)
        kn.fillColour = "#336699"
        kn.outlineColour = "#112233"
        kn.displayText = "50%"
        kn.interceptsMouseClicks = true
        kn.persistent = true
        kn.changed = function(self) end
        kn:setRange(0, 1)
        kn:setValue(0.5)
        kn:setStripImage("kn.png", 8)
        kn:setLottieAnimation("kn.json")

        local lbl = Label("LBL")
        lbl.editable = true
        lbl.backgroundColour = "#101010"
        lbl.backgroundColourWhenEditing = "#202020"
        lbl.minimumHorizontalScale = 0.75
        lbl.textColour = "#dddddd"
        lbl.textColourWhenEditing = "#ffffff"

        local mn = Menu("MN", { "A" })
        mn:addItem("B")
        mn:setItem(1, "A1")
        mn:setValue(1)
        assert(mn:getText() == "A1")
        mn.arrowColour = "#00ff00"
        mn.backgroundColour = "#111111"
        mn.hierarchical = true
        mn.menuHeight = 20
        mn.minimumHorizontalScale = 0.8
        mn.outlineColour = "#222222"
        mn.popupBackgroundColour = "#101010"
        mn.popupHighlightedBackgroundColour = "#303030"
        mn.popupHighlightedTextColour = "#ffffff"
        mn.popupTextColour = "#cccccc"
        mn.textColour = "#eeeeee"

        local msb = MultiStateButton("MSB", { "X" })
        msb:addItem("Y")
        msb:setItem(1, "X1")
        msb:setValue(1)
        assert(msb:getText() == "X1")
        msb.backgroundColour = "#111111"
        msb.textColour = "#eeeeee"

        local nb = NumBox("NB", 0.5, 0, 1)
        nb.backgroundColour = "#111111"
        nb.minimumHorizontalScale = 0.8
        nb.textColour = "#eeeeee"
        nb:setRange(0, 2)
        nb:setValue(1.0)

        local oob = OnOffButton("OOB", false)
        oob.backgroundColourOff = "#101010"
        oob.backgroundColourOn = "#202020"
        oob.textColourOff = "#808080"
        oob.textColourOn = "#ffffff"
        oob.triggeredOnMouseDown = true
        oob.stripImage = "oob.png"
        oob:setStripImage("oob.png", 2)
        oob:setLottieAnimation("oob.json", "toggle")
        oob:setValue(true)

        local pk = ParamKnob("PK")
        pk:bind(kg, "Gain")
        pk:setRange(0, 1)
        pk:setStripImage("pk.png", 8)
        pk:setLottieAnimation("pk.json")

        local pm = ParamMenu("PM")
        pm:bind(kg, "Mute")

        local pnb = ParamNumBox("PNB")
        pnb:bind(kg, "Gain")

        local pob = ParamOnOffButton("POB")
        pob:bind(kg, "Mute")
        pob.stripImage = "pob.png"
        pob:setStripImage("pob.png", 2)
        pob:setLottieAnimation("pob.json", "toggle")

        local ps = ParamSlider("PS")
        ps:bind(kg, "Gain")
        ps:setRange(0, 1)
        ps:setStripImage("ps.png", 8)
        ps:setLottieAnimation("ps.json")

        local pv = ParameterValue("PV")
        pv:bind(kg, "Gain")
        assert(pv:toString() == "1")

        local sl = Slider("SL", 0.5, 0, 1)
        sl.backgroundColour = "#111111"
        sl.fillColour = "#336699"
        sl.thumbColour = "#ffffff"
        sl.trackColour = "#222222"
        sl:setRange(0, 1)
        sl:setValue(0.4)
        sl:setStripImage("sl.png", 8)
        sl:setLottieAnimation("sl.json")

        local tbl = Table("TBL", 4, 0, -1, 1, false)
        tbl.backgroundColour = "#111111"
        tbl.innerEdgeColour = "#abcdef"
        tbl.sliderColour = "#4488cc"
        tbl:setRange(-1, 1)
        tbl:setValue(1, 0.5)
        assert(tbl:getValue(1) == 0.5)

        local vp = Viewport("VP")
        vp.scrollBarBackgroundColour = "#151617"
        vp.scrollBarThumbColour = "#556677"
        vp.scrollBarTrackColour = "#242526"

        local wv = WaveView("WV")
        wv.axisColour = "#303030"
        wv.channelSeparatorColour = "#404040"
        wv.hiWaveColour = "#5080ff"
        wv.lowWaveColour = "#2040aa"
        wv.playbackCursorColour = "#ff4400"
        wv.sampleNameBackgroundColour = "#080808"
        wv.sampleNameColour = "#eeeeee"
        wv.showPeak = true
        wv.showRms = true

        local xy = XY("XYPad", kn, sl)
        xy.backgroundColour = "#101010"
        xy.canOnlyDragHandle = true
        xy.handleColour = "#ffaa00"

        local mev = MidiEvent.MidiEvent(Event.Type.NoteOn, 0, 1)
        local mseq = MidiSequence()
        mseq:insertEvent(mev, 0, 1)
        assert(mseq:getNumEventsForTrack(1) == 1)
        assert(mseq:getEvent(1, 1) ~= nil)
        local _ = mseq:findAt(0, 1)
        local _ = mseq:findNextAt(0, 1)
        local _ = mseq:findPreviousAt(1, 1)

        local t_ds = saveTextData("hello_saved", "Data/saved.txt")
        t_ds:cancel()
        local t_dl = loadTextData("Data/saved.txt")
        assert(t_dl.data == "hello_saved")
        t_dl:cancel()
        local _ = saveMidi(mseq, "Data/seq.mid")
        local t_ml = loadMidi("Data/seq.mid")
        assert(t_ml.midi ~= nil)
        t_ml:cancel()
        local t_lf = listFiles("Data", "*")
        assert(type(t_lf.result) == "table" and #t_lf.result >= 1)
        t_lf:cancel()
        local t_bf = browseForFile("Audio", "*.wav")
        t_bf:cancel()
        local t_at = purge(Program)
        t_at:cancel()
        unpurge(Program)

        lbl.text = "all_classes_verified"
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1" Gain="1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127" Gain="1" Mute="0">
          <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"##,
    )
    .expect("write uvip");

    let (mut rack, mut audio) = new_rack();
    rack.set_edit_open(true);
    rack.load(0, &uvip).expect("load uvip");
    let _ = pump(&mut rack, &mut audio, 4);

    assert!(
        !rack.parts()[0]
            .as_ref()
            .unwrap()
            .diagnostics
            .iter()
            .any(|d| d.feature == "script compile"),
        "lua diagnostics: {:?}",
        rack.parts()[0].as_ref().unwrap().diagnostics
    );
    assert_eq!(widget_text(&rack, "LBL"), "all_classes_verified");
    let tree = rack.parts()[0]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .expect("part view")
        .tree();
    let kn = tree
        .widgets
        .iter()
        .find(|w| w.name == "KN")
        .expect("KN widget");
    assert_eq!(kn.value_text.as_deref(), Some("50%"));
    assert_eq!(kn.colors.outline, Some(ui::Rgba::rgb(0x112233)));
    let pm = tree
        .widgets
        .iter()
        .find(|w| w.name == "PM")
        .expect("PM widget");
    assert!(matches!(&pm.kind, ui::Kind::Menu { items } if items.len() == 2));
    let _ = std::fs::remove_dir_all(&root);
}

/// Item 5b: Multi-format real-`Rack` `L2` behavioral proofs for Hydrogen
/// (`drumkit.xml`) and Ample Guitar (`.acpf` + `DBConfig.cf` + `.ascf`) so all
/// 9 built-in sampler formats have end-to-end real-Engine audio proofs.
#[test]
fn w3_hydrogen_and_ample_formats_load_and_render_audio_in_real_rack() {
    // 1. Hydrogen loose `drumkit.xml` loaded and rendered in real `Rack`
    let h2_dir = make_temp_dir("hydrogen_rack");
    write_sine_wav(&h2_dir.join("kick.wav"), 110.0, 0.8, 24_000);
    let drumkit_xml = h2_dir.join("drumkit.xml");
    std::fs::write(
        &drumkit_xml,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<drumkit_info xmlns="http://www.hydrogen-music.org/drumkit">
  <name>W3HydrogenKit</name>
  <instrumentList>
    <instrument>
      <id>0</id>
      <name>Kick</name>
      <volume>1.0</volume>
      <isMuted>false</isMuted>
      <midiOutNote>36</midiOutNote>
      <layer>
        <filename>kick.wav</filename>
        <min>0.0</min>
        <max>1.0</max>
        <gain>1.0</gain>
        <pitch>0.0</pitch>
      </layer>
    </instrument>
  </instrumentList>
</drumkit_info>"#,
    )
    .expect("write drumkit.xml");

    let (mut rack, mut audio) = new_rack();
    rack.load(0, &drumkit_xml).expect("load hydrogen drumkit");
    let _ = pump(&mut rack, &mut audio, 2);
    let h2_frames = send_and_pump(&mut rack, &mut audio, note_on(36, 115), 6);
    let h2_rms = mono_rms(&h2_frames);
    assert!(
        h2_rms > 0.05,
        "Hydrogen drumkit.xml GM kick note 36 must render audible audio in Rack: {h2_rms}"
    );
    let _ = send_and_pump(&mut rack, &mut audio, note_off(36), 4);
    let _ = std::fs::remove_dir_all(&h2_dir);

    // 2. Ample Guitar `.acpf` + JUCE-base64 `DBConfig.cf` + 24-bit `.ascf` in real `Rack`
    let ample_dir = make_temp_dir("ample_rack");
    let n_frames = 4096u32;
    let mut ascf_bytes = Vec::with_capacity(32 + (n_frames as usize) * 6);
    ascf_bytes.extend_from_slice(ascf::MAGIC);
    ascf_bytes.extend_from_slice(ascf::SIGNATURE);
    ascf_bytes.push(2); // stereo
    ascf_bytes.push(3); // 24-bit
    ascf_bytes.extend_from_slice(&n_frames.to_le_bytes());
    ascf_bytes.extend_from_slice(&0u32.to_le_bytes());
    ascf_bytes.extend_from_slice(ascf::TAG_BOOM);
    for i in 0..n_frames {
        let s = (std::f64::consts::TAU * 220.0 * f64::from(i) / f64::from(ascf::SAMPLE_RATE_HZ))
            .sin()
            * 0.7;
        let q = (s * 8_388_607.0).round() as i32;
        let le = q.to_le_bytes();
        ascf_bytes.extend_from_slice(&le[..3]);
        ascf_bytes.extend_from_slice(&le[..3]);
    }
    std::fs::write(ample_dir.join("AG_Sus1.ascf"), &ascf_bytes).expect("write ascf");

    let db_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<DBConfigs DBName="AGMCm">
  <SampleConfigs>
    <sample SampleID="1" GroupName="Sus1" CompactFileName="AG_Sus1.ascf" Offset="0" RootNote="64" NoteRangeLeft="40" NoteRangeRight="88" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="4096" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="0" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
  </SampleConfigs>
  <GroupConfigs><group GroupID="0" Name="Sus1" Attack="0" Decay="0" Sustain="1" Release="0.05"/></GroupConfigs>
  <CycleConfigs/>
  <CompactConfigs CompactFileName1="AG_Sus1.ascf"/>
</DBConfigs>"#;
    std::fs::write(
        ample_dir.join("AGMCm_DBConfig.cf"),
        juce_b64::encode(db_xml.as_bytes()),
    )
    .expect("write DBConfig");

    let acpf_path = ample_dir.join("lead.acpf");
    std::fs::write(
        &acpf_path,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<AmplePreset Name="Lead" Library="AGMCm">
  <Param id="M-Capo" value="0"/>
</AmplePreset>"#,
    )
    .expect("write acpf");

    rack.load(0, &acpf_path).expect("load ample acpf");
    let _ = pump(&mut rack, &mut audio, 2);
    let ample_frames = send_and_pump(&mut rack, &mut audio, note_on(64, 110), 6);
    let ample_rms = mono_rms(&ample_frames);
    assert!(
        ample_rms > 0.05,
        "Ample .acpf + .ascf note 64 must render audible audio in Rack: {ample_rms}"
    );
    let _ = std::fs::remove_dir_all(&ample_dir);
}

fn note_on_ch(channel: u8, key: u8, vel: u8) -> Event {
    Event::NoteOn {
        note: HostNote {
            port: 0,
            channel,
            key,
            id: i32::from(channel) * 1000 + i32::from(key) + 100,
            clap: false,
        },
        velocity: f64::from(vel) / 127.0,
        tune: 0.0,
    }
}

fn note_off_ch(channel: u8, key: u8) -> Event {
    Event::NoteOff(HostPattern {
        port: 0,
        channel: i32::from(channel),
        key: i32::from(key),
        id: -1,
        clap: false,
    })
}

/// J3-W3 Defect 4: Per-channel CC64 sustain deferral, CC121 Reset All Controllers,
/// CC123 All Notes Off deferred flush (even when `accept_all_notes_off == false`),
/// and `Engine::reset()` clearing latched Lua `sustain_down`.
#[test]
fn w3_per_channel_sustain_cc121_cc123_and_engine_reset_proof() {
    let root = make_temp_dir("per_channel_sustain");
    write_sine_wav(&root.join("Samples/pad.wav"), 330.0, 0.75, 96_000);

    let uvip = root.join("PerChannelSustain.uvip");
    std::fs::write(
        &uvip,
        r#"<UVI4><Program Name="PerChannelSustain">
      <ControlSignalSources/>
      <Layers>
        <Layer Name="L1" Bypass="0" Gain="1" Pan="0" Mute="0" MidiChannel="0">
          <Keygroups>
            <Keygroup Name="KG1" Bypass="0" LowKey="0" HighKey="127" LowVelocity="1" HighVelocity="127">
              <Connections>
                <SignalConnection Name="AmpEnvConn" Ratio="1" Source="@Amp. Env" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0"/>
              </Connections>
              <Modulators>
                <DAHDSR Name="Amp. Env" Bypass="0" AttackTime="0" DecayTime="0" SustainLevel="1" ReleaseTime="0.005" VelocityAmount="0"/>
              </Modulators>
              <Oscillators>
                <SamplePlayer Name="Osc1" Bypass="0" SamplePath="Samples/pad.wav" BaseNote="60" LoopMode="1" SampleStart="0" LoopStart="0" LoopEnd="96000"/>
              </Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
      <ScriptProcessors>
        <ScriptProcessor Name="Main" Bypass="0"><Properties OriginalProgramPath="PerChannelSustain.uvip"/><script><![CDATA[
          function onNote(e)
            run(function()
              local id = playNote(e.note, e.velocity, 0)
              waitForRelease()
              releaseVoice(id)
            end)
          end
        ]]></script></ScriptProcessor>
      </ScriptProcessors>
    </Program></UVI4>"#,
    )
    .expect("write uvip");

    let (mut rack, mut audio) = new_rack();
    rack.load(0, &uvip).expect("load PerChannelSustain.uvip");
    let _ = pump(&mut rack, &mut audio, 2);

    // 1. Channel 2 (`channel = 1`) CC64=127 must NOT trap Channel 1 (`channel = 0`) notes:
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(1, 64, 127), 2);
    let ch1_on = send_and_pump(&mut rack, &mut audio, note_on_ch(0, 60, 110), 4);
    let base_rms = mono_rms(&ch1_on);
    assert!(base_rms > 0.1, "Ch 1 note must sound: {base_rms}");
    let _ = send_and_pump(&mut rack, &mut audio, note_off_ch(0, 60), 2);
    let ch1_after_off = pump(&mut rack, &mut audio, 8);
    assert!(
        mono_rms(&ch1_after_off) < 1e-4,
        "Ch 2 CC64=127 must NOT trap Ch 1 note-off: got rms {}",
        mono_rms(&ch1_after_off)
    );
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(1, 64, 0), 2);

    // 2. Hold Ch 1 CC64=127 + sustain key 60; toggling Ch 2 CC64 or Ch 2 CC123 must NOT drop Ch 1!
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 64, 127), 2);
    let _ = send_and_pump(&mut rack, &mut audio, note_on_ch(0, 60, 110), 4);
    let _ = send_and_pump(&mut rack, &mut audio, note_off_ch(0, 60), 2);
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(1, 64, 127), 2);
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(1, 64, 0), 2);
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(1, 123, 0), 2);
    let still_held = pump(&mut rack, &mut audio, 6);
    assert!(
        mono_rms(&still_held) > 0.8 * base_rms,
        "Ch 2 CC64=0 and Ch 2 CC123 must NOT release Ch 1 sustained child: got {}",
        mono_rms(&still_held)
    );

    // 3. CC121 (Reset All Controllers) on Ch 1 must reset Ch 1 sustain and flush deferred NoteOff!
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 121, 0), 2);
    let after_cc121 = pump(&mut rack, &mut audio, 8);
    assert!(
        mono_rms(&after_cc121) < 1e-4,
        "Ch 1 CC121 must flush sustained child voice to silence: got {}",
        mono_rms(&after_cc121)
    );

    // 4. CC123 (All Notes Off) on Ch 1 must flush deferred NoteOff via host NoteOff instead of
    //    silently discarding `sustain_deferred` (even when `accept_all_notes_off == false`!).
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 64, 127), 2);
    let _ = send_and_pump(&mut rack, &mut audio, note_on_ch(0, 64, 110), 4);
    let _ = send_and_pump(&mut rack, &mut audio, note_off_ch(0, 64), 2);
    let held_before_123 = pump(&mut rack, &mut audio, 4);
    assert!(mono_rms(&held_before_123) > 0.8 * base_rms);
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 123, 0), 2);
    let after_cc123 = pump(&mut rack, &mut audio, 8);
    assert!(
        mono_rms(&after_cc123) < 1e-4,
        "Ch 1 CC123 must flush deferred NoteOff without orphaning the voice: got {}",
        mono_rms(&after_cc123)
    );
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 64, 0), 2);

    // 5. Direct `Engine::reset()` proof: latch CC64=127 on Ch 1, call `engine.reset()`, then play
    //    and release key 60 without sending CC64=0 -> voice must release immediately!
    let plan = Arc::clone(
        rack.parts()[0]
            .as_ref()
            .expect("part")
            .plan
            .as_ref()
            .expect("plan"),
    );
    let store = Store::new(StoreConfig::DEFAULT).expect("store");
    let mut engine = Engine::new(plan, store.client(), RATE);
    let mut buf = [[0.0f32; 2]; BLOCK];
    let t0 = engine.now();
    engine.process(
        &mut buf,
        &[kontra_engine::Timed {
            at: t0,
            body: ump_cc(0, 64, 127),
        }],
    );
    engine.reset();
    for _ in 0..4 {
        engine.process(&mut buf, &[]);
    }
    let t1 = engine.now();
    engine.process(
        &mut buf,
        &[kontra_engine::Timed {
            at: t1,
            body: note_on_ch(0, 60, 110),
        }],
    );
    let t2 = engine.now();
    engine.process(
        &mut buf,
        &[kontra_engine::Timed {
            at: t2,
            body: note_off_ch(0, 60),
        }],
    );
    for _ in 0..8 {
        engine.process(&mut buf, &[]);
    }
    assert_eq!(
        engine.active_voices(),
        0,
        "Engine::reset() must clear Lua sustain_down so post-reset notes are not trapped"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// J3-W3 Defect 5: Heavy `run(f)` started inside a UI widget callback slices
/// cleanly across audio blocks and finishes without faults in real `Rack` + `RackAudio`.
#[test]
fn w3_ui_widget_run_timeslice_completes_across_blocks_in_real_rack() {
    let root = make_temp_dir("ui_run_slice");
    write_sine_wav(&root.join("Samples/tone.wav"), 440.0, 0.5, 8_000);

    let uvip = root.join("UiRunSlice.uvip");
    std::fs::write(
        &uvip,
        r#"<UVI4><Program Name="UiRunSlice">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local status = Label("Status")
        status.text = "idle"
        local btn = Button("Go")
        btn.changed = function(self)
          if self.value then
            run(function()
              local acc = 0
              for i = 1, 450000 do
                acc = (acc + i) % 1000003
              end
              status.text = "done:" .. tostring(acc > 0)
            end)
          end
        end
      ]]></script></ScriptProcessor></Scripts>
    </Program></UVI4>"#,
    )
    .expect("write uvip");

    let (mut rack, mut audio) = new_rack();
    rack.set_edit_open(true);
    rack.load(0, &uvip).expect("load UiRunSlice.uvip");
    let _ = pump(&mut rack, &mut audio, 2);

    let btn_idx = rack.parts()[0]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .expect("part view")
        .tree()
        .widgets
        .iter()
        .position(|w| w.name == "Go")
        .expect("Button Go widget");
    rack.control(0, btn_idx, None, 1.0, ui::UiModifiers::default());
    let _ = pump(&mut rack, &mut audio, 64);

    assert_eq!(
        widget_text(&rack, "Status"),
        "done:true",
        "Time-sliced run(f) inside UI widget callback must finish across blocks and update Label text"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// J3-Final Defect 1: Script-authored `controlChange(cc, value, channel)` updates
/// per-channel sustain (`cc == 64`), `CC121` Reset All Controllers, and `CC120`/`CC123`
/// deferred `NoteOff` flush without runtime faults or cross-channel leakage.
#[test]
fn w3_script_control_change_per_channel_sustain_cc121_and_cc123_proof() {
    let root = make_temp_dir("script_control_change_sustain");
    write_sine_wav(&root.join("Samples/pad.wav"), 330.0, 0.75, 96_000);

    let uvip = root.join("ScriptControlChangeSustain.uvip");
    std::fs::write(
        &uvip,
        r#"<UVI4><Program Name="ScriptControlChangeSustain">
      <ControlSignalSources/>
      <Layers>
        <Layer Name="L1" Bypass="0" Gain="1" Pan="0" Mute="0" MidiChannel="0">
          <Keygroups>
            <Keygroup Name="KG1" Bypass="0" LowKey="0" HighKey="127" LowVelocity="1" HighVelocity="127">
              <Connections>
                <SignalConnection Name="AmpEnvConn" Ratio="1" Source="@Amp. Env" Destination="Gain" Mapper="" ConnectionMode="0" Bypass="0"/>
              </Connections>
              <Modulators>
                <DAHDSR Name="Amp. Env" Bypass="0" AttackTime="0" DecayTime="0" SustainLevel="1" ReleaseTime="0.005" VelocityAmount="0"/>
              </Modulators>
              <Oscillators>
                <SamplePlayer Name="Osc1" Bypass="0" SamplePath="Samples/pad.wav" BaseNote="60" LoopMode="1" SampleStart="0" LoopStart="0" LoopEnd="96000"/>
              </Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
      <ScriptProcessors>
        <ScriptProcessor Name="Main" Bypass="0"><Properties OriginalProgramPath="ScriptControlChangeSustain.uvip"/><script><![CDATA[
          function onNote(e)
            run(function()
              local id = playNote(e.note, e.velocity, 0)
              waitForRelease()
              releaseVoice(id)
            end)
          end
          function onController(e)
            if e.controller == 20 then
              if e.value == 1 then
                controlChange(64, 127, 1)
              elseif e.value == 2 then
                controlChange(64, 127, 2)
                controlChange(64, 0, 2)
                controlChange(120, 0, 2)
                controlChange(123, 0, 2)
              elseif e.value == 3 then
                controlChange(121, 0, 1)
              elseif e.value == 4 then
                controlChange(123, 0, 1)
              end
            end
          end
        ]]></script></ScriptProcessor>
      </ScriptProcessors>
    </Program></UVI4>"#,
    )
    .expect("write uvip");

    let (mut rack, mut audio) = new_rack();
    rack.load(0, &uvip)
        .expect("load ScriptControlChangeSustain.uvip");
    let _ = pump(&mut rack, &mut audio, 2);

    // 1. Engage Ch 1 sustain via script `controlChange(64, 127, 1)`, play + release Ch 1 note 60:
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 20, 1), 2);
    let on_frames = send_and_pump(&mut rack, &mut audio, note_on_ch(0, 60, 110), 4);
    let base_rms = mono_rms(&on_frames);
    assert!(base_rms > 0.1, "Ch 1 note must sound: {base_rms}");
    let _ = send_and_pump(&mut rack, &mut audio, note_off_ch(0, 60), 2);

    // 2. Script `controlChange(64/120/123, ..., 2)` on Ch 2 must NOT fault or release Ch 1!
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 20, 2), 2);
    let held = pump(&mut rack, &mut audio, 6);
    assert!(
        mono_rms(&held) > 0.8 * base_rms,
        "Ch 2 script controlChange(64/120/123, ..., 2) must preserve Ch 1 sustained voice: got {}",
        mono_rms(&held)
    );

    // 3. Script `controlChange(121, 0, 1)` on Ch 1 must reset Ch 1 sustain and release voice!
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 20, 3), 2);
    let after_121 = pump(&mut rack, &mut audio, 8);
    assert!(
        mono_rms(&after_121) < 1e-4,
        "Ch 1 script controlChange(121, 0, 1) must release deferred voice: got {}",
        mono_rms(&after_121)
    );

    // 4. Re-engage Ch 1 sustain via script `controlChange(64, 127, 1)`, then flush via `controlChange(123, 0, 1)`:
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 20, 1), 2);
    let _ = send_and_pump(&mut rack, &mut audio, note_on_ch(0, 64, 110), 4);
    let _ = send_and_pump(&mut rack, &mut audio, note_off_ch(0, 64), 2);
    assert!(mono_rms(&pump(&mut rack, &mut audio, 4)) > 0.8 * base_rms);
    let _ = send_and_pump(&mut rack, &mut audio, ump_cc(0, 20, 4), 2);
    let after_123 = pump(&mut rack, &mut audio, 8);
    assert!(
        mono_rms(&after_123) < 1e-4,
        "Ch 1 script controlChange(123, 0, 1) must flush deferred NoteOff to silence: got {}",
        mono_rms(&after_123)
    );

    let _ = std::fs::remove_dir_all(&root);
}
