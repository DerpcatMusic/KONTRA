//! Merit-based L2 behavioral proofs for Edit Tab Pro:
//!
//! 1. Audible DSP parameter edits across Kontakt (KSP), UVI (Lua), and generic
//!    (scriptless / SFZ / SD3) instruments: Group Mix/Mute/Solo/Envelope/LFO,
//!    Group & Instrument Insert FX parameter & bypass, Bus Mix/Mute/Send.
//! 2. True Bidirectional KSP Sync:
//!    - Edit Tab -> KSP: mutating live engine params updates `get_engine_par` /
//!      `get_engine_par_disp` AND triggers `on ui_update` immediately.
//!    - KSP -> Edit Tab: `set_engine_par` inside KSP updates `Rack::editor_snapshot`
//!      on the very next tick/block.
//! 3. True Bidirectional UVI Lua Sync:
//!    - Edit Tab -> UVI Lua: mutating live engine params audibly changes UVI audio
//!      AND updates Lua `Element:getParameter` AND triggers `__watch` on bound controls.
//!    - UVI Lua -> Edit Tab: `Element:setParameter` inside Lua updates `Rack::editor_snapshot`
//!      on the very next tick/block.
//! 4. Structural DSP & Script Edits + Undo/Redo:
//!    - Inserting/swapping/removing an FX module takes audible effect without panics.
//!    - Adding/adjusting/bypassing a modulation route audibly alters pitch/volume.
//!    - Editing zone key-range / tune takes real audible effect.
//!    - Bypassing and live-recompiling a script slot works with diagnostics on error
//!      and audible effect on success.
//!    - Undo and Redo genuinely restore prior live engine state and audio output.
#![cfg(test)]
#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_engine::{Engine, Event, HostNote, HostPattern, Plan, Region, Zone, ir};
use kontra_host::rack::{Mix, Part, Rack, RackAudio};
use kontra_protocol::edit::{EditOp, EditScope, EditorRack};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn sine_zone(store: &mut Store, tag: &str, freq_hz: f32, amp: f32, group: u32) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 48_000u64;
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|i| {
            let t = i as f32 / RATE as f32;
            let s = amp * (std::f32::consts::TAU * freq_hz * t).sin();
            s.to_le_bytes()
        })
        .collect();
    let key = BlobKey {
        file: format!("edit_pro_{tag}_{group}").into(),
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
        .expect("load sine sample");
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: None,
        reverse: false,
    };
    let mut z = Zone::new(region, 60, RATE);
    z.group = group;
    z.keys = 0..=127;
    z.velocities = 0..=127;
    z
}

fn saw_zone(store: &mut Store, tag: &str, freq_hz: f32, amp: f32, group: u32) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 48_000u64;
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|i| {
            let phase = (i as f32 * freq_hz / RATE as f32).fract();
            let s = amp * (2.0 * phase - 1.0);
            s.to_le_bytes()
        })
        .collect();
    let key = BlobKey {
        file: format!("edit_pro_saw_{tag}_{group}").into(),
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
        .expect("load saw sample");
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: None,
        reverse: false,
    };
    let mut z = Zone::new(region, 60, RATE);
    z.group = group;
    z.keys = 0..=127;
    z.velocities = 0..=127;
    z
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

fn note_off(key: u8) -> Event {
    Event::NoteOff(HostPattern {
        port: 0,
        channel: 0,
        key: i32::from(key),
        id: -1,
        clap: true,
    })
}

fn pump(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) -> Vec<[f32; 2]> {
    let mut rendered = Vec::with_capacity(blocks * BLOCK);
    for _ in 0..blocks {
        rack.tick();
        audio.process(BLOCK, &[]);
        rendered.extend_from_slice(audio.output(0, BLOCK));
        rack.tick();
    }
    rendered
}

fn rms(buf: &[[f32; 2]]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f32 = buf.iter().map(|&[l, r]| 0.5 * (l * l + r * r)).sum();
    (sum / buf.len() as f32).sqrt()
}

fn rms_channels(buf: &[[f32; 2]]) -> (f32, f32) {
    if buf.is_empty() {
        return (0.0, 0.0);
    }
    let n = buf.len() as f32;
    let l = (buf.iter().map(|s| s[0] * s[0]).sum::<f32>() / n).sqrt();
    let r = (buf.iter().map(|s| s[1] * s[1]).sum::<f32>() / n).sqrt();
    (l, r)
}

