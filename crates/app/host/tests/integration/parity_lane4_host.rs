//! Regression tests for Parity Lane 4:
//! - UI-02: `load_komplete_ui_request` & `load_native_ui_request` wired into `View` & `Rack`
//!   with honest `ir::Impact::Broken` diagnostics on failure.
//! - UI-04: Multi-slot `make_perfview` (`perf_slots`, `active_perf_slot`, `set_perf_slot`)
//!   on `View` and `Rack`.
//! - F6: Missing script `.nka`/`.mid` file diagnostics via `DiskFiles` & `Rack::part_missing_files`.
//! - Honest health & script fault telemetry (`part_script_statuses`, `part_runtime_faults`,
//!   `part_missing_files`, `part_load_summary`).

#![cfg(feature = "compat")]

use std::path::PathBuf;
use std::sync::Arc;

use kontra_engine::{Engine, Event, HostNote, ir};
use kontra_host::rack::{Rack, RackAudio};
use kontra_host::view::{Interfaces, View};
use kontra_stream::{Store, StoreConfig};

fn ksp_script(slot: usize, name: &str, source: &str) -> ir::Script {
    ir::Script {
        name: name.into(),
        slot,
        dialect: ir::Dialect::Ksp,
        source: source.into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    }
}

fn pump_blocks(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) {
    for _ in 0..blocks {
        rack.tick();
        audio.process(64, &[]);
        rack.tick();
    }
}

