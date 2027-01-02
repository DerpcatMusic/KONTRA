//! Full-rack UVI Lua behavioral coroutine, MIDI, callback, and widget parity tests.
#![cfg(feature = "compat")]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use crate::support;

mod behavioral_coroutines_and_midi {
    use std::path::Path;
    use std::sync::Arc;

    use kontra_engine::{Engine, Plan, Region, Zone, ir};
    use kontra_host::rack::{Rack, RenderMode};
    use kontra_protocol::edit::EditOp;
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
    use kontra_ui_model as ui;

    use super::support::{
        BLOCK, RATE, TempDir, make_editor_part as test_part, midi_note_off as note_off,
        midi_note_off_ch as note_off_ch, midi_note_on as note_on, new_offline_rack as new_rack,
        note_on_midi as note_on_ch, pump, rms_mono as mono_rms, rms_stereo as stereo_rms,
        send_and_pump, ump_cc, widget_text, write_sine_wav as write_sine_wav_cues,
    };

    fn write_sine_wav(path: &Path, hz: f64, amp: f64, frames: usize) {
        write_sine_wav_cues(path, hz, amp, frames, &[]);
    }

    fn make_temp_dir(tag: &str) -> TempDir {
        TempDir::with_samples(tag)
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
            widget_text(&rack, 0, "Status"),
            "order=run1_start,run2_start,parent_after,spawn_start|runs=0|spawn=0"
        );

        // NoteOff: ALL THREE parked coroutines (2x `run()` + 1x `spawn()`) MUST wake
        // immediately on this block (no 10-minute hang!) and release both voices.
        let _ = send_and_pump(&mut rack, &mut audio, note_off(60), 4);
        assert_eq!(
            widget_text(&rack, 0, "Status"),
            "order=run1_start,run2_start,parent_after,spawn_start|runs=2|spawn=1"
        );

        let tail_audio = pump(&mut rack, &mut audio, 8);
        let tail_rms = mono_rms(&tail_audio);
        assert!(
            tail_rms < 1e-4,
            "run()-spawned voices must release cleanly after waitForRelease() wakes: {tail_rms}"
        );
    }

    /// Item 2: `ParameterValue` & `Param*` string hierarchy paths and `"*"` wildcard
    /// multi-target bindings broadcast parameter updates across matching layers and
    /// keygroups, return primary-element values on read, and fire `changed` once per write.
    #[test]
    fn w3_parameter_value_string_paths_and_wildcards_drive_multi_layer_audio_and_coalesce_changed()
    {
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
            widget_text(&rack, 0, "Status"),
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
            widget_text(&rack, 0, "Status"),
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
            widget_text(&rack, 0, "Status"),
            "bound=true,true,true|val=0.25|kgs=0.25,0.25,0.25|hits=1,0|lknob=0.00"
        );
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
        assert_eq!(widget_text(&rack, 0, "Status"), "key_released");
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
        assert_eq!(widget_text(&rack, 0, "LBL"), "all_classes_verified");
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
            widget_text(&rack, 0, "Status"),
            "done:true",
            "Time-sliced run(f) inside UI widget callback must finish across blocks and update Label text"
        );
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
    }
}

mod parity_callbacks_and_widgets {
    use kontra_ui_model as ui;

    use super::support::{
        BLOCK, RATE, TempDir, estimate_hz_rate, midi_note_off as note_off, midi_note_on as note_on,
        new_offline_rack as new_rack, pump, render_stereo_note, rms_slice as rms, set_ctrl,
        ump_aftertouch, ump_cc, ump_pitch_bend, ump_poly_at, ump_program_change,
        widget_index as widget_index_in, widget_text as widget_text_in, write_sine_wav,
        write_wav_mono as write_wav,
    };

    fn make_temp_dir(tag: &str) -> TempDir {
        TempDir::with_samples(tag)
    }