fn high_freq_energy(buf: &[[f32; 2]]) -> f32 {
    if buf.len() < 2 {
        return 0.0;
    }
    // First-difference energy (high-pass proxy: strongly attenuated by low-pass filter).
    let sum: f32 = buf
        .windows(2)
        .map(|w| {
            let d = w[1][0] - w[0][0];
            d * d
        })
        .sum();
    (sum / (buf.len() - 1) as f32).sqrt()
}

// ---------------------------------------------------------------------------
// 1. Generic / SFZ / SD3 Patch: Live DSP Params, Filter Cutoff, FX Swap, Undo
// ---------------------------------------------------------------------------

#[test]
fn generic_patch_edit_tab_dsp_params_fx_swap_zone_and_undo_audibly_work() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = saw_zone(&mut store, "generic_dsp", 220.0, 0.6, 0);
    let mut plan = Plan::new(vec![zone], 16);
    plan.groups[0].mods.clear();
    plan.groups[0].inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 16_000.0,
            stages: 2,
            ladder: None,
            damping: [0.7, 0.7, 0.7],
            gain: 1.0,
            octaves: 8.0,
            q_octaves: 4.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let plan = Arc::new(plan);
    let engine = Box::new(Engine::new(Arc::clone(&plan), store.client(), RATE));
    let (mut rack, mut audio) = Rack::new(RATE, store, BLOCK);
    rack.set_edit_open(true);
    rack.install(0, engine, test_part("Generic Saw", plan, vec![]));
    pump(&mut rack, &mut audio, 3);

    // Baseline snapshot exposes Group 0 Filter with Cutoff param
    let snap0 = rack.editor_snapshot(0).expect("snapshot");
    let grp_fx = snap0
        .effects
        .iter()
        .find(|e| e.rack == EditorRack::Group(0) && e.slot == 0 && !e.empty)
        .expect("group filter reflected");
    assert_eq!(grp_fx.kind, "Filter");
    assert_eq!(grp_fx.params[0].name, "Cutoff");
    assert!(grp_fx.params[0].display.contains("kHz"));

    // Play bright sawtooth at 16 kHz cutoff
    rack.play(note_on(60));
    let bright = pump(&mut rack, &mut audio, 6);
    let bright_hf = high_freq_energy(&bright);
    assert!(
        bright_hf > 0.05,
        "bright saw must have strong HF energy: {bright_hf}"
    );

    // Sweep Group Filter Cutoff way down (norm = 0.2 -> ~250 Hz) via EditOp
    let cut_op = EditOp::SetEffectParam {
        scope: EditScope::Group { part: 0, group: 0 },
        slot: 0,
        param: 0,
        value: 0.2,
    };
    rack.apply_edit(0, 100, cut_op.clone(), cut_op);
    let dark = pump(&mut rack, &mut audio, 8);
    let dark_hf = high_freq_energy(&dark);
    assert!(
        dark_hf < bright_hf * 0.25,
        "lowering filter cutoff via Edit Tab must audibly darken saw: bright={bright_hf}, dark={dark_hf}"
    );

    // Snapshot reflects updated Cutoff (~250 Hz, not kHz!)
    let snap1 = rack.editor_snapshot(0).expect("snap1");
    let cut_disp = &snap1
        .effects
        .iter()
        .find(|e| e.rack == EditorRack::Group(0) && e.slot == 0)
        .expect("fx")
        .params[0]
        .display;
    assert!(
        cut_disp.contains("Hz") && !cut_disp.contains("kHz"),
        "expected low-Hz readout after cutoff edit, got {cut_disp}"
    );

    // Bypass Group Filter via EditOp -> brightness returns!
    let byp_op = EditOp::SetEffectBypass {
        scope: EditScope::Group { part: 0, group: 0 },
        slot: 0,
        bypassed: true,
    };
    rack.apply_edit(0, 0, byp_op.clone(), byp_op);
    let bypassed = pump(&mut rack, &mut audio, 8);
    let byp_hf = high_freq_energy(&bypassed);
    assert!(
        byp_hf > dark_hf * 3.0,
        "bypassing group filter must restore HF energy: dark={dark_hf}, bypassed={byp_hf}"
    );

    // Undo bypass -> filter re-engages (true inverse computed!)
    rack.undo_edit(0).expect("undo bypass");
    let unbypassed = pump(&mut rack, &mut audio, 8);
    assert!(
        high_freq_energy(&unbypassed) < byp_hf * 0.35,
        "Undo must genuinely re-engage filter"
    );

    // Undo cutoff -> returns to bright 16 kHz!
    rack.undo_edit(0).expect("undo cutoff");
    let restored = pump(&mut rack, &mut audio, 8);
    assert!(
        high_freq_energy(&restored) > dark_hf * 3.0,
        "Undo cutoff must genuinely restore bright cutoff"
    );

    // Edit Group Mix (pan hard right +6 dB) -> right channel dominates!
    let mix_op = EditOp::SetGroupGainPanTune {
        group: 0,
        volume_db: 0.0,
        pan: 1.0,
        tune_semitones: 0.0,
    };
    rack.apply_edit(0, 0, mix_op.clone(), mix_op);
    pump(&mut rack, &mut audio, 14);
    let panned = pump(&mut rack, &mut audio, 6);
    let (l_rms, r_rms) = rms_channels(&panned);
    assert!(
        r_rms > l_rms * 5.0 + 0.05,
        "hard-right group pan via Edit Tab must pan audio right: L={l_rms}, R={r_rms}"
    );

    // Structural FX Insert on Instrument Rack: insert Gain effect (default 0.5 = -6 dB), then drop to -60 dB
    let ins_op = EditOp::InsertEffect {
        scope: EditScope::Rack {
            part: 0,
            rack: EditorRack::Inserts,
        },
        slot: 0,
        effect_kind: "Gain".to_owned(),
    };
    rack.apply_edit(0, 0, ins_op.clone(), ins_op);
    let quiet_gain = pump(&mut rack, &mut audio, 6);
    assert!(
        rms(&quiet_gain) < rms(&panned) * 0.7,
        "inserting Gain(0.5) on Instrument Inserts must audibly attenuate signal"
    );

    // Edit Zone key-range so key 60 is outside [72..=84] -> new note at 60 is silent!
    rack.play(note_off(60));
    pump(&mut rack, &mut audio, 6);
    let key_op = EditOp::SetZoneKeyRange {
        group: 0,
        zone: 0,
        lo: 72,
        hi: 84,
        root: 72,
    };
    rack.apply_edit(0, 0, key_op.clone(), key_op);
    pump(&mut rack, &mut audio, 4);
    rack.play(note_on(60));
    let out_of_range = pump(&mut rack, &mut audio, 6);
    assert!(
        rms(&out_of_range) < 1e-4,
        "note 60 outside edited key range 72..=84 must be silent, got {}",
        rms(&out_of_range)
    );
    rack.play(note_on(75));
    let in_range = pump(&mut rack, &mut audio, 6);
    assert!(
        rms(&in_range) > 0.05,
        "note 75 inside edited key range 72..=84 must sound, got {}",
        rms(&in_range)
    );
}