/// UI-02: `load_komplete_ui` at init builds and displays the `.kscript` UI in
/// `View::of` and `Rack`, and a missing manifest records an explicit
/// `ir::Impact::Broken` diagnostic (`feature = "komplete_ui"`).
#[test]
fn ui02_komplete_ui_loads_in_view_and_rack_and_reports_broken_on_missing() {
    let root = std::env::temp_dir().join(format!("kontra-ui02-kui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let lib = root.join("SynthLib");
    std::fs::create_dir_all(lib.join("Resources/komplete_ui")).unwrap();
    std::fs::create_dir_all(lib.join("Instruments")).unwrap();
    let nki = lib.join("Instruments/Lead.nki");
    std::fs::write(&nki, b"").unwrap();
    let kscript = r#"
View {
    title: "Komplete Lead"
    width: 640
    height: 320
    Row {
        id: "controls"
        Knob {
            id: "cutoff"
            label: "Cutoff"
            min: 20
            max: 20000
            value: 1200
            bind: "$cutoff"
        }
    }
}
"#;
    std::fs::write(lib.join("Resources/komplete_ui/lead_face.kscript"), kscript).unwrap();

    // 1. Valid `load_komplete_ui("lead_face")` -> builds in View::of AND Rack!
    let ksp_ok = r#"
on init
    declare ui_knob $cutoff (20, 20000, 1)
    load_komplete_ui("lead_face")
end on
"#;
    let inst_ok = ir::Instrument {
        name: "Lead".into(),
        source_path: Some(nki.clone()),
        scripts: vec![ksp_script(0, "LeadScript", ksp_ok)],
        ..ir::Instrument::DEFAULT
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let loaded = kontra_host::instrument::build(inst_ok.clone(), 48_000, &mut store);
    let engine = Engine::new(Arc::new(loaded.plan), store.client(), 48_000);
    let (view, diags) =
        View::of_with_diagnostics(&loaded.faces, &loaded.pages, &engine, Some(&nki));
    assert!(diags.is_empty(), "expected no error diagnostics: {diags:?}");
    let view = view.expect("Komplete UI view must be built by View::of");
    assert_eq!(view.tree().pages[0].name, "Komplete Lead");
    assert!(
        view.tree()
            .widgets
            .iter()
            .any(|w| w.name == "cutoff" && w.source_id.is_some()),
        "Komplete UI knob must bind to $cutoff control id"
    );

    // Also verify end-to-end through Rack::load_ir.
    let store2 = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, _audio) = Rack::new(48_000, store2, 512);
    rack.load_ir(0, inst_ok, Some(nki.clone())).unwrap();
    let p = rack.parts()[0].as_ref().expect("part 0 loaded");
    let rack_view = p.view.as_ref().expect("rack view built");
    assert_eq!(rack_view.tree().pages[0].name, "Komplete Lead");
    assert!(
        !p.diagnostics
            .iter()
            .any(|d| d.feature == "komplete_ui" && d.impact == ir::Impact::Broken),
        "valid Komplete UI must not emit a broken diagnostic"
    );

    // 2. Missing `load_komplete_ui("does_not_exist")` -> explicit Broken diagnostic!
    let ksp_missing = r#"
on init
    load_komplete_ui("does_not_exist")
end on
"#;
    let inst_missing = ir::Instrument {
        name: "BrokenKui".into(),
        source_path: Some(nki.clone()),
        scripts: vec![ksp_script(0, "BrokenScript", ksp_missing)],
        ..ir::Instrument::DEFAULT
    };
    rack.load_ir(0, inst_missing, Some(nki.clone())).unwrap();
    let p = rack.parts()[0].as_ref().expect("part 0 loaded");
    let diag = p
        .diagnostics
        .iter()
        .find(|d| d.feature == "komplete_ui" && d.impact == ir::Impact::Broken)
        .expect("missing load_komplete_ui must emit an explicit Broken diagnostic");
    assert!(
        diag.detail.contains("does_not_exist"),
        "diagnostic detail should name the missing request: {}",
        diag.detail
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// UI-02: `load_native_ui` loads in `View::of` and `Rack`, and emits an explicit
/// `ir::Impact::Broken` diagnostic (`feature = "native_ui"`) when missing or broken.
#[test]
fn ui02_native_ui_loads_in_view_and_rack_and_reports_broken_on_failure() {
    let root = std::env::temp_dir().join(format!("kontra-ui02-nui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let lib = root.join("NativeLib");
    std::fs::create_dir_all(lib.join("Resources/native_ui")).unwrap();
    std::fs::create_dir_all(lib.join("Instruments")).unwrap();
    let nki = lib.join("Instruments/Pad.nki");
    std::fs::write(&nki, b"").unwrap();
    let nui_src = r#"
local ui = require "native_ui"
return function()
    return @ui.VStack {
        @ui.Text { text = "Native UI Ready" }
    }
end
"#;
    std::fs::write(lib.join("Resources/native_ui/pad_ui.nui"), nui_src).unwrap();

    // 1. Valid `load_native_ui("pad_ui")` -> renders in View::of and Rack!
    let ksp_ok = r#"
on init
    load_native_ui("pad_ui")
end on
"#;
    let inst_ok = ir::Instrument {
        name: "Pad".into(),
        source_path: Some(nki.clone()),
        scripts: vec![ksp_script(0, "PadScript", ksp_ok)],
        ..ir::Instrument::DEFAULT
    };
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, _audio) = Rack::new(48_000, store, 512);
    rack.load_ir(0, inst_ok, Some(nki.clone())).unwrap();
    let p = rack.parts()[0].as_ref().expect("part 0 loaded");
    let view = p.view.as_ref().expect("native_ui view must be built");
    assert!(
        view.tree().native_ui.is_some(),
        "native_ui metadata must be set on the built interface"
    );
    assert!(
        view.tree()
            .widgets
            .iter()
            .any(|w| w.text.contains("Native UI Ready")),
        "expected lowered native_ui text widget, got: {:?}",
        view.tree().widgets
    );
    assert!(
        !p.diagnostics
            .iter()
            .any(|d| d.feature == "native_ui" && d.impact == ir::Impact::Broken),
        "valid native_ui must not emit broken diagnostics: {:?}",
        p.diagnostics
    );

    // 2. Missing `load_native_ui("missing_nui")` -> Broken diagnostic!
    let ksp_missing = r#"
on init
    load_native_ui("missing_nui")
end on
"#;
    let inst_missing = ir::Instrument {
        name: "BrokenNui".into(),
        source_path: Some(nki.clone()),
        scripts: vec![ksp_script(0, "BrokenNuiScript", ksp_missing)],
        ..ir::Instrument::DEFAULT
    };
    rack.load_ir(0, inst_missing, Some(nki.clone())).unwrap();
    let p = rack.parts()[0].as_ref().expect("part 0 loaded");
    let diag = p
        .diagnostics
        .iter()
        .find(|d| d.feature == "native_ui" && d.impact == ir::Impact::Broken)
        .expect("missing load_native_ui must emit a Broken diagnostic");
    assert!(
        diag.detail.contains("missing_nui"),
        "diagnostic detail should name the missing native_ui entry: {}",
        diag.detail
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// UI-02 runtime: calling `load_komplete_ui(...)` from a `on ui_control` callback
/// after init loads the Komplete UI interface via `View::refresh` / `Rack::tick`.
#[test]
fn ui02_runtime_komplete_ui_request_updates_view_on_refresh() {
    let root = std::env::temp_dir().join(format!("kontra-ui02-rt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let lib = root.join("RtLib");
    std::fs::create_dir_all(lib.join("Resources/komplete_ui")).unwrap();
    std::fs::create_dir_all(lib.join("Instruments")).unwrap();
    let nki = lib.join("Instruments/Dynamic.nki");
    std::fs::write(&nki, b"").unwrap();
    let kscript = r#"
View {
    title: "Runtime Face"
    width: 500
    height: 250
    Row {
        Label { id: "banner", text: "Loaded At Runtime" }
    }
}
"#;
    std::fs::write(lib.join("Resources/komplete_ui/rt_face.kscript"), kscript).unwrap();

    let ksp = r#"
on init
    make_perfview
    declare ui_button $open_kui
end on
on ui_control ($open_kui)
    load_komplete_ui("rt_face")
end on
"#;
    let inst = ir::Instrument {
        name: "Dynamic".into(),
        source_path: Some(nki.clone()),
        scripts: vec![ksp_script(0, "Dyn", ksp)],
        ..ir::Instrument::DEFAULT
    };
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(48_000, store, 512);
    rack.show_interfaces(Interfaces::Shown);
    rack.load_ir(0, inst, Some(nki.clone())).unwrap();
    pump_blocks(&mut rack, &mut audio, 3);

    let btn_idx = rack.parts()[0]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .and_then(|v| {
            v.tree()
                .widgets
                .iter()
                .position(|w| w.name.contains("open_kui"))
        })
        .expect("button widget present");
    rack.control(0, btn_idx, None, 1.0, Default::default());
    pump_blocks(&mut rack, &mut audio, 4);

    let view = rack.parts()[0]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .expect("view present");
    assert_eq!(view.tree().pages[0].name, "Runtime Face");
    assert!(
        view.tree()
            .widgets
            .iter()
            .any(|w| w.text.contains("Loaded At Runtime"))
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// UI-04: Multi-slot `make_perfview` (e.g. Main + Chaos FX) builds ALL performing
/// slots, defaults to the first performing slot, and switches cleanly via `View` and `Rack`.
#[test]
fn ui04_multi_slot_perfview_builds_and_switches_cleanly() {
    let slot0_ksp = r#"
on init
    make_perfview
    set_ui_height_px(200)
    declare ui_knob $main_vol (0, 100, 1)
    set_text($main_vol, "Main Volume")
end on
"#;
    let slot1_ksp = r#"
on init
    make_perfview
    set_ui_height_px(300)
    declare ui_knob $chaos_mix (0, 100, 1)
    set_text($chaos_mix, "Chaos FX Mix")
end on
"#;
    let inst = ir::Instrument {
        name: "DualPerf".into(),
        scripts: vec![
            ksp_script(0, "Main", slot0_ksp),
            ksp_script(1, "ChaosFX", slot1_ksp),
        ],
        ..ir::Instrument::DEFAULT
    };
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, _audio) = Rack::new(48_000, store, 512);
    rack.load_ir(0, inst, None).unwrap();

    // Default active slot is slot 0, and both performing slots are exposed.
    assert_eq!(rack.perf_slots(0), &[0, 1]);
    assert_eq!(rack.active_perf_slot(0), 0);
    let has_widget = |rack: &Rack, needle: &str| {
        rack.parts()[0]
            .as_ref()
            .and_then(|p| p.view.as_ref())
            .is_some_and(|v| {
                v.tree()
                    .widgets
                    .iter()
                    .any(|w| w.name.contains(needle) || w.text.contains(needle))
            })
    };
    assert!(has_widget(&rack, "main_vol"));
    assert!(!has_widget(&rack, "chaos_mix"));

    let rev_before = rack.parts()[0]
        .as_ref()
        .unwrap()
        .view
        .as_ref()
        .unwrap()
        .revision;

    // Switch to slot 1 (Chaos FX).
    assert!(rack.set_perf_slot(0, 1));
    assert_eq!(rack.active_perf_slot(0), 1);
    assert!(has_widget(&rack, "chaos_mix"));
    assert!(!has_widget(&rack, "main_vol"));
    let rev_after = rack.parts()[0]
        .as_ref()
        .unwrap()
        .view
        .as_ref()
        .unwrap()
        .revision;
    assert!(
        rev_after > rev_before,
        "switching perf slot must bump view revision"
    );

    // Switching to an invalid slot returns false and keeps slot 1 active.
    assert!(!rack.set_perf_slot(0, 7));
    assert_eq!(rack.active_perf_slot(0), 1);

    // Switch cleanly back to slot 0 (Main).
    assert!(rack.set_perf_slot(0, 0));
    assert_eq!(rack.active_perf_slot(0), 0);
    assert!(has_widget(&rack, "main_vol"));

    // Load summary also reports the multi-slot perfview list.
    let summary = rack
        .part_load_summary(0)
        .expect("part_load_summary present");
    assert_eq!(summary.perfview_slots, vec![0, 1]);
}

/// Telemetry & F6: Script compile errors, live runtime faults (init + audio thread),
/// missing `.nka` files, and load summary counters are honestly exposed on `Rack`.
#[test]
fn telemetry_exposes_script_statuses_runtime_faults_missing_files_and_load_summary() {
    // Slot 0 compiles cleanly, triggers a missing `.nka` read in `on init` AND a
    // divide-by-zero fault in `on note` (audio thread!).
    let slot0_ksp = r#"
on init
    make_perfview
    declare %map[4]
    declare $zero := 0
    declare $res := 0
    load_array_str(%map, "Data\missing_articulations.nka")
    $res := 10 / $zero
end on
on note
    $res := 20 / $zero
end on
"#;
    // Slot 1 has a KSP syntax error so it fails to compile.
    let slot1_broken = "on init\n  declare $broken := (\nend on\n";

    let mut inst = ir::Instrument {
        name: "HealthCheck".into(),
        source_path: Some(PathBuf::from("/virtual/HealthCheck.nki")),
        scripts: vec![
            ksp_script(0, "EngineScript", slot0_ksp),
            ksp_script(1, "BrokenFx", slot1_broken),
        ],
        ..ir::Instrument::DEFAULT
    };
    // Add 2 groups: 1 active group with 1 zone pointing to a missing WAV, 1 purged group with 1 zone.
    inst.samples.push(ir::Sample {
        name: "missing.wav".into(),
        file: PathBuf::from("/nonexistent_kontra_test_dir/missing.wav"),
        offset: 0,
        len: None,
        rate: 48_000,
        channels: 2,
        frames: 48_000,
        keystream: None,
        raw: None,
    });
    let zone = ir::Zone {
        id: 1,
        sample: 0,
        keys: 60..=60,
        velocities: 1..=127,
        velocity_fade: (0, 0),
        key_fade: (0, 0),
        crossfades: Vec::new(),
        root: 60,
        tune: 0.0,
        volume_db: 0.0,
        pan: 0.0,
        start: 0,
        end: 0,
        start_mod: 0,
        loops: Vec::new(),
        one_shot: false,
        reverse: false,
        mix: Vec::new(),
        slot: 0,
        envelopes: Vec::new(),
    };
    inst.groups = vec![
        ir::Group {
            name: "Active".into(),
            zones: vec![zone.clone()],
            ..ir::Group::DEFAULT
        },
        ir::Group {
            name: "Purged".into(),
            purged: true,
            zones: vec![zone],
            ..ir::Group::DEFAULT
        },
    ];

    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(48_000, store, 512);
    rack.show_interfaces(Interfaces::Shown);
    rack.load_ir(0, inst, Some(PathBuf::from("/virtual/HealthCheck.nki")))
        .unwrap();

    // 1. Script statuses capture BOTH compiled slot 0 and failed slot 1.
    let statuses = rack.part_script_statuses(0);
    assert_eq!(statuses.len(), 2);
    assert_eq!(statuses[0].slot, 0);
    assert_eq!(statuses[0].name, "EngineScript");
    assert_eq!(statuses[0].dialect, "KSP");
    assert!(statuses[0].compiled);
    assert!(statuses[0].error.is_none());
    assert!(statuses[0].has_ui);

    assert_eq!(statuses[1].slot, 1);
    assert_eq!(statuses[1].name, "BrokenFx");
    assert_eq!(statuses[1].dialect, "KSP");
    assert!(!statuses[1].compiled);
    assert!(statuses[1].error.is_some());
    assert!(!statuses[1].has_ui);

    // KSP compile failure diagnostic includes exact slot number, script name, and error message.
    let p = rack.parts()[0].as_ref().unwrap();
    let compile_diag = p
        .diagnostics
        .iter()
        .find(|d| d.feature == "script compile" && d.impact == ir::Impact::Broken)
        .expect("KSP compile error must emit Broken diagnostic");
    assert!(
        compile_diag.detail.contains("slot 2") && compile_diag.detail.contains("BrokenFx"),
        "compile diagnostic must include slot number and script name: {}",
        compile_diag.detail
    );

    // 2. Missing `.nka` file from `on init` is recorded (normalized) and reported.
    assert_eq!(
        rack.part_missing_files(0),
        vec!["Data/missing_articulations.nka"]
    );
    assert!(
        p.diagnostics
            .iter()
            .any(|d| d.feature == "missing script file"
                && d.detail.contains("Data/missing_articulations.nka")),
        "missing script file must surface in part diagnostics"
    );

    // 3. Init-time divide-by-zero fault is captured immediately.
    let init_faults = rack.part_runtime_faults(0);
    assert_eq!(init_faults.len(), 1);
    assert_eq!(init_faults[0].0, 0);
    assert_eq!(init_faults[0].1, "EngineScript");
    assert_eq!(
        init_faults[0].2.divide_by_zero, 1,
        "init-time divide_by_zero fault must be captured"
    );

    // 4. Trigger `on note` on the audio thread -> live runtime fault count increments to 2!
    rack.play(Event::NoteOn {
        note: HostNote {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: false,
        },
        velocity: 1.0,
        tune: 0.0,
    });
    pump_blocks(&mut rack, &mut audio, 4);
    let live_faults = rack.part_runtime_faults(0);
    assert_eq!(
        live_faults[0].2.divide_by_zero, 2,
        "audio-thread runtime divide_by_zero fault must propagate via LookFrame"
    );

    // 5. Honest load summary counters.
    let summary = rack
        .part_load_summary(0)
        .expect("part_load_summary present");
    assert_eq!(summary.format, "Kontakt");
    assert_eq!(summary.groups, 2);
    assert_eq!(summary.zones_translated, 2);
    assert_eq!(summary.zones_prepared, 0);
    assert_eq!(summary.missing_samples, 1);
    assert!(
        !summary.unprepared_reasons.is_empty(),
        "unprepared reasons must explain why zones were not prepared"
    );
    assert_eq!(summary.perfview_slots, vec![0]);
}

#[test]
fn runtime_evidence_gaps_refresh_during_playback_without_open_view_or_manual_refresh() {
    let mut inst = ir::Instrument {
        name: "HiddenGaps".into(),
        source_path: Some(PathBuf::from("/virtual/HiddenGaps.nki")),
        ..ir::Instrument::DEFAULT
    };
    inst.groups.push(ir::Group {
        name: "Main".into(),
        ..ir::Group::DEFAULT
    });
    // A known parameter on an absent effect slot legitimately returns zero.
    // Unknown IDs exercise the unanswered path independently of that fallback.
    inst.scripts.push(ir::Script {
        name: "HeadlessScript".into(),
        slot: 0,
        dialect: ir::Dialect::Ksp,
        source: r#"on init
            declare $x := 0
            load_performance_view("missing_view.nckp")
            $x := get_engine_par($ENGINE_PAR_IRC_FREQ_HIGHPASS_ER, 0, 0, -1)
            $x := get_engine_par(99001, 0, 0, -1)
        end on
        on note
            $x := get_engine_par(99001, 0, 0, -1)
            set_engine_par(99002, 250000, 0, 1, -1)
            $x := 1 / 0
        end on"#
            .into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    });

    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(48_000, store, 512);
    // Interfaces explicitly hidden — no open script view and no manual refresh call.
    rack.show_interfaces(Interfaces::Hidden);
    rack.load_ir(0, inst, Some(PathBuf::from("/virtual/HiddenGaps.nki")))
        .expect("load_ir");

    assert!(
        rack.perf_slots(0).is_empty(),
        "the script must have no performance page"
    );

    // Init-time gaps are immediately visible before any audio block runs.
    let init_gaps = rack.part_runtime_gaps(0);
    assert!(
        !init_gaps
            .iter()
            .any(|g| g.contains("$ENGINE_PAR_IRC_FREQ_HIGHPASS_ER")),
        "{init_gaps:?}"
    );
    assert!(
        init_gaps.iter().any(|g| g.contains("HeadlessScript")
            && g.contains("LoadPerformanceView")
            && g.contains("(1×)")),
        "init unhandled action must be reported: {init_gaps:?}"
    );
    assert!(
        init_gaps
            .iter()
            .any(|g| g.contains("unanswered engine parameter")
                && g.contains("par#99001")
                && g.contains("group=0, slot=0, generic=-1")
                && g.contains("(1×)")),
        "init GetEnginePar miss address must be reported: {init_gaps:?}"
    );

    // Settle initial Command::Install onto the audio thread.
    pump_blocks(&mut rack, &mut audio, 2);

    // Deliver NoteOn directly on the audio thread (simulating DAW MIDI input)
    // with Interfaces::Hidden and WITHOUT calling request_telemetry_refresh.
    let note_on = Event::NoteOn {
        note: HostNote {
            port: 0,
            channel: 0,
            key: 60,
            id: 1,
            clap: false,
        },
        velocity: 1.0,
        tune: 0.0,
    };
    audio.process(512, &[(0, note_on)]);
    rack.tick();
    audio.process(512, &[]);
    rack.tick();

    let live_gaps = rack.part_runtime_gaps(0);
    assert!(
        live_gaps
            .iter()
            .any(|g| g.contains("par#99001") && g.contains("(2×)")),
        "playback GetEnginePar miss count must refresh automatically while hidden: {live_gaps:?}"
    );
    assert!(
        live_gaps
            .iter()
            .any(|g| g.contains("unanswered engine parameter")
                && g.contains("par#99002")
                && g.contains("group=0, slot=1, generic=-1")
                && g.contains("(1×)")),
        "playback SetEnginePar miss must refresh automatically while hidden: {live_gaps:?}"
    );
    let live_faults = rack.part_runtime_faults(0);
    assert!(
        live_faults
            .iter()
            .any(|(slot, name, f)| *slot == 0 && name == "HeadlessScript" && f.divide_by_zero == 1),
        "playback divide_by_zero fault must refresh automatically while hidden: {live_faults:?}"
    );

    // Subsequent idle blocks must send zero LookFrames while hidden.
    let looks_after = rack.looks_sent();
    for _ in 0..8 {
        audio.process(512, &[]);
        rack.tick();
    }
    assert_eq!(
        rack.looks_sent(),
        looks_after,
        "idle hidden blocks must not poll telemetry"
    );
}

#[test]
fn runtime_faults_and_gaps_preserve_sparse_slot_identity_after_bypassed_and_failed_slots() {
    let mut inst = ir::Instrument {
        name: "SparseSlots".into(),
        source_path: Some(PathBuf::from("/virtual/SparseSlots.nki")),
        ..ir::Instrument::DEFAULT
    };
    inst.groups.push(ir::Group {
        name: "G0".into(),
        ..ir::Group::DEFAULT
    });
    // Slot 0 bypassed (omitted), Slot 1 compile failure, Slot 2 bypassed (omitted),
    // Slot 3 compiled runtime script -> VM index 0 must still report source slot 3!
    inst.scripts.push(ir::Script {
        name: "BrokenSlot2".into(),
        slot: 1,
        dialect: ir::Dialect::Ksp,
        source: "on init\n  declare $broken := (\nend on".into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    });
    inst.scripts.push(ir::Script {
        name: "SparseLive".into(),
        slot: 3,
        dialect: ir::Dialect::Ksp,
        source: r#"on init
            declare $x := 1 / 0
            load_performance_view("missing.nckp")
        end on
        on note
            $x := 1 / 0
            $x := get_engine_par(99003, 0, 2, -1)
        end on"#
            .into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    });

    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(48_000, store, 512);
    rack.show_interfaces(Interfaces::Hidden);
    rack.load_ir(0, inst, Some(PathBuf::from("/virtual/SparseSlots.nki")))
        .expect("load_ir");

    let init_faults = rack.part_runtime_faults(0);
    assert_eq!(init_faults.len(), 1);
    assert_eq!(
        init_faults[0].0, 3,
        "init fault must preserve actual sparse slot 3 after bypassed/failed slots"
    );
    assert_eq!(init_faults[0].1, "SparseLive");
    assert_eq!(init_faults[0].2.divide_by_zero, 1);

    let init_gaps = rack.part_runtime_gaps(0);
    assert!(
        init_gaps
            .iter()
            .any(|g| g
                .starts_with("slot 4 (SparseLive): unhandled script action LoadPerformanceView")),
        "init gap must attribute to 1-based slot 4 (SparseLive): {init_gaps:?}"
    );

    pump_blocks(&mut rack, &mut audio, 2);
    audio.process(
        512,
        &[(
            0,
            Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: 1,
                    clap: false,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        )],
    );
    pump_blocks(&mut rack, &mut audio, 3);

    let live_faults = rack.part_runtime_faults(0);
    assert_eq!(live_faults.len(), 1);
    assert_eq!(
        live_faults[0].0, 3,
        "live fault must keep sparse slot 3 after LookFrame refresh"
    );
    assert_eq!(live_faults[0].1, "SparseLive");
    assert_eq!(live_faults[0].2.divide_by_zero, 2);

    let live_gaps = rack.part_runtime_gaps(0);
    assert!(
        live_gaps.iter().any(
            |g| g.starts_with("slot 4 (SparseLive): unanswered engine parameter")
                && g.contains("par#99003")
                && g.contains("group=0, slot=2, generic=-1")
        ),
        "live gap must keep sparse slot 4 (SparseLive): {live_gaps:?}"
    );

    // Reload a clean instrument in part 0 -> generation guard prevents stale gaps/faults.
    let clean = ir::Instrument {
        name: "CleanReplacement".into(),
        source_path: Some(PathBuf::from("/virtual/CleanReplacement.nki")),
        ..ir::Instrument::DEFAULT
    };
    rack.load_ir(
        0,
        clean,
        Some(PathBuf::from("/virtual/CleanReplacement.nki")),
    )
    .expect("reload clean");
    pump_blocks(&mut rack, &mut audio, 3);
    assert!(
        rack.part_runtime_gaps(0).is_empty(),
        "stale generation gaps must not leak after reload: {:?}",
        rack.part_runtime_gaps(0)
    );
    assert!(
        rack.part_runtime_faults(0).is_empty(),
        "stale generation faults must not leak after reload: {:?}",
        rack.part_runtime_faults(0)
    );
}

#[test]
fn runtime_gaps_reports_explicit_bounded_overflow() {
    let mut inst = ir::Instrument {
        name: "OverflowGaps".into(),
        source_path: Some(PathBuf::from("/virtual/OverflowGaps.nki")),
        ..ir::Instrument::DEFAULT
    };
    inst.groups.push(ir::Group {
        name: "G0".into(),
        ..ir::Group::DEFAULT
    });
    inst.scripts.push(ir::Script {
        name: "OverflowScript".into(),
        slot: 0,
        dialect: ir::Dialect::Ksp,
        source: r#"on init
            declare $i := 0
            declare $v := 0
            while ($i < 70)
                $v := get_engine_par(99004, 0, $i, -1)
                inc($i)
            end while
        end on"#
            .into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    });

    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, _audio) = Rack::new(48_000, store, 512);
    rack.load_ir(0, inst, Some(PathBuf::from("/virtual/OverflowGaps.nki")))
        .expect("load_ir");

    let gaps = rack.part_runtime_gaps(0);
    assert!(
        gaps.iter().any(
            |g| g.contains("omitted 6 additional engine parameter gap call(s)")
                && g.contains("64-entry limit")
        ),
        "overflow beyond 64 distinct parameter addresses must be reported explicitly: {gaps:?}"
    );
}
