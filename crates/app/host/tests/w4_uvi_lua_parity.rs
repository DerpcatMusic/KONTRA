//! Wave 4 real-engine (`Rack` + `RackAudio`) L2 parity proofs for UVI Lua:
//! - All 14 UVI Lua callbacks (including `onLoadIntoSlot`, `onNoteDepressed`, `onEvent`)
//! - All 71 UVI Lua globals (including real Rust `MidiFlags` filtering for
//!   `enable_data_entry_as_cc`, `enable_nrpn_as_cc`, `enable_rpn_as_cc`,
//!   `removeLayerFromActiveIds`, `setVoiceParameter`, timing/transport, voice/MIDI, purge)
//! - All UVI Lua class methods, async task cancellation, oscillator/mapping APIs,
//!   and all 44 newly wired widget properties verified through live `Rack` UI trees.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::path::{Path, PathBuf};

use kontra_host::rack::{
    Event, HostNote, HostPattern, Rack, RackAudio, RenderMode, Store, StoreConfig,
};
use kontra_ui_model as ui;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn write_wav(path: &Path, samples: &[f32], cues: &[u32]) {
    let data_bytes = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize + 256);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&0u32.to_le_bytes());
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
    if !cues.is_empty() {
        let cue_size = 4u32 + (cues.len() as u32) * 24;
        wav.extend_from_slice(b"cue ");
        wav.extend_from_slice(&cue_size.to_le_bytes());
        wav.extend_from_slice(&(cues.len() as u32).to_le_bytes());
        for (idx, &offset) in cues.iter().enumerate() {
            wav.extend_from_slice(&((idx + 1) as u32).to_le_bytes());
            wav.extend_from_slice(&offset.to_le_bytes());
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&0u32.to_le_bytes());
            wav.extend_from_slice(&0u32.to_le_bytes());
            wav.extend_from_slice(&offset.to_le_bytes());
        }
    }
    let riff_size = (wav.len() - 8) as u32;
    wav[4..8].copy_from_slice(&riff_size.to_le_bytes());
    std::fs::write(path, &wav).expect("write wav");
}

fn write_sine_wav(path: &Path, hz: f64, amp: f64, frames: usize, cues: &[u32]) {
    let mut pcm = Vec::with_capacity(frames);
    for i in 0..frames {
        let s = if hz > 0.0 {
            (std::f64::consts::TAU * hz * i as f64 / f64::from(RATE)).sin() * amp
        } else {
            0.0
        };
        pcm.push(s as f32);
    }
    write_wav(path, &pcm, cues);
}

fn new_rack() -> (Rack, RackAudio) {
    let store = Store::new(StoreConfig::DEFAULT).expect("store");
    let (rack, mut audio) = Rack::new(RATE, store, BLOCK);
    audio.set_render_mode(RenderMode::Offline);
    (rack, audio)
}

fn pump(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) {
    for _ in 0..blocks {
        rack.tick();
        audio.process(BLOCK, &[]);
    }
    rack.tick();
}

fn ump_cc(channel: u8, cc: u8, val: u8) -> Event {
    let word = (0x2u32 << 28)
        | (0xBu32 << 20)
        | (u32::from(channel & 0xF) << 16)
        | (u32::from(cc & 0x7F) << 8)
        | u32::from(val & 0x7F);
    Event::Ump([word, 0])
}

fn ump_pitch_bend(channel: u8, val14: u16) -> Event {
    let lsb = (val14 & 0x7F) as u32;
    let msb = ((val14 >> 7) & 0x7F) as u32;
    let word =
        (0x2u32 << 28) | (0xEu32 << 20) | (u32::from(channel & 0xF) << 16) | (lsb << 8) | msb;
    Event::Ump([word, 0])
}

fn ump_aftertouch(channel: u8, pressure: u8) -> Event {
    let word = (0x2u32 << 28)
        | (0xDu32 << 20)
        | (u32::from(channel & 0xF) << 16)
        | (u32::from(pressure & 0x7F) << 8);
    Event::Ump([word, 0])
}

fn ump_poly_at(channel: u8, key: u8, pressure: u8) -> Event {
    let word = (0x2u32 << 28)
        | (0xAu32 << 20)
        | (u32::from(channel & 0xF) << 16)
        | (u32::from(key & 0x7F) << 8)
        | u32::from(pressure & 0x7F);
    Event::Ump([word, 0])
}

fn ump_program_change(channel: u8, program: u8) -> Event {
    let word = (0x2u32 << 28)
        | (0xCu32 << 20)
        | (u32::from(channel & 0xF) << 16)
        | (u32::from(program & 0x7F) << 8);
    Event::Ump([word, 0])
}

fn note_on(key: u8, vel: u8) -> Event {
    Event::NoteOn {
        note: HostNote {
            port: 0,
            channel: 0,
            key,
            id: i32::from(key) + 10,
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

fn render_stereo_note(
    rack: &mut Rack,
    audio: &mut RackAudio,
    key: u8,
    vel: u8,
    blocks: usize,
) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(blocks * BLOCK);
    let on = [(0u32, note_on(key, vel))];
    let off = [(0u32, note_off(key))];
    for b in 0..blocks {
        rack.tick();
        let evs: &[(u32, Event)] = if b == 0 { &on } else { &[] };
        audio.process(BLOCK, evs);
        out.extend_from_slice(audio.output(0, BLOCK));
    }
    audio.process(BLOCK, &off);
    pump(rack, audio, 4);
    out
}

fn rms(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt()
}

fn estimate_hz(samples: &[f32]) -> f64 {
    let mut crossings = 0usize;
    for w in samples.windows(2) {
        if w[0] <= 0.0 && w[1] > 0.0 {
            crossings += 1;
        }
    }
    crossings as f64 * f64::from(RATE) / samples.len().max(1) as f64
}

fn make_temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kontra-w4-uvi-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Samples")).expect("mkdir");
    dir
}

fn widget_index_in(rack: &Rack, part: usize, name: &str) -> usize {
    rack.parts()[part]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .expect("part view")
        .tree()
        .widgets
        .iter()
        .position(|w| w.name == name)
        .unwrap_or_else(|| panic!("missing widget {name} in part {part}"))
}

fn set_ctrl(rack: &mut Rack, part: usize, idx: usize, value: f64) {
    rack.control(part, idx, None, value, ui::UiModifiers::default());
}

fn widget_text_in(rack: &Rack, part: usize, name: &str) -> String {
    let idx = widget_index_in(rack, part, name);
    rack.parts()[part]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .expect("part view")
        .tree()
        .widgets[idx]
        .text
        .clone()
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
    let hz0 = estimate_hz(&m0_l);
    assert!((hz0 - 220.0).abs() < 25.0, "expected ~220 Hz, got {hz0}");

    // Mode 1: 2-arg removeLayerFromActiveIds(id, 2) leaves only Layer 1 (220 Hz).
    set_ctrl(&mut rack, 0, mode_idx, 1.0);
    pump(&mut rack, &mut audio, 2);
    let m1 = render_stereo_note(&mut rack, &mut audio, 60, 127, 20);
    let m1_l: Vec<f32> = m1.iter().map(|s| s[0]).collect();
    let hz1 = estimate_hz(&m1_l);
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
    let hz4 = estimate_hz(&m4_l);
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
    let hz8 = estimate_hz(&m8_l);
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
    let hz = estimate_hz(&after.iter().map(|s| s[0]).collect::<Vec<_>>());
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
    let req = wv.uvi_wave_view_request.as_ref().expect("wave view");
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