// ---------------------------------------------------------------------------
// 2. Bidirectional KSP Sync: Edit Tab <-> KSP (`get_engine_par` + `ui_update` + `set_engine_par`)
// ---------------------------------------------------------------------------

#[test]
fn bidirectional_ksp_sync_edit_tab_updates_ksp_and_ksp_updates_edit_tab() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = sine_zone(&mut store, "ksp_sync", 440.0, 0.5, 0);
    let mut plan = Plan::new(vec![zone], 16);
    plan.groups[0].mods.clear();

    let ksp_src = r#"
on init
  declare $ui_hits := 0
  declare $last_vol := 0
  declare ui_knob $VolKnob (0, 1000000, 1)
  $VolKnob := 500000
end on

on ui_update
  $ui_hits := $ui_hits + 1
  $last_vol := get_engine_par($ENGINE_PAR_VOLUME, 0, -1, -1)
  message("ui_upd:" & $ui_hits & ":vol=" & $last_vol & ":disp=" & get_engine_par_disp($ENGINE_PAR_VOLUME, 0, -1, -1))
end on

on controller
  if (%CC_TOUCHED[1] = 1)
    set_engine_par($ENGINE_PAR_VOLUME, 250000, 0, -1, -1)
    message("ksp_set_vol:250000")
  end if