    #[test]
    fn l2_callbacks_on_load_into_slot_on_note_depressed_and_on_event() {
        let root = make_temp_dir("callbacks");
        write_sine_wav(&root.join("Samples/tone.wav"), 440.0, 0.7, 16_000, &[]);

        // Program 1: verifies onLoadIntoSlot(slotIndex) and onNoteDepressed(e) alongside onNote/onRelease.
        let uvip_slot = root.join("SlotAndDepressed.uvip");
        std::fs::write(
        &uvip_slot,
        r#"<UVI4><Program Name="SlotAndDepressed">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local slot_lbl = Label("SlotLbl")
        slot_lbl.text = "none"
        local dep_lbl = Label("DepLbl")
        dep_lbl.text = "none"
        local rel_count = 0

        function onLoadIntoSlot(slotIndex)
            local osc = Program.layers[1].keygroups[1].oscillators[1]
            local task = loadSample(osc, "Samples/tone.wav")
            slot_lbl.text = "slot:" .. tostring(slotIndex) .. ":rt=" .. tostring(task ~= nil)
        end

        function onNote(e)
            playNote(e.note, e.velocity)
        end

        function onNoteDepressed(e, voiceId)
            dep_lbl.text = string.format("dep:%d:%s:rel=%d", e.note, tostring(voiceId ~= nil), rel_count)
        end

        function onRelease(e)
            rel_count = rel_count + 1
            dep_lbl.text = string.format("dep:%d:true:rel=%d", e.note, rel_count)
            postEvent(e)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#,
    )
    .expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        // Install into rack part index 2 (1-based slotIndex = 3).
        rack.load(2, &uvip_slot).expect("load into slot 2");
        pump(&mut rack, &mut audio, 4);
        assert_eq!(widget_text_in(&rack, 2, "SlotLbl"), "slot:3:rt=true");

        let on = [(0u32, note_on(64, 100))];
        let off = [(0u32, note_off(64))];
        audio.process(BLOCK, &on);
        pump(&mut rack, &mut audio, 2);
        audio.process(BLOCK, &off);
        pump(&mut rack, &mut audio, 4);
        assert_eq!(widget_text_in(&rack, 2, "DepLbl"), "dep:64:true:rel=1");

        // Program 1b: onNoteDepressed WITHOUT onRelease releases voices cleanly (no hanging note).
        let uvip_dep_only = root.join("DepOnly.uvip");
        std::fs::write(
            &uvip_dep_only,
            r#"<UVI4><Program Name="DepOnly">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local dep_only = Label("DepOnlyLbl")
        dep_only.text = "0"
        function onNoteDepressed(e, voiceId)
            dep_only.text = "dep:" .. tostring(e.note)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#,
        )
        .expect("write dep-only uvip");
        rack.load(0, &uvip_dep_only).expect("load dep-only");
        pump(&mut rack, &mut audio, 3);
        audio.process(BLOCK, &[(0, note_on(60, 100))]);
        pump(&mut rack, &mut audio, 4);
        audio.process(BLOCK, &[(0, note_off(60))]);
        pump(&mut rack, &mut audio, 12);
        audio.process(BLOCK, &[]);
        let tail_l: Vec<f32> = audio.output(0, BLOCK).iter().map(|s| s[0]).collect();
        assert_eq!(widget_text_in(&rack, 0, "DepOnlyLbl"), "dep:60");
        assert!(
            rms(&tail_l) < 1e-3,
            "onNoteDepressed without onRelease must not hang voices, rms={}",
            rms(&tail_l)
        );

        // Program 2: verifies unified `onEvent(e)` handles NoteOn, NoteOff, CC, PitchBend, AfterTouch, PolyAT, ProgramChange.
        let uvip_ev = root.join("OnEvent.uvip");
        std::fs::write(
            &uvip_ev,
            r#"<UVI4><Program Name="OnEvent">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local ev_lbl = Label("EvLbl")
        ev_lbl.text = ""
        local seen = {}
        function onEvent(e)
            if e.type == Event.NoteOn then
                seen.note = e.note
                postEvent(e)
            elseif e.type == Event.NoteOff then
                seen.off = e.note
                postEvent(e)
            elseif e.type == Event.ControlChange then
                seen.cc = e.controller
            elseif e.type == Event.PitchBend then
                seen.pb = 1
            elseif e.type == Event.AfterTouch then
                seen.at = e.value
            elseif e.type == Event.PolyAfterTouch then
                seen.pat = e.note
            elseif e.type == Event.ProgramChange then
                seen.pc = e.program
            end
            ev_lbl.text = string.format(
                "n=%s,o=%s,cc=%s,pb=%s,at=%s,pat=%s,pc=%s",
                tostring(seen.note), tostring(seen.off), tostring(seen.cc),
                tostring(seen.pb), tostring(seen.at), tostring(seen.pat), tostring(seen.pc)
            )
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#,
        )
        .expect("write onEvent uvip");

        rack.load(0, &uvip_ev).expect("load onEvent");
        pump(&mut rack, &mut audio, 3);
        audio.process(
            BLOCK,
            &[
                (0, note_on(60, 100)),
                (4, ump_cc(0, 74, 80)),
                (8, ump_pitch_bend(0, 12000)),
                (12, ump_aftertouch(0, 55)),
                (16, ump_poly_at(0, 60, 42)),
                (20, ump_program_change(0, 7)),
                (24, note_off(60)),
            ],
        );
        pump(&mut rack, &mut audio, 4);
        assert_eq!(
            widget_text_in(&rack, 0, "EvLbl"),
            "n=60,o=60,cc=74,pb=1,at=55,pat=60,pc=7"
        );
    }

    #[test]
    fn l2_midi_flags_data_entry_nrpn_rpn_filter_in_rack_audio() {
        let root = make_temp_dir("midi-flags");
        write_sine_wav(&root.join("Samples/tone.wav"), 440.0, 0.5, 4_096, &[]);
        let uvip = root.join("MidiFlags.uvip");
        std::fs::write(
            &uvip,
            r#"<UVI4><Program Name="MidiFlags">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local log_lbl = Label("Log")
        log_lbl.text = ""
        local hits = {}
        local b_de = Button("EnableDE")
        b_de.changed = function() enable_data_entry_as_cc(true) end
        local b_nrpn = Button("EnableNRPN")
        b_nrpn.changed = function() enable_nrpn_as_cc(true) end
        local b_rpn = Button("EnableRPN")
        b_rpn.changed = function() enable_rpn_as_cc(true) end
        local b_rpn_off = Button("DisableRPN")
        b_rpn_off.changed = function() enable_rpn_as_cc(false) end

        function onController(e)
            table.insert(hits, tostring(e.controller) .. "=" .. tostring(e.value))
            log_lbl.text = table.concat(hits, ",")
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#,
        )
        .expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 3);

        // By default all three flags are false: CC 6, 38, 98, 99, 100, 101 must be filtered out; CC 74 passes.
        audio.process(
            BLOCK,
            &[
                (0, ump_cc(0, 6, 10)),
                (2, ump_cc(0, 38, 11)),
                (4, ump_cc(0, 98, 12)),
                (6, ump_cc(0, 99, 13)),
                (8, ump_cc(0, 100, 14)),
                (10, ump_cc(0, 101, 15)),
                (12, ump_cc(0, 74, 99)),
            ],
        );
        pump(&mut rack, &mut audio, 3);
        assert_eq!(widget_text_in(&rack, 0, "Log"), "74=99");

        // Enable Data Entry as CC -> CC 6 and CC 38 now arrive in onController.
        let de_idx = widget_index_in(&rack, 0, "EnableDE");
        set_ctrl(&mut rack, 0, de_idx, 1.0);
        pump(&mut rack, &mut audio, 2);
        audio.process(BLOCK, &[(0, ump_cc(0, 6, 21)), (4, ump_cc(0, 38, 22))]);
        pump(&mut rack, &mut audio, 3);
        assert_eq!(widget_text_in(&rack, 0, "Log"), "74=99,6=21,38=22");

        // Enable NRPN as CC -> CC 98 and CC 99 now arrive.
        let nrpn_idx = widget_index_in(&rack, 0, "EnableNRPN");
        set_ctrl(&mut rack, 0, nrpn_idx, 1.0);
        pump(&mut rack, &mut audio, 2);
        audio.process(BLOCK, &[(0, ump_cc(0, 98, 31)), (4, ump_cc(0, 99, 32))]);
        pump(&mut rack, &mut audio, 3);
        assert_eq!(
            widget_text_in(&rack, 0, "Log"),
            "74=99,6=21,38=22,98=31,99=32"
        );

