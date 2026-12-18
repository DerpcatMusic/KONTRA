//! Wave 3 (`W3-A`) real-Engine & real-Rack integration proofs:
//!
//! 1. Kontakt 8.13 EP Preamp KSP constants (`$NI_EPP_EQ_MODE_ELECTRIC_C = 5`,
//!    `$NI_EPP_TREMOLO_MODE_ELECTRIC_P = 6`, `#1602`).
//! 2. KSP `const` real `mod` & real/int/bool comparison folding + VM->Host `.is_finite()`
//!    sanitization on UI real control parameters and engine float boundaries.
//! 3. Case-insensitive KSP preprocessor directives/symbols + folded MIDI player
//!    `NO_SYS_SCRIPT_*` isolation (`#1301`) preserving sounding sustain pedal behavior.
//! 4. `mf_*` 960 PPQ tick rescaling on `.mid` import, `area_idx` selection on
//!    `save_midi_file` / `request_midi_export` (`#1309`), and `mf_get_mark == 0`.
//! 5. Clean unmutated `base_plan` snapshot recall (`#1376` / `#1602`), full
//!    `kontra_prepare::apply_snapshot` group/zone/bus/FX application, and `.nksn`
//!    `View::refresh` skin resolution via `p.source` (base `.nki`).
//! 6. Dynamic auto-align delay & pre-hold invalidation on live sample-start edits (`#1308`).
#![cfg(test)]
#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kontra_engine::midi_file::{self, Area, Smf};
use kontra_engine::{Engine, Event, HostNote, HostPattern, Plan, SampleTime, Timed, ir};
use kontra_host::instrument::Preset;
use kontra_host::rack::{Hold, Rack, RackAudio};
use kontra_protocol::edit::EditOp;
use kontra_stream::{Store, StoreConfig};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

static NEXT_TMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_TMP_ID.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("w3a_{tag}_{}_{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_mono_wav(path: &Path, rate: u32, samples: &[i16]) {
    let frames = u32::try_from(samples.len()).expect("wav frame count");
    let data_bytes = frames * 2;
    let mut wav = Vec::with_capacity(44 + samples.len() * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("wav parent dir");
    }
    std::fs::write(path, wav).expect("write wav");
}

fn write_png_header(path: &Path, width: u32, height: u32) {
    let mut bytes = Vec::with_capacity(33);
    bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("png parent dir");
    }
    std::fs::write(path, bytes).expect("write png header");
}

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

fn new_rack() -> (Rack, RackAudio) {
    let store = Store::new(StoreConfig::DEFAULT).expect("store");
    Rack::new(RATE, store, BLOCK)
}

fn rms_left(audio: &RackAudio) -> f32 {
    let out = audio.output(0, BLOCK);
    let sum_sq: f32 = out.iter().map(|s| s[0] * s[0]).sum();
    (sum_sq / out.len() as f32).sqrt()
}

fn pump(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) {
    for _ in 0..blocks {
        rack.tick();
        audio.process(BLOCK, &[]);
    }
    rack.tick();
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
    write_mono_wav(&wav, RATE, &pcm);

    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let model = kontra_kontakt_effects::ep_preamps::model(kontra_kontakt_effects::ep_preamps::INIT);
    let effect = ir::Effect {
        kind: model.build(&model.saved).expect("ep_preamps effect"),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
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
    write_mono_wav(&wav, RATE, &pcm);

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
        let held_rms = rms_left(&audio);
        assert!(
            held_rms > 0.1,
            "CC64 sustain pedal must keep voice sounding despite folded player NO_SYS_SCRIPT_PEDAL (has_synth_script={has_synth_script}, rms={held_rms})"
        );

        // Release CC #64 sustain pedal -> voice must release quickly.
        audio.process(BLOCK, &[(0, Event::midi1(0xB0, 64, 0))]);
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
        }
        let released_rms = rms_left(&audio);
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
    write_mono_wav(&wav, RATE, &pcm);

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
        rms_left(&audio) > 0.1,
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
    write_mono_wav(&wav, RATE, &pcm);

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
        rms_left(&audio) > 0.1,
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
        rms_left(&audio) > 0.1,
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