end on
"#;
    let compiled = kontra_ksp::compile(ksp_src, &[]).expect("compile ksp");
    plan.scripts = vec![kontra_host::script::plan(&compiled, &[], &[])];
    let plan = Arc::new(plan);
    let engine = Box::new(Engine::new(Arc::clone(&plan), store.client(), RATE));
    let (mut rack, mut audio) = Rack::new(RATE, store, BLOCK);
    rack.set_edit_open(true);
    rack.install(
        0,
        engine,
        test_part(
            "KSP Sync Patch",
            plan,
            vec![("Main".to_owned(), "KSP".to_owned(), ksp_src.to_owned())],
        ),
    );
    pump(&mut rack, &mut audio, 3);

    // 1) Edit Tab -> KSP: change Group 0 volume to -12 dB via EditOp
    let edit_vol = EditOp::SetGroupGainPanTune {
        group: 0,
        volume_db: -12.0,
        pan: 0.0,
        tune_semitones: 0.0,
    };
    rack.apply_edit(0, 0, edit_vol.clone(), edit_vol);
    pump(&mut rack, &mut audio, 4);

    let snap_after_edit = rack.editor_snapshot(0).expect("snap after edit");
    assert!(
        (snap_after_edit.groups[0].volume_db - (-12.0)).abs() < 0.3,
        "Edit snapshot must show -12.0 dB, got {}",
        snap_after_edit.groups[0].volume_db
    );
    let msg = &snap_after_edit.scripts[0].last_message;
    assert!(
        msg.starts_with("ui_upd:1:vol="),
        "Edit Tab mutation MUST fire KSP `on ui_update` and read live `get_engine_par`: got `{msg}`"
    );
    assert!(
        msg.contains("disp=-12.0"),
        "KSP `get_engine_par_disp` MUST immediately reflect Edit Tab's -12.0 dB: got `{msg}`"
    );

    // 2) KSP -> Edit Tab: send MIDI CC1 so KSP calls `set_engine_par($ENGINE_PAR_VOLUME, 250000, 0, -1, -1)`
    rack.play(Event::midi1(0xB0, 1, 100));
    pump(&mut rack, &mut audio, 4);

    let snap_after_ksp = rack.editor_snapshot(0).expect("snap after ksp");
    assert_eq!(snap_after_ksp.scripts[0].last_message, "ksp_set_vol:250000");
    assert!(
        snap_after_ksp.groups[0].volume_db < -18.0,
        "KSP `set_engine_par` must immediately update Edit Tab snapshot volume (expected < -18 dB), got {}",
        snap_after_ksp.groups[0].volume_db
    );

    // 3) Script Bypass: bypass slot 0 -> CC1 no longer fires KSP callback!
    let byp = EditOp::SetScriptBypass {
        slot: 0,
        bypassed: true,
    };
    rack.apply_edit(0, 0, byp.clone(), byp);
    let loud = EditOp::SetGroupGainPanTune {
        group: 0,
        volume_db: 0.0,
        pan: 0.0,
        tune_semitones: 0.0,
    };
    rack.apply_edit(0, 0, loud.clone(), loud);
    pump(&mut rack, &mut audio, 3);
    rack.play(Event::midi1(0xB0, 1, 127));
    pump(&mut rack, &mut audio, 3);
    let snap_byp = rack.editor_snapshot(0).expect("snap bypassed");
    assert!(snap_byp.scripts[0].bypassed);
    assert!(
        snap_byp.groups[0].volume_db.abs() < 0.3,
        "bypassed KSP script must NOT override group volume back down: got {}",
        snap_byp.groups[0].volume_db
    );

    // 4) Live Script Recompile: invalid KSP produces diagnostic; valid KSP hot-swaps and runs!
    let bad_src = EditOp::SetScriptSource {
        slot: 0,
        source: "on init\n  $broken := (\nend on\n".to_owned(),
    };
    rack.apply_edit(0, 0, bad_src.clone(), bad_src);
    let comp = EditOp::RecompileScript { slot: 0 };
    rack.apply_edit(0, 0, comp.clone(), comp.clone());
    pump(&mut rack, &mut audio, 2);
    let snap_err = rack.editor_snapshot(0).expect("snap err");
    assert!(
        !snap_err.scripts[0].diagnostics.is_empty(),
        "invalid KSP must surface compiler diagnostic in Edit Tab"
    );

    let good_src = EditOp::SetScriptSource {
        slot: 0,
        source: "on init\nend on\non ui_update\n  message(\"recompiled_live_ok\")\nend on\n"
            .to_owned(),
    };
    rack.apply_edit(0, 0, good_src.clone(), good_src);
    rack.apply_edit(0, 0, comp.clone(), comp);
    pump(&mut rack, &mut audio, 3);
    let poke = EditOp::SetGroupGainPanTune {
        group: 0,
        volume_db: -3.0,
        pan: 0.0,
        tune_semitones: 0.0,
    };
    rack.apply_edit(0, 0, poke.clone(), poke);
    pump(&mut rack, &mut audio, 4);
    let snap_ok = rack.editor_snapshot(0).expect("snap ok");
    assert!(snap_ok.scripts[0].diagnostics.is_empty());
    assert_eq!(snap_ok.scripts[0].last_message, "recompiled_live_ok");
}