        // Enable RPN as CC -> CC 100 and CC 101 now arrive; then disabling blocks them again.
        let rpn_idx = widget_index_in(&rack, 0, "EnableRPN");
        set_ctrl(&mut rack, 0, rpn_idx, 1.0);
        pump(&mut rack, &mut audio, 2);
        audio.process(BLOCK, &[(0, ump_cc(0, 100, 41)), (4, ump_cc(0, 101, 42))]);
        pump(&mut rack, &mut audio, 3);
        assert_eq!(
            widget_text_in(&rack, 0, "Log"),
            "74=99,6=21,38=22,98=31,99=32,100=41,101=42"
        );

        let rpn_off_idx = widget_index_in(&rack, 0, "DisableRPN");
        set_ctrl(&mut rack, 0, rpn_off_idx, 1.0);
        pump(&mut rack, &mut audio, 2);
        audio.process(BLOCK, &[(0, ump_cc(0, 100, 55))]);
        pump(&mut rack, &mut audio, 3);
        assert_eq!(
            widget_text_in(&rack, 0, "Log"),
            "74=99,6=21,38=22,98=31,99=32,100=41,101=42"
        );
    }

    #[test]
    fn l2_remove_layer_from_active_ids_and_set_voice_parameter_affect_audio() {
        let root = make_temp_dir("voice-and-layers");
        write_sine_wav(&root.join("Samples/low220.wav"), 220.0, 0.8, 24_000, &[]);
        write_sine_wav(&root.join("Samples/high880.wav"), 880.0, 0.8, 24_000, &[]);

        // Stepped sample: first 2400 frames (50 ms at 48 kHz) silent, then 0.8 DC-free 440 Hz tone.
        let mut stepped = vec![0.0f32; 2400];
        for i in 0..8000 {
            stepped.push(
                ((std::f64::consts::TAU * 440.0 * i as f64 / f64::from(RATE)).sin() * 0.8) as f32,
            );
        }
        write_wav(&root.join("Samples/stepped.wav"), &stepped, &[]);

        let uvip = root.join("VoicePar.uvip");
        std::fs::write(
        &uvip,
        r#"<UVI4><Program Name="VoicePar">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local mode = Knob("Mode", 0, 0, 8, true)
        function onNote(e)
            local m = math.floor(mode.value + 0.5)
            if m == 0 then
                -- Only layer 1 active after removing layer 2 from active IDs.
                removeLayerFromActiveIds(2)
                removeLayerFromActiveIds(3)
                playNote(e.note, e.velocity)
            elseif m == 1 then
                -- 2-arg form with both string layer name AND integer index.
                addLayerToActiveIds(2)
                addLayerToActiveIds(3)
                local id = playNote(e.note, e.velocity)
                removeLayerFromActiveIds(id, "L2")
                removeLayerFromActiveIds(id, 3)
            elseif m == 2 then
                -- SampleStartMillisecond skips 50 ms silent prefix on layer 3.
                addLayerToActiveIds(3)
                local id = playNote(e.note, e.velocity, -1, 3)
                setVoiceParameter(SampleStartMillisecond, id, 55)
            elseif m == 3 then
                -- Volume attenuation via setVoiceParameter.
                local id = playNote(e.note, e.velocity, -1, 1)
                setVoiceParameter("Volume", id, 0.25, false, true)
            elseif m == 4 then
                -- Pitch shift +12 semitones via setVoiceParameter (220 Hz -> 440 Hz).
                local id = playNote(e.note, e.velocity, -1, 1)
                setVoiceParameter("Tune", id, 12, false, true)
            elseif m == 5 then
                -- Hard-right pan via setVoiceParameter.
                local id = playNote(e.note, e.velocity, -1, 1)
                setVoiceParameter("Pan", id, 1.0, false, true)
            elseif m == 6 then
                -- FadeIn via setVoiceParameter (20 ms ramp from 0 -> audible later).
                local id = playNote(e.note, e.velocity, -1, 1)
                setVoiceParameter("FadeIn", id, 20)
            elseif m == 7 then
                -- FadeOut via setVoiceParameter (5 ms ramp down -> quieter at end).
                local id = playNote(e.note, e.velocity, -1, 1)
                setVoiceParameter("FadeOut", id, 5)
            elseif m == 8 then
                -- VolumedB (-12 dB) + Detune (+12 semitones) via setVoiceParameter.
                local id = playNote(e.note, e.velocity, -1, 1)
                setVoiceParameter("VolumedB", id, -12, false, true)
                setVoiceParameter("Detune", id, 12, false, true)
            end
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers>
        <Layer Name="L1"><Keygroups>
          <Keygroup Name="KG1" LowKey="0" HighKey="127">
            <Oscillators><SamplePlayer SamplePath="Samples/low220.wav" BaseNote="60"/></Oscillators>
          </Keygroup>
        </Keygroups></Layer>
        <Layer Name="L2"><Keygroups>
          <Keygroup Name="KG2" LowKey="0" HighKey="127">
            <Oscillators><SamplePlayer SamplePath="Samples/high880.wav" BaseNote="60"/></Oscillators>
          </Keygroup>
        </Keygroups></Layer>
        <Layer Name="L3"><Keygroups>
          <Keygroup Name="KG3" LowKey="0" HighKey="127">
            <Oscillators><SamplePlayer SamplePath="Samples/stepped.wav" BaseNote="60"/></Oscillators>
          </Keygroup>
        </Keygroups></Layer>
      </Layers>
    </Program></UVI4>"#,
    )
    .expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 3);
        let mode_idx = widget_index_in(&rack, 0, "Mode");

        // Mode 0: 1-arg removeLayerFromActiveIds leaves only Layer 1 (220 Hz).
        let m0 = render_stereo_note(&mut rack, &mut audio, 60, 127, 20);
        let m0_l: Vec<f32> = m0.iter().map(|s| s[0]).collect();
        assert!(rms(&m0_l) > 0.2, "layer 1 audible");
        let hz0 = estimate_hz_rate(&m0_l);
        assert!((hz0 - 220.0).abs() < 25.0, "expected ~220 Hz, got {hz0}");

        // Mode 1: 2-arg removeLayerFromActiveIds(id, 2) leaves only Layer 1 (220 Hz).
        set_ctrl(&mut rack, 0, mode_idx, 1.0);
        pump(&mut rack, &mut audio, 2);
        let m1 = render_stereo_note(&mut rack, &mut audio, 60, 127, 20);
        let m1_l: Vec<f32> = m1.iter().map(|s| s[0]).collect();
        let hz1 = estimate_hz_rate(&m1_l);
        assert!((hz1 - 220.0).abs() < 25.0, "expected ~220 Hz, got {hz1}");

        // Mode 2: SampleStartMillisecond skips the 50 ms silent prefix (2400 frames).
        set_ctrl(&mut rack, 0, mode_idx, 2.0);
        pump(&mut rack, &mut audio, 2);
        let m2 = render_stereo_note(&mut rack, &mut audio, 60, 127, 6);
        let m2_first_l: Vec<f32> = m2[..512].iter().map(|s| s[0]).collect();
        assert!(
            rms(&m2_first_l) > 0.15,
            "SampleStartMillisecond must skip silent prefix, rms={}",
            rms(&m2_first_l)
        );

        // Mode 3: Volume attenuation ~0.25x compared to Mode 0.
        set_ctrl(&mut rack, 0, mode_idx, 3.0);
        pump(&mut rack, &mut audio, 2);
        let m3 = render_stereo_note(&mut rack, &mut audio, 60, 127, 16);
        let m3_l: Vec<f32> = m3.iter().map(|s| s[0]).collect();
        assert!(
            rms(&m3_l) > 0.03 && rms(&m3_l) < rms(&m0_l) * 0.5,
            "Volume=0.25 should attenuate: base={} atten={}",
            rms(&m0_l),
            rms(&m3_l)
        );

        // Mode 4: Tune +12 semitones shifts 220 Hz -> ~440 Hz.
        set_ctrl(&mut rack, 0, mode_idx, 4.0);
        pump(&mut rack, &mut audio, 2);
        let m4 = render_stereo_note(&mut rack, &mut audio, 60, 127, 20);
        let m4_l: Vec<f32> = m4.iter().map(|s| s[0]).collect();
        let hz4 = estimate_hz_rate(&m4_l);
        assert!((hz4 - 440.0).abs() < 35.0, "expected ~440 Hz, got {hz4}");

        // Mode 5: Hard right pan (R >> L).
        set_ctrl(&mut rack, 0, mode_idx, 5.0);
        pump(&mut rack, &mut audio, 2);
        let m5 = render_stereo_note(&mut rack, &mut audio, 60, 127, 12);
        let l_rms = rms(&m5.iter().map(|s| s[0]).collect::<Vec<_>>());
        let r_rms = rms(&m5.iter().map(|s| s[1]).collect::<Vec<_>>());
        assert!(
            r_rms > l_rms * 3.0,
            "expected right pan: L={l_rms} R={r_rms}"
        );

        // Mode 6: FadeIn rises from quiet start to louder tail.
        set_ctrl(&mut rack, 0, mode_idx, 6.0);
        pump(&mut rack, &mut audio, 2);
        let m6 = render_stereo_note(&mut rack, &mut audio, 60, 127, 16);
        let m6_head = rms(&m6[..256].iter().map(|s| s[0]).collect::<Vec<_>>());
        let m6_tail = rms(&m6[m6.len() - 512..]
            .iter()
            .map(|s| s[0])
            .collect::<Vec<_>>());
        assert!(
            m6_tail > m6_head * 2.0 && m6_tail > 0.15,
            "FadeIn must ramp up: head={m6_head} tail={m6_tail}"
        );

        // Mode 7: FadeOut decays from audible start to silence.
        set_ctrl(&mut rack, 0, mode_idx, 7.0);
        pump(&mut rack, &mut audio, 2);
        let m7 = render_stereo_note(&mut rack, &mut audio, 60, 127, 12);
        let m7_head = rms(&m7[..256].iter().map(|s| s[0]).collect::<Vec<_>>());
        let m7_tail = rms(&m7[m7.len() - 512..]
            .iter()
            .map(|s| s[0])
            .collect::<Vec<_>>());
        assert!(
            m7_head > 0.1 && m7_tail < m7_head * 0.25,
            "FadeOut must decay: head={m7_head} tail={m7_tail}"
        );

        // Mode 8: VolumedB (-12 dB -> ~0.25x) + Detune (+12 st -> ~440 Hz).
        set_ctrl(&mut rack, 0, mode_idx, 8.0);
        pump(&mut rack, &mut audio, 2);
        let m8 = render_stereo_note(&mut rack, &mut audio, 60, 127, 20);
        let m8_l: Vec<f32> = m8.iter().map(|s| s[0]).collect();
        assert!(
            rms(&m8_l) > 0.03 && rms(&m8_l) < rms(&m0_l) * 0.5,
            "VolumedB=-12 should attenuate: base={} atten={}",
            rms(&m0_l),
            rms(&m8_l)
        );
        let hz8 = estimate_hz_rate(&m8_l);
        assert!(
            (hz8 - 440.0).abs() < 35.0,
            "Detune +12 st expected ~440 Hz, got {hz8}"
        );
    }

    #[test]
    fn l2_all_remaining_timing_voice_midi_key_and_purge_globals() {
        let root = make_temp_dir("globals");
        write_sine_wav(&root.join("Samples/tone.wav"), 330.0, 0.7, 16_000, &[]);

        let uvip = root.join("AllGlobals.uvip");
        std::fs::write(
        &uvip,
        r##"<UVI4><Program Name="AllGlobals">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        makePerformanceView()
        setSize(640, 320)
        setHeight(340)
        setBackground("bg.png")
        setBackgroundColour("#102030")

        local k = Knob("GridKnob", 0.5, 0, 1)
        moveControl(k, 2, 1)
        local out_lbl = Label("Out")
        out_lbl.text = ""
        local b_purge = Button("PurgeBtn")
        b_purge.changed = function() purge(Program.layers[1]) end
        local b_unpurge = Button("UnpurgeBtn")
        b_unpurge.changed = function() unpurge(Program.layers[1]) end

        function onInit()
            setKeyColour(60, "#00ff00")
            resetKeyColour(60)
        end

        function onNote(e)
            local sr = getSamplingRate()
            local bpm = getTempo()
            local num, den = getTimeSignature()
            local beat_ms = getBeatDuration()
            local bar_ms = getBarDuration()
            local note_ms = getNoteDuration()
            local bt = getBeatTime()
            local rbt = getRunningBeatTime()
            local b2m = beat2ms(1)
            local m2b = ms2beat(500)
            local m2s = ms2samples(10)
            local s2m = samples2ms(480)
            local kd = isKeyDown(e.note)
            local nh = isNoteHeld()
            local okd = isOctaveKeyDown(e.note)
            local cc1 = getCC(1)

            local id = playNote(e.note, e.velocity)
            setSampleOffset(id, 1)
            changeVolume(id, 0.9, false, true)
            changeVolumedB(id, -1, false, true)
            changeTune(id, 0, false, true)
            changePan(id, 0, false, true)
            fadein(id, 2, false)
            fade(id, 0.8, 2)
            fade2(id, 0.8, 0.9, 2)

            controlChange(1, 64, 1)
            pitchBend(0.25, 1)
            afterTouch(40, 1)
            programChange(2, 1)
            postMidiEvent(MidiEvent(Event.ControlChange, 0, 1), 0)

            spawn(function()
                waitBeat(0.05)
                out_lbl.text = string.format(
                    "sr=%d,bpm=%d,ts=%d/%d,bd=%d,bar=%d,nd=%d,b2m=%d,m2b=%.1f,m2s=%d,s2m=%d,kd=%s,nh=%s,okd=%s,cc=%d,bt=%.1f,rbt=%.1f",
                    math.floor(sr), math.floor(bpm), num or 4, den or 4,
                    math.floor(beat_ms), math.floor(bar_ms), math.floor(note_ms),
                    math.floor(b2m), m2b, math.floor(m2s), math.floor(s2m),
                    tostring(kd), tostring(nh), tostring(okd), cc1 or 0, bt or 0, rbt or 0
                )
            end)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"##,
    )
    .expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        audio.set_tempo(120.0);
        audio.set_transport(true, 1.0, (4, 4));
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 3);

        // Trigger note and pump enough blocks for `waitBeat(0.05)` (25 ms at 120 BPM = ~5 blocks).
        let before = render_stereo_note(&mut rack, &mut audio, 60, 100, 16);
        assert!(rms(&before.iter().map(|s| s[0]).collect::<Vec<_>>()) > 0.1);
        let txt = widget_text_in(&rack, 0, "Out");
        assert!(
            txt.starts_with("sr=48000,bpm=120,ts=4/4,bd=500,bar=2000,")
                && txt.contains("b2m=500,m2b=1.0,m2s=480,s2m=10,kd=true,nh=true,okd=true,"),
            "unexpected timing/key output: {txt}"
        );

        // Verify `purge` silences the layer and `unpurge` restores it.
        let p_idx = widget_index_in(&rack, 0, "PurgeBtn");
        set_ctrl(&mut rack, 0, p_idx, 1.0);
        pump(&mut rack, &mut audio, 4);
        let purged = render_stereo_note(&mut rack, &mut audio, 60, 100, 10);
        assert!(
            rms(&purged.iter().map(|s| s[0]).collect::<Vec<_>>()) < 1e-4,
            "purged layer must be silent"
        );

        let u_idx = widget_index_in(&rack, 0, "UnpurgeBtn");
        set_ctrl(&mut rack, 0, u_idx, 1.0);
        pump(&mut rack, &mut audio, 4);
        let unpurged = render_stereo_note(&mut rack, &mut audio, 60, 100, 10);
        assert!(
            rms(&unpurged.iter().map(|s| s[0]).collect::<Vec<_>>()) > 0.1,
            "unpurged layer must sound again"
        );
    }

    #[test]
    fn l2_async_data_midi_files_and_task_cancellation() {
        let root = make_temp_dir("async-cancel");
        write_sine_wav(&root.join("Samples/base220.wav"), 220.0, 0.8, 12_000, &[]);
        write_sine_wav(&root.join("Samples/swap880.wav"), 880.0, 0.8, 12_000, &[]);

        let uvip = root.join("AsyncCancel.uvip");
        std::fs::write(
        &uvip,
        r#"<UVI4><Program Name="AsyncCancel">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local osc = Program.layers[1].keygroups[1].oscillators[1]
        local status = Label("Status")
        status.text = "init"
        local cancel_fired = false

        local b_run = Button("RunDataMidi")
        b_run.changed = function()
            local ds = saveData({ k = 42 }, "data/state.json")
            ds:cancel()
            local loaded_k = 0
            local dl = loadData("data/state.json", function(d) loaded_k = d.k end)
            dl:cancel()

            local ts = saveTextData("hello-uvi", "data/note.txt")
            ts:cancel()
            local loaded_txt = ""
            loadTextData("data/note.txt", function(t) loaded_txt = t end)

            local seq = MidiSequence()
            local ev1 = MidiEvent.MidiEvent({ type = Event.NoteOn, note = 60, velocity = 100 }, 0.0, 1)
            local ev2 = MidiEvent.MidiEvent({ type = Event.NoteOn, note = 64, velocity = 110 }, 1.0, 1)
            seq:insertEvent(ev1, 0.0, 1)
            seq:insertEvent(ev2, 1.0, 1)
            local n_ev = seq:getNumEventsForTrack(1)
            local got2 = seq:getEvent(2, 1)
            local f_at = seq:findAt(1.0, 1)
            local f_next = seq:findNextAt(0.5, 1)
            local f_prev = seq:findPreviousAt(0.5, 1)
            saveMidi(seq, "data/seq.mid")
            local ml_count = 0
            local ml = loadMidi("data/seq.mid", function(t) ml_count = t.midi:getNumEventsForTrack(1) end)
            ml:cancel()

            local lf_n = 0
            local lf = listFiles("data", "*", function(t) lf_n = #t.result end)
            lf:cancel()

            local bf = browseForFile("open", "Pick", "", "*.wav", function() end)
            bf:cancel()

            status.text = string.format(
                "k=%d,txt=%s,n=%d,note2=%d,at=%d,nx=%d,pr=%d,ml=%d,lf=%d,bf=%s",
                loaded_k, loaded_txt, n_ev, got2.note, f_at, f_next, f_prev, ml_count, lf_n, tostring(bf.cancelled)
            )
        end

        local b_cancel_swap = Button("CancelSwap")
        b_cancel_swap.changed = function()
            local t = loadSample(osc, "Samples/swap880.wav", function()
                cancel_fired = true
                status.text = "SHOULD_NOT_FIRE"
            end)
            t:cancel()
            status.text = "cancelled:" .. tostring(t.cancelled)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/base220.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#,
    )
    .expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 3);

        let run_idx = widget_index_in(&rack, 0, "RunDataMidi");
        set_ctrl(&mut rack, 0, run_idx, 1.0);
        pump(&mut rack, &mut audio, 4);
        assert_eq!(
            widget_text_in(&rack, 0, "Status"),
            "k=42,txt=hello-uvi,n=2,note2=64,at=2,nx=2,pr=1,ml=2,lf=3,bf=true"
        );

        // Cancel an in-flight runtime loadSample task before Rack::tick services it:
        // callback MUST NOT fire and rendered audio MUST stay ~220 Hz (not 880 Hz).
        let cancel_idx = widget_index_in(&rack, 0, "CancelSwap");
        set_ctrl(&mut rack, 0, cancel_idx, 1.0);
        pump(&mut rack, &mut audio, 8);
        assert_eq!(widget_text_in(&rack, 0, "Status"), "cancelled:true");

        let after = render_stereo_note(&mut rack, &mut audio, 60, 100, 20);
        let hz = estimate_hz_rate(&after.iter().map(|s| s[0]).collect::<Vec<_>>());
        assert!(
            (hz - 220.0).abs() < 25.0,
            "cancelled swap must keep 220 Hz sample, got {hz}"
        );
    }

    #[test]
    fn l2_oscillator_mapping_element_and_sample_apis() {
        let root = make_temp_dir("osc-mapping");
        write_sine_wav(
            &root.join("Samples/sliced.wav"),
            440.0,
            0.8,
            8_000,
            &[0, 2000, 4000, 6000],
        );
        write_sine_wav(&root.join("Samples/zone2.wav"), 880.0, 0.8, 8_000, &[]);
        std::fs::write(
            root.join("Samples/two_zones.xml"),
            r#"<UVI4><Zones>
            <Zone SamplePath="sliced.wav" LowKey="0" HighKey="59" BaseNote="48"/>
            <Zone SamplePath="zone2.wav" LowKey="60" HighKey="127" BaseNote="60"/>
        </Zones></UVI4>"#,
        )
        .expect("write two_zones.xml");

        let uvip = root.join("OscMapping.uvip");
        std::fs::write(
        &uvip,
        r#"<UVI4><Program Name="OscMapping" Gain="1.0">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local layer = Program.layers[1]
        local kg = layer.keygroups[1]
        local osc = kg.oscillators[1]
        local status = Label("Status")
        status.text = "init"

        local b_check = Button("CheckApi")
        b_check.changed = function()
            local has_gain = Program:hasParameter("Gain")
            local conns = Program:getParameterConnections("Gain")
            local fx1 = Program:insertEffect("Drive")
            local fx2 = Program:insertEffect("Delay")
            local moved = Program:moveEffect(1, 2)
            local rev = Program:insertEffect("SparkVerb")
            SampledReverb.loadImpulse(rev, "Samples/sliced.wav")

            -- Trigger real slice metadata load then inspect via all 4 oscillator classes.
            loadSample(osc, "Samples/sliced.wav", function(t)
                local s1 = Oscillator.getSliceInfo(osc)
                local s2 = SampleBasedOscillator.getSliceInfo(osc)
                local s3 = SamplePlayer.getSliceInfo(osc)
                local s4 = SampleMappingOscillator.getSliceInfo(osc)
                local ls = SampleMappingOscillator.getLoadingStatus(osc)
                local nz = SampleMappingOscillator.getNumZones(osc)
                SampleMappingOscillator.purgeZones(osc, { 1 })
                SampleMappingOscillator.unpurgeZones(osc, { 1 })
                status.text = string.format(
                    "has=%s,c=%d,mv=%s,sl=%d/%d/%d/%d,st2=%d,k2=%d,ls=%d,nz=%d",
                    tostring(has_gain), #conns, tostring(moved),
                    #s1, #s2, #s3, #s4,
                    s1[2] and s1[2].start or -1,
                    s1[2] and s1[2].key or -1,
                    ls, nz
                )
            end)
        end

        local map_lbl = Label("MapStatus")
        map_lbl.text = "none"
        local b_map = Button("CheckMap")
        b_map.changed = function()
            local mt = SampleMappingOscillator.loadMapping(osc, "Samples/two_zones.xml")
            SampleMappingOscillator.waitForLoading(osc)
            map_lbl.text = "done:" .. tostring(mt ~= nil) .. ":" .. tostring(SampleMappingOscillator.getLoadingStatus(osc)) .. ":nz=" .. tostring(SampleMappingOscillator.getNumZones(osc))
        end
        local b_purge_z = Button("PurgeZ")
        b_purge_z.changed = function() SampleMappingOscillator.purgeZones(osc, { 1, 2 }) end
        local b_unpurge_z = Button("UnpurgeZ")
        b_unpurge_z.changed = function() SampleMappingOscillator.unpurgeZones(osc, { 1, 2 }) end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/sliced.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#,
    )
    .expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 3);

        let btn = widget_index_in(&rack, 0, "CheckApi");
        set_ctrl(&mut rack, 0, btn, 1.0);
        pump(&mut rack, &mut audio, 12);
        assert_eq!(
            widget_text_in(&rack, 0, "Status"),
            "has=true,c=0,mv=true,sl=4/4/4/4,st2=2000,k2=61,ls=0,nz=1"
        );

        let map_btn = widget_index_in(&rack, 0, "CheckMap");
        set_ctrl(&mut rack, 0, map_btn, 1.0);
        pump(&mut rack, &mut audio, 12);
        assert_eq!(widget_text_in(&rack, 0, "MapStatus"), "done:true:0:nz=2");

        // Verify purgeZones silences loaded mapping and unpurgeZones restores it
        // (compare dry/direct RMS by purging BEFORE triggering a note into the inserted reverb/delay).
        let pz_btn = widget_index_in(&rack, 0, "PurgeZ");
        set_ctrl(&mut rack, 0, pz_btn, 1.0);
        pump(&mut rack, &mut audio, 6);
        let purged_z = render_stereo_note(&mut rack, &mut audio, 60, 100, 10);
        let purged_rms = rms(&purged_z.iter().map(|s| s[0]).collect::<Vec<_>>());
        assert!(
            purged_rms < 1e-4,
            "purgeZones must silence oscillator audio, purged_rms={purged_rms}"
        );
        let uz_btn = widget_index_in(&rack, 0, "UnpurgeZ");
        set_ctrl(&mut rack, 0, uz_btn, 1.0);
        pump(&mut rack, &mut audio, 6);
        let restored_z = render_stereo_note(&mut rack, &mut audio, 60, 100, 10);
        let restored_rms = rms(&restored_z.iter().map(|s| s[0]).collect::<Vec<_>>());
        assert!(
            restored_rms > 0.05,
            "unpurgeZones must restore oscillator audio, restored_rms={restored_rms}"
        );
    }

    #[test]
    fn l2_all_widget_classes_methods_and_44_new_properties_end_to_end() {
        let root = make_temp_dir("widgets-all");
        write_sine_wav(&root.join("Samples/tone.wav"), 440.0, 0.5, 4_096, &[]);

        let uvip = root.join("WidgetsAll.uvip");
        std::fs::write(
            &uvip,
            r##"<UVI4><Program Name="WidgetsAll">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local osc = Program.layers[1].keygroups[1].oscillators[1]
        local root = Panel("Root")
        local sub = root:Panel("Sub")
        sub.backgroundColour = "#101010"

        local k = root:Knob("K", 0.5, 0, 1)
        k:setRange(0, 2)
        k:setValue(1.0, false)
        k:setStripImage("k.png", 16)
        k:setLottieAnimation("k.json")
        k.outlineColour = "#112233"
        k.interceptsMouseClicks = false
        k.persistent = false

        local s = root:Slider("S", 0.25, 0, 1)
        s:setRange(0, 10)
        s:setValue(5, false)
        s:setStripImage("s.png", 8)
        s:setLottieAnimation("s.json")
        s.thumbColour = "#aa1122"
        s.trackColour = "#223344"

        local nb = root:NumBox("NB", 3, 0, 10, true)
        nb:setRange(0, 20)
        nb:setValue(7, false)
        nb.minimumHorizontalScale = 0.65

        local btn = root:Button("B")
        btn.triggeredOnMouseDown = true
        btn.dragAndDropText = "DragMe"
        btn:setStripImage("b.png", 2)
        btn:setLottieAnimation("b.json", "trigger")
        local pushed = false
        btn.changed = function() pushed = true end
        btn:push()

        local onoff = root:OnOffButton("OB", false)
        onoff.triggeredOnMouseDown = true
        onoff:setValue(true, false)
        onoff:setStripImage("ob.png", 2)
        onoff:setLottieAnimation("ob.json", "toggle")

        local menu = root:Menu("M", { "One", "Two/Sub" }, 1)
        menu:addItem("Three")
        menu:setItem(1, "First")
        menu:setValue(2, false)
        local m_txt = menu:getText()
        menu.arrowColour = "#00cc00"
        menu.hierarchical = true
        menu.menuHeight = 28
        menu.minimumHorizontalScale = 0.7
        menu.outlineColour = "#445566"
        menu.popupBackgroundColour = "#121314"
        menu.popupHighlightedBackgroundColour = "#343536"
        menu.popupHighlightedTextColour = "#fefefe"
        menu.popupTextColour = "#cdcdcd"

        local msb = root:MultiStateButton("MSB", { "A", "B" }, 1)
        msb:addItem("C")
        msb:setItem(1, "Alpha")
        msb:setValue(2, false)
        local msb_txt = msb:getText()

        local lbl = root:Label("L")
        lbl.editable = true
        lbl.backgroundColourWhenEditing = "#202122"
        lbl.textColourWhenEditing = "#f0f1f2"
        lbl.minimumHorizontalScale = 0.75
        lbl.text = m_txt .. ":" .. msb_txt .. ":" .. tostring(pushed)

        local tbl = root:Table("T", 4, 0.5, 0, 1, false)
        tbl:setRange(-1, 1)
        tbl:setValue(2, 0.75, false)
        local tv = tbl:getValue(2)
        tbl.innerEdgeColour = "#abcdef"

        local dnd = root:DnDArea("DND")
        dnd.droppingColour = "#33aa55"

        local fs = root:FileSelector("FS")
        fs.arrowColour = "#11aa22"
        fs.highlightColour = "#22bb33"
        fs.scrollBarBackgroundColour = "#111213"
        fs.scrollBarThumbColour = "#445566"
        fs.scrollBarTrackColour = "#222324"

        local vp = root:Viewport("VP")
        vp.scrollBarBackgroundColour = "#151617"
        vp.scrollBarThumbColour = "#556677"
        vp.scrollBarTrackColour = "#242526"

        local meter = root:AudioMeter("AM", osc, true, 1, true)
        meter.foregroundColour = "#00dd44"
        meter.overColour = "#ee1100"
        meter:setStripImage("am.png", 10)
        meter:setLottieAnimation("am.json")

        local wv = root:WaveView("WV")
        wv:bind(osc)
        wv.axisColour = "#303030"
        wv.channelSeparatorColour = "#404040"
        wv.hiWaveColour = "#5080ff"
        wv.lowWaveColour = "#2040aa"
        wv.playbackCursorColour = "#ff4400"
        wv.sampleNameBackgroundColour = "#080808"
        wv.sampleNameColour = "#eeeeee"
        wv.showPeak = true
        wv.showRms = true

        local xy = root:XY("XYPad", k, s)
        xy.canOnlyDragHandle = true
        xy.handleColour = "#ffaa00"

        local img = root:Image("IMG", "pic.png")
        local svg = root:SVG("SVGImg", "pic.svg")

        local pk = root:ParamKnob("PK", Program, "Gain")
        pk:setRange(0, 1)
        pk:setStripImage("pk.png", 8)
        pk:setLottieAnimation("pk.json")
        local ps = root:ParamSlider("PS", Program, "Gain")
        ps:setRange(0, 1)
        ps:setStripImage("ps.png", 8)
        ps:setLottieAnimation("ps.json")
        local pob = root:ParamOnOffButton("POB", Program, "Mute")
        pob:setStripImage("pob.png", 2)
        pob:setLottieAnimation("pob.json", "toggle")
        local pm = root:ParamMenu("PM", Program, "Mute")
        local pnb = root:ParamNumBox("PNB", Program, "Gain")
        local pv = root:ParameterValue("PV", Program, "Gain")
        local pv_str = pv:toString()
        assert(type(pv_str) == "string" and tv == 0.75)
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"##,
        )
        .expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 3);

        let tree = rack.parts()[0]
            .as_ref()
            .and_then(|p| p.view.as_ref())
            .expect("part view")
            .tree();

        let by_name = |name: &str| {
            tree.widgets
                .iter()
                .find(|w| w.name == name)
                .unwrap_or_else(|| panic!("missing widget {name}"))
        };

        // Knob: outlineColour, interceptsMouseClicks=false.
        let k = by_name("K");
        assert_eq!(k.colors.outline, Some(ui::Rgba::rgb(0x112233)));
        assert!(!k.intercepts_mouse);

        // Slider: thumbColour, trackColour.
        let s = by_name("S");
        assert_eq!(s.colors.bar, Some(ui::Rgba::rgb(0xaa1122)));
        assert_eq!(s.colors.background, Some(ui::Rgba::rgb(0x223344)));

        // Button & OnOffButton: triggeredOnMouseDown (dragAndDropText must NOT corrupt tooltip).
        let btn = by_name("B");
        assert!(btn.activate_on_press);
        assert!(btn.tooltip.is_empty());
        assert!(by_name("OB").activate_on_press);

        // Menu: arrowColour, hierarchical, menuHeight, outlineColour, popup colours.
        let menu = by_name("M");
        assert_eq!(menu.colors.arrow, Some(ui::Rgba::rgb(0x00cc00)));
        assert!(menu.menu_hierarchy.is_some());
        assert!((menu.rect.height - 28.0).abs() < 1e-6);
        assert_eq!(menu.colors.outline, Some(ui::Rgba::rgb(0x445566)));
        assert_eq!(menu.colors.off, Some(ui::Rgba::rgb(0x121314)));
        assert_eq!(menu.colors.on, Some(ui::Rgba::rgb(0x343536)));
        assert_eq!(
            menu.state_styles[0].map(|r| tree.styles[r.0].color),
            Some(ui::Rgba::rgb(0xcdcdcd))
        );
        assert_eq!(
            menu.state_styles[1].map(|r| tree.styles[r.0].color),
            Some(ui::Rgba::rgb(0xfefefe))
        );

        // Label: backgroundColourWhenEditing, textColourWhenEditing.
        let lbl = by_name("L");
        assert_eq!(lbl.colors.on, Some(ui::Rgba::rgb(0x202122)));
        assert_eq!(
            lbl.state_styles[1].map(|r| tree.styles[r.0].color),
            Some(ui::Rgba::rgb(0xf0f1f2))
        );
        assert!(lbl.text.contains("true"));

        // Table: innerEdgeColour.
        assert_eq!(
            by_name("T").table_inner_edge,
            Some(ui::TableInnerEdge {
                visible: true,
                color: Some(ui::Rgba::rgb(0xabcdef))
            })
        );

        // DnDArea: droppingColour.
        assert_eq!(by_name("DND").colors.on, Some(ui::Rgba::rgb(0x33aa55)));

        // FileSelector & Viewport: arrowColour, highlightColour, scrollBar colours.
        let fs = by_name("FS");
        assert_eq!(fs.colors.arrow, Some(ui::Rgba::rgb(0x11aa22)));
        assert_eq!(fs.colors.on, Some(ui::Rgba::rgb(0x22bb33)));
        assert_eq!(fs.colors.background, Some(ui::Rgba::rgb(0x111213)));
        assert_eq!(fs.colors.bar, Some(ui::Rgba::rgb(0x445566)));
        assert_eq!(fs.colors.off, Some(ui::Rgba::rgb(0x222324)));

        let vp = by_name("VP");
        assert_eq!(vp.colors.background, Some(ui::Rgba::rgb(0x151617)));
        assert_eq!(vp.colors.bar, Some(ui::Rgba::rgb(0x556677)));
        assert_eq!(vp.colors.off, Some(ui::Rgba::rgb(0x242526)));

        // AudioMeter: foregroundColour, overColour.
        let meter = by_name("AM");
        assert_eq!(meter.colors.bar, Some(ui::Rgba::rgb(0x00dd44)));
        assert_eq!(meter.colors.overload, Some(ui::Rgba::rgb(0xee1100)));

        // WaveView: all 7 colours + showPeak/showRms.
        let wv = by_name("WV");
        let req = wv.wave_view_request.as_ref().expect("wave view");
        assert_eq!(req.colors.axis, Some(ui::Rgba::rgb(0x303030)));
        assert_eq!(req.colors.channel_separator, Some(ui::Rgba::rgb(0x404040)));
        assert_eq!(req.colors.high_wave, Some(ui::Rgba::rgb(0x5080ff)));
        assert_eq!(req.colors.low_wave, Some(ui::Rgba::rgb(0x2040aa)));
        assert_eq!(req.colors.playback_cursor, Some(ui::Rgba::rgb(0xff4400)));
        assert_eq!(
            req.colors.sample_name_background,
            Some(ui::Rgba::rgb(0x080808))
        );
        assert_eq!(req.colors.sample_name, Some(ui::Rgba::rgb(0xeeeeee)));
        assert_eq!(wv.colors.slice_markers, Some(ui::Rgba::rgb(0x404040)));
        assert_eq!(wv.colors.wave, Some(ui::Rgba::rgb(0x5080ff)));
        assert_eq!(wv.colors.wave_end, Some(ui::Rgba::rgb(0x2040aa)));

        // XY: canOnlyDragHandle -> mouse_mode == Some(0), handleColour -> colors.bar.
        let xy = by_name("XYPad");
        assert!(matches!(
            xy.kind,
            ui::Kind::Xy {
                mouse_mode: Some(0),
                ..
            }
        ));
        assert_eq!(xy.colors.bar, Some(ui::Rgba::rgb(0xffaa00)));
    }
}