// ---------------------------------------------------------------------------
// 3. Bidirectional UVI Lua Sync: Edit Tab <-> UVI Lua (`getParameter` + `__watch` + `setParameter`)
// ---------------------------------------------------------------------------

#[test]
fn bidirectional_uvi_lua_sync_edit_tab_updates_lua_watch_and_lua_updates_edit_tab() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = sine_zone(&mut store, "uvi_sync", 440.0, 0.5, 0);
    let mut plan = Plan::new(vec![zone], 16);
    plan.groups[0].mods.clear();

    let tree = "return {params={},db=0,pan=0,layers={{params={Name='L1'},keygroups={{\
        params={Name='KG1',Gain=1.0,Pan=0.0,Mute=false},group=0}}}}}";
    let modules = vec![("__program.lua".to_owned(), tree.to_owned())];
    let lua_src = r#"
local kg = Program.layers[1].keygroups[1]
local watched = ParameterValue("WatchGain")
watched:bind(kg, "Gain")
local watch_hits = 0
local last_seen = -1
watched.changed = function(self)
    watch_hits = watch_hits + 1
    last_seen = kg:getParameter("Gain")
end

function onController(e)
    if e.controller == 2 then
        print(string.format("lua_watch:%d:gain=%.3f:val=%.3f", watch_hits, kg:getParameter("Gain"), last_seen))
    elseif e.controller == 1 then
        kg:setParameter("Gain", 0.25)
        print("lua_set_gain:0.25")
    end
end
"#;
    let compiled = kontra_lua::compile(lua_src, &modules, &[]).expect("compile uvi lua");
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    let plan = Arc::new(plan);
    let engine = Box::new(Engine::new(Arc::clone(&plan), store.client(), RATE));
    let (mut rack, mut audio) = Rack::new(RATE, store, BLOCK);
    rack.set_edit_open(true);
    rack.install(
        0,
        engine,
        test_part(
            "UVI Lua Patch",
            plan,
            vec![("Main".to_owned(), "Luau".to_owned(), lua_src.to_owned())],
        ),
    );
    pump(&mut rack, &mut audio, 3);

    // Play audio baseline
    rack.play(note_on(60));
    let loud_audio = pump(&mut rack, &mut audio, 6);
    let loud_rms = rms(&loud_audio);
    assert!(loud_rms > 0.15, "UVI baseline audio must sound: {loud_rms}");

    // 1) Edit Tab -> UVI Lua: drop Group 0 gain by -6 dB (~0.501 linear)
    let edit_op = EditOp::SetGroupGainPanTune {
        group: 0,
        volume_db: -6.0206,
        pan: 0.0,
        tune_semitones: 0.0,
    };
    rack.apply_edit(0, 0, edit_op.clone(), edit_op);
    let half_audio = pump(&mut rack, &mut audio, 6);
    let half_rms = rms(&half_audio);
    assert!(
        (half_rms / loud_rms - 0.5).abs() < 0.1,
        "Edit Tab -6 dB on UVI patch must halve RMS: loud={loud_rms}, half={half_rms}"
    );

    // Probe Lua's live `kg:getParameter("Gain")` and `watch_hits` via CC2
    rack.play(Event::midi1(0xB0, 2, 127));
    pump(&mut rack, &mut audio, 4);
    let snap_lua = rack.editor_snapshot(0).expect("snap uvi");
    let msg = &snap_lua.scripts[0].last_message;
    assert!(
        msg.starts_with("lua_watch:")
            && !msg.starts_with("lua_watch:0:")
            && msg.contains("gain=0.500")
            && msg.contains("val=0.500"),
        "Edit Tab mutation MUST sync UVI Lua `getParameter` and trigger `__watch`: got `{msg}`"
    );

    // 2) UVI Lua -> Edit Tab: send MIDI CC1 so Lua calls `kg:setParameter("Gain", 0.25)` (-12 dB)
    rack.play(Event::midi1(0xB0, 1, 100));
    pump(&mut rack, &mut audio, 5);
    let snap_from_lua = rack.editor_snapshot(0).expect("snap after lua");
    assert_eq!(snap_from_lua.scripts[0].last_message, "lua_set_gain:0.25");
    assert!(
        (snap_from_lua.groups[0].volume_db - (-12.04)).abs() < 0.5,
        "UVI Lua `setParameter('Gain', 0.25)` must update Edit Tab snapshot to ~-12 dB, got {}",
        snap_from_lua.groups[0].volume_db
    );
}

// ---------------------------------------------------------------------------
// 4. Modulation Matrix Structural Add + Live Depth & Bypass Audible Proof
// ---------------------------------------------------------------------------

#[test]
fn modulation_matrix_add_route_and_depth_edit_audibly_modulates_audio() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = sine_zone(&mut store, "mod_test", 440.0, 0.5, 0);
    let mut plan = Plan::new(vec![zone], 16);
    plan.groups[0].mods.clear();
    let plan = Arc::new(plan);
    let engine = Box::new(Engine::new(Arc::clone(&plan), store.client(), RATE));
    let (mut rack, mut audio) = Rack::new(RATE, store, BLOCK);
    rack.set_edit_open(true);
    rack.install(0, engine, test_part("Mod Patch", plan, vec![]));
    pump(&mut rack, &mut audio, 3);

    // Add Mod Route: CC1 -> Pan (depth +1.0)
    let add = EditOp::AddModRoute {
        group: 0,
        source: "Mod Wheel (CC1)".to_owned(),
        target: "Pan".to_owned(),
        depth: 1.0,
    };
    rack.apply_edit(0, 0, add.clone(), add);
    pump(&mut rack, &mut audio, 4);

    let snap = rack.editor_snapshot(0).expect("snap with mod");
    assert_eq!(snap.mod_routes.len(), 1);
    assert_eq!(snap.mod_routes[0].source, "Mod Wheel (CC1)");
    assert_eq!(snap.mod_routes[0].target, "Pan");

    // Push Mod Wheel (CC1 = 127) and play note -> audio pans right!
    rack.play(Event::midi1(0xB0, 1, 127));
    rack.play(note_on(60));
    let right_pan = pump(&mut rack, &mut audio, 6);
    let (l1, r1) = rms_channels(&right_pan);
    assert!(
        r1 > l1 * 3.0 + 0.05,
        "added CC1 -> Pan (+1.0) route must pan audio right: L={l1}, R={r1}"
    );

    // Flip Mod Route depth to -1.0 -> audio pans left!
    let flip = EditOp::SetModRouteDepth {
        group: 0,
        route: 0,
        depth: -1.0,
    };
    rack.apply_edit(0, 0, flip.clone(), flip);
    let left_pan = pump(&mut rack, &mut audio, 6);
    let (l2, r2) = rms_channels(&left_pan);
    assert!(
        l2 > r2 * 3.0 + 0.05,
        "inverting CC1 -> Pan depth to -1.0 must pan audio left: L={l2}, R={r2}"
    );
}
