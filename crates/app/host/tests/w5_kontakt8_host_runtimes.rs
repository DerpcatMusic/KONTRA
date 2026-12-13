//! Wave 5 L2 behavioral & audio proofs for all 4 Kontakt 8 Host Runtimes,
//! the 5 NKS2 / Komplete UI KSP commands, and the 4 `$CONTROL_PAR_NKS_*` live consumers:
//! 1. Kontakt 8 NKS2 Navigation (`set_nks_nav_par`, `set_nks_nav_name`, `reset_nks_nav`,
//!    `$CONTROL_PAR_NKS_TYPE`, `_STYLE`, `_NUM_VALUES`, `_STR_VALUES`)
//! 2. Kontakt 8 Komplete UI (`.kscript`) & Native UI (`load_komplete_ui`, `load_native_ui`)
//! 3. Kontakt 8 MIDI Tools (Chords, Phrases/Arp, Transpose/Quantize) & Leap (`.nkl`)
//! 4. Master Editor Microtuning / Scala (`.scl` + `.kbm`) + `set_global_key`/`set_global_scale`
#![cfg(test)]

use std::sync::Arc;

use kontra_engine::{
    ArpDirection, ArpTool, Engine, Event, HostNote, HostPattern, MidiToolKind, Plan, Region,
    SampleTime, Timed, ToolsChain, Zone,
};
use kontra_face::{Face, Live, Looks, NksParamStyle, NksParamType};
use kontra_host::k8_tools::{
    install_leap_on_engine, install_tools_on_engine, load_nkl_bytes, load_tools_preset_json,
};
use kontra_host::komplete_ui::{
    face_control_ids, load_komplete_ui_file, load_komplete_ui_request, load_native_ui_request,
};
use kontra_host::microtuning::{clear_microtuning_on_engine, install_scala_on_engine};
use kontra_host::nks::NksHostBridge;
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
use kontra_ui_model as ui;

const RATE: u32 = 48_000;
const C4_HZ: f64 = 261.625_565_300_598_6;

fn sine_zone(store: &mut Store, freq_hz: f64, root: u8) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 96_000u64;
    let mut bytes = Vec::with_capacity((frames as usize) * 4);
    for i in 0..frames {
        let phase = 2.0 * std::f64::consts::PI * freq_hz * (i as f64) / f64::from(RATE);
        let sample = (phase.sin() * 0.5) as f32;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let key = BlobKey {
        file: format!("sine_{freq_hz:.2}_r{root}").into(),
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
    let mut z = Zone::new(region, root, RATE);
    z.keys = 0..=127;
    z
}

fn saw_zone(store: &mut Store, freq_hz: f64, root: u8) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 96_000u64;
    let mut bytes = Vec::with_capacity((frames as usize) * 4);
    for i in 0..frames {
        let cyc = ((freq_hz * (i as f64) / f64::from(RATE)) % 1.0) as f32;
        let sample = (cyc * 2.0 - 1.0) * 0.45;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let key = BlobKey {
        file: format!("saw_{freq_hz:.2}_r{root}").into(),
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
    let mut z = Zone::new(region, root, RATE);
    z.keys = 0..=127;
    z
}

fn build_engine(zone: Zone, store: &Store, scripts: &[&str]) -> (Engine, Vec<kontra_ksp::Script>) {
    let compiled: Vec<_> = scripts
        .iter()
        .map(|s| kontra_ksp::compile(s, &[]).unwrap())
        .collect();
    let mut plan = Plan::new(vec![zone], 32);
    plan.scripts = compiled
        .iter()
        .map(|sc| kontra_host::script::plan(sc, &[], &[]))
        .collect();
    let engine = Engine::new(Arc::new(plan), store.client(), RATE);
    (engine, compiled)
}

fn note_on(at: u64, key: u8, vel: f64) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: false,
            },
            velocity: vel,
            tune: 0.0,
        },
    }
}

fn note_off(at: u64, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOff(HostPattern {
            port: 0,
            channel: 0,
            key: i32::from(key),
            id: -1,
            clap: false,
        }),
    }
}

fn rms(buf: &[[f32; 2]]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f32 = buf.iter().map(|f| 0.5 * (f[0] * f[0] + f[1] * f[1])).sum();
    (sum / buf.len() as f32).sqrt()
}

fn diff_rms(a: &[[f32; 2]], b: &[[f32; 2]]) -> f32 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let sum: f32 = a[..n]
        .iter()
        .zip(&b[..n])
        .map(|(x, y)| {
            let dl = x[0] - y[0];
            let dr = x[1] - y[1];
            0.5 * (dl * dl + dr * dr)
        })
        .sum();
    (sum / n as f32).sqrt()
}

/// Estimates fundamental frequency of a mono-like sine buffer via upward zero-crossing interpolation.
fn estimate_freq_hz(buf: &[[f32; 2]], sample_rate: f64) -> f64 {
    let mut crossings = Vec::new();
    for i in 1..buf.len() {
        let prev = buf[i - 1][0];
        let curr = buf[i][0];
        if prev <= 0.0 && curr > 0.0 {
            let frac = f64::from(-prev) / f64::from(curr - prev);
            crossings.push((i - 1) as f64 + frac);
        }
    }
    assert!(
        crossings.len() >= 4,
        "expected >= 4 upward zero crossings, got {}",
        crossings.len()
    );
    let first = crossings[1];
    let last = *crossings.last().unwrap();
    let periods = (crossings.len() - 2) as f64;
    let avg_period_samples = (last - first) / periods;
    sample_rate / avg_period_samples
}

#[test]
fn nks2_nav_ksp_and_control_par_live_mapping() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zone = sine_zone(&mut store, C4_HZ, 60);
    let src = r#"
        on init
            make_perfview
            declare ui_knob $cutoff (0, 1000, 1)
            set_control_par_str(get_ui_id($cutoff), $CONTROL_PAR_AUTOMATION_NAME, "Filter Cutoff")
            set_control_par(get_ui_id($cutoff), $CONTROL_PAR_NKS_TYPE, $NI_NKS_TYPE_CONTINUOUS_UNI)
            set_control_par(get_ui_id($cutoff), $CONTROL_PAR_NKS_STYLE, $NI_NKS_STYLE_KNOB)

            declare ui_switch $power
            set_control_par_str(get_ui_id($power), $CONTROL_PAR_AUTOMATION_NAME, "FX Power")
            set_control_par(get_ui_id($power), $CONTROL_PAR_NKS_TYPE, $NI_NKS_TYPE_TOGGLE)
            set_control_par(get_ui_id($power), $CONTROL_PAR_NKS_STYLE, $NI_NKS_STYLE_POWER)
            set_control_par(get_ui_id($power), $CONTROL_PAR_NKS_NUM_VALUES, 2)
            set_control_par_str(get_ui_id($power), $CONTROL_PAR_NKS_STR_VALUES, "Off|On")

            declare ui_menu $mode
            add_menu_item($mode, "LP24", 0)
            add_menu_item($mode, "BP12", 1)
            add_menu_item($mode, "HP12", 2)
            set_control_par_str(get_ui_id($mode), $CONTROL_PAR_AUTOMATION_NAME, "Filter Mode")
            set_control_par(get_ui_id($mode), $CONTROL_PAR_NKS_TYPE, $NI_NKS_TYPE_DISCRETE_UNI)
            set_control_par(get_ui_id($mode), $CONTROL_PAR_NKS_STYLE, $NI_NKS_STYLE_FILTERTYPE)
            set_control_par(get_ui_id($mode), $CONTROL_PAR_NKS_NUM_VALUES, 3)
            set_control_par_str(get_ui_id($mode), $CONTROL_PAR_NKS_STR_VALUES, "LP24|BP12|HP12")

            declare $last_cutoff := 0
            declare ui_button $reset_btn

            set_nks_nav_name(0, -1, "Main Synth")
            set_nks_nav_name(0, -2, "Filter")
            set_nks_nav_par(0, -1, 1)
            set_nks_nav_par(0, 0, get_ui_id($cutoff))
            set_nks_nav_name(0, 0, "Cutoff")
            set_nks_nav_par(0, 1, get_ui_id($mode))
            set_nks_nav_name(0, 1, "Mode")

            set_nks_nav_name(1, -1, "Effects")
            set_nks_nav_par(1, 0, get_ui_id($power))
            set_nks_nav_name(1, 0, "Power")
        end on

        on ui_control ($cutoff)
            $last_cutoff := $cutoff
            message("cutoff_updated")
        end on

        on ui_control ($reset_btn)
            reset_nks_nav()
        end on
    "#;
    let (mut engine, scripts) = build_engine(zone, &store, &[src]);
    let face = Face::of(&scripts[0], &[]);
    let live = Live::new(&face, 0, &engine, &|_| None).unwrap();

    // 1. Verify live $CONTROL_PAR_NKS_* consumption on Face/Live
    let mode_ref = ui::WidgetRef(
        live.tree
            .widgets
            .iter()
            .position(|w| w.name == "$mode")
            .unwrap(),
    );
    let mode_meta = live
        .nks_control(mode_ref)
        .expect("$mode must have live NksControlMeta");
    assert_eq!(mode_meta.nks_type, NksParamType::DiscreteUni);
    assert_eq!(mode_meta.nks_style, NksParamStyle::FilterType);
    assert_eq!(mode_meta.num_values, Some(3));
    assert_eq!(mode_meta.str_values, vec!["LP24", "BP12", "HP12"]);
    assert_eq!(mode_meta.format_value_label(1.0), Some("BP12"));
    assert_eq!(mode_meta.step_count(), Some(3));

    // 2. Verify live NksHostBridge snapshot joins Engine NksNavState + Face NksControlMeta
    let snap = NksHostBridge::snapshot(&engine, &live);
    assert_eq!(snap.pages.len(), 2);
    assert_eq!(snap.pages[0].name, "Main Synth");
    assert_eq!(snap.pages[0].section, "Filter");
    assert_eq!(snap.pages[0].bank_id, 1);
    assert_eq!(snap.pages[0].slots.len(), 2);
    assert_eq!(snap.pages[0].slots[0].name, "Cutoff");
    assert_eq!(snap.pages[0].slots[0].nks_type, NksParamType::ContinuousUni);
    assert_eq!(snap.pages[0].slots[0].nks_style, NksParamStyle::Knob);
    assert_eq!(snap.pages[0].slots[1].name, "Mode");
    assert_eq!(snap.pages[0].slots[1].nks_type, NksParamType::DiscreteUni);
    assert_eq!(snap.pages[0].slots[1].nks_style, NksParamStyle::FilterType);
    assert_eq!(snap.pages[0].slots[1].num_values, Some(3));
    assert_eq!(
        snap.pages[0].slots[1].str_values,
        vec!["LP24", "BP12", "HP12"]
    );

    // 3. Step pages and write hardware encoder value -> triggers live KSP on ui_control!
    assert_eq!(NksHostBridge::next_page(&mut engine), 1);
    let p1 = NksHostBridge::active_page(&engine, &live).unwrap();
    assert_eq!(p1.name, "Effects");
    assert_eq!(p1.slots[0].name, "Power");
    assert_eq!(p1.slots[0].nks_type, NksParamType::Toggle);
    assert_eq!(p1.slots[0].nks_style, NksParamStyle::Power);
    assert_eq!(p1.slots[0].str_values, vec!["Off", "On"]);

    assert_eq!(NksHostBridge::prev_page(&mut engine), 0);
    assert!(NksHostBridge::write_active_slot_value(
        &mut engine,
        &live,
        0,
        0,
        742
    ));
    assert_eq!(engine.message(), "cutoff_updated");

    // 4. Trigger reset_nks_nav() from KSP callback -> clears all pages cleanly
    let reset_id = live
        .tree
        .widgets
        .iter()
        .find(|w| w.name == "$reset_btn")
        .unwrap()
        .source_id
        .unwrap();
    let gen_before = engine.nks_nav().generation();
    engine.set_control(0, reset_id, 1);
    assert!(engine.nks_nav().generation() > gen_before);
    assert_eq!(engine.nks_nav().active_page_count(), 0);
    let after_reset = NksHostBridge::snapshot(&engine, &live);
    assert!(after_reset.pages.is_empty());
}

#[test]
fn komplete_ui_kscript_and_native_ui_live_session() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zone = sine_zone(&mut store, C4_HZ, 60);
    let ksp = r#"
        on init
            make_perfview
            declare ui_knob $cutoff (20, 20000, 1)
            declare ui_switch $drive_on
            load_komplete_ui("synth_face")
            load_native_ui("nui/main")
        end on

        on ui_control ($cutoff)
            message("kui_cutoff_moved")
        end on
    "#;
    let (mut engine, scripts) = build_engine(zone, &store, &[ksp]);
    let face = Face::of(&scripts[0], &[]);

    // 1. Verify load_komplete_ui & load_native_ui recorded real requests on Engine
    assert_eq!(engine.komplete_ui_request(), Some("synth_face"));
    assert_eq!(engine.komplete_ui_generation(), 1);
    assert_eq!(engine.native_ui_request(), Some("nui/main"));
    assert_eq!(engine.native_ui_generation(), 1);

    // 2. Resolve .kscript from resource container and build live interactive ui::Interface
    let kscript_src = r#"
        View {
            title: "Komplete Synth"
            width: 720
            height: 360
            Row {
                id: "main_row"
                spacing: 16
                padding: 12
                Knob {
                    id: "cutoff"
                    label: "Cutoff"
                    min: 20
                    max: 20000
                    default: 1000
                    value: 1000
                    unit: "Hz"
                    bind: "$cutoff"
                }
                Toggle {
                    id: "drive_on"
                    label: "Drive"
                    value: 0
                    bind: "$drive_on"
                }
                Slider {
                    id: "cc_macro"
                    label: "Macro CC74"
                    min: 0
                    max: 127
                    value: 0
                    bind: "cc:74"
                }
                Label {
                    id: "header"
                    text: "Kontakt 8 Komplete UI"
                }
            }
        }
    "#;
    let resources = vec![
        (
            "Resources/komplete_ui/synth_face.kscript".to_owned(),
            kscript_src.as_bytes().to_vec(),
        ),
        (
            "native_ui/nui/main.lua".to_owned(),
            b"return function() return {} end".to_vec(),
        ),
    ];

    let control_ids = face_control_ids(&face);
    let mut session = load_komplete_ui_request(&engine, 0, &control_ids, &resources, &[]).unwrap();
    assert_eq!(session.tree.pages[0].name, "Komplete Synth");
    assert_eq!(session.tree.pages[0].size.width, 720.0);
    session.tree.validate().unwrap();

    // Verify widgets & non-overlapping Row layout
    let cutoff_w = &session.tree.widgets[session.find_widget("cutoff").unwrap().0];
    let drive_w = &session.tree.widgets[session.find_widget("drive_on").unwrap().0];
    assert!(
        drive_w.rect.x >= cutoff_w.rect.x + cutoff_w.rect.width,
        "Row children must not overlap: cutoff={:?}, drive={:?}",
        cutoff_w.rect,
        drive_w.rect
    );
    assert!(cutoff_w.source_id.is_some());

    // 3. Interact with Komplete UI widgets -> drives real Engine KSP callback + live CC74!
    assert!(session.apply_widget_value("cutoff", 4200.0, &mut engine));
    assert_eq!(engine.message(), "kui_cutoff_moved");
    let cutoff_after = &session.tree.widgets[session.find_widget("cutoff").unwrap().0];
    assert_eq!(cutoff_after.value, Some(ui::Value::Real(4200.0)));

    assert!(session.apply_widget_value("cc_macro", 100.0, &mut engine));
    assert_eq!(engine.controller(74), Some(100));

    // 4. Verify disk `.kscript` file loader + `load_native_ui_request`
    let tmp_dir = std::env::temp_dir().join(format!("kontra_w5_kui_{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let disk_path = tmp_dir.join("disk_view.kscript");
    std::fs::write(&disk_path, kscript_src).unwrap();
    let disk_session = load_komplete_ui_file(&disk_path, 0, &control_ids).unwrap();
    assert_eq!(disk_session.tree.pages[0].name, "Komplete Synth");
    let _ = std::fs::remove_file(&disk_path);
    let _ = std::fs::remove_dir(&tmp_dir);

    let native_manifest = load_native_ui_request(&engine, &resources, &[]).unwrap();
    assert_eq!(native_manifest.requested, "nui/main");
    assert!(native_manifest.source.contains("return function"));
}

#[test]
fn k8_midi_tools_chords_and_arp_render_richer_audio() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zone = sine_zone(&mut store, C4_HZ, 60);

    // 1. Baseline: single C4 note with no MIDI tools
    let (mut dry_engine, _) = build_engine(zone.clone(), &store, &[]);
    let mut dry_out = vec![[0.0f32; 2]; 2048];
    dry_engine.process(&mut dry_out, &[note_on(0, 60, 0.8)]);
    let dry_rms = rms(&dry_out);
    assert!(dry_rms > 0.1, "baseline C4 must sound (rms={dry_rms})");

    // 2. Chords Tool: single C4 note -> C Major triad (C4 + E4 + G4)
    let (mut chord_engine, _) = build_engine(zone.clone(), &store, &[]);
    let preset_json = r#"{
        "slots": [
            { "type": "chords", "mode": "triad", "velocity_scale": 0.9, "follow_global_scale": true }
        ]
    }"#;
    let chain = load_tools_preset_json(preset_json).unwrap();
    install_tools_on_engine(&mut chord_engine, chain);

    let mut chord_out = vec![[0.0f32; 2]; 2048];
    chord_engine.process(&mut chord_out, &[note_on(0, 60, 0.8)]);
    let chord_rms = rms(&chord_out);
    let chord_diff = diff_rms(&dry_out, &chord_out);
    assert!(
        chord_diff > 0.1,
        "Chords tool must audibly enrich single C4 note (diff_rms={chord_diff})"
    );
    assert!(
        chord_rms > dry_rms * 1.25,
        "3-note chord RMS ({chord_rms}) must significantly exceed 1-note RMS ({dry_rms})"
    );

    // Releasing C4 must cleanly release all generated chord notes (zero stuck voices)
    let mut tail = vec![[0.0f32; 2]; 2048];
    chord_engine.process(&mut tail, &[note_off(2048, 60)]);
    for _ in 0..8 {
        chord_engine.process(&mut tail, &[]);
    }
    assert!(
        rms(&tail) < 1e-4,
        "Releasing root key must release all generated chord tones cleanly (tail_rms={})",
        rms(&tail)
    );

    // 3. Phrases / Arp Tool: single held C4 produces rhythmic multi-pitch phrase across blocks
    let (mut arp_engine, _) = build_engine(zone, &store, &[]);
    arp_engine.set_tempo(120.0);
    let mut arp = ArpTool::new(ArpDirection::Pattern, 0.25); // 16th note = 6000 samples @ 48kHz/120BPM
    arp.set_phrase_pattern(&[0, 7, 12, 7]);
    let mut arp_chain = ToolsChain::new();
    arp_chain.set_slot(0, MidiToolKind::PhrasesArp(arp));
    install_tools_on_engine(&mut arp_engine, arp_chain);

    // Step 0 (root C4 = 261.63 Hz) in first 4096 frames
    let mut step0 = vec![[0.0f32; 2]; 4096];
    arp_engine.process(&mut step0, &[note_on(0, 60, 0.8)]);
    let f0 = estimate_freq_hz(&step0[512..3500], f64::from(RATE));

    // Advance past 16th-note boundary (6000 samples) -> Step 1 (+7 semitones = G4 ~ 392 Hz)
    let mut bridge = vec![[0.0f32; 2]; 2500];
    arp_engine.process(&mut bridge, &[]);
    let mut step1 = vec![[0.0f32; 2]; 4096];
    arp_engine.process(&mut step1, &[]);
    let f1 = estimate_freq_hz(&step1[512..3500], f64::from(RATE));
    assert!(
        (f0 - C4_HZ).abs() < 4.0,
        "Arp step 0 should be C4 (~261.6 Hz), got {f0:.2} Hz"
    );
    assert!(
        (f1 - 392.0).abs() < 6.0,
        "Arp step 1 (+7st) should be G4 (~392.0 Hz), got {f1:.2} Hz"
    );
}

#[test]
fn k8_leap_nkl_kit_loads_and_renders_distinct_fx_audio() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // Sawtooth wave has rich harmonics so FilterSweep + HalfSpeed + Gate produce strong measurable deltas.
    let zone = saw_zone(&mut store, C4_HZ, 60);

    // 1. Parse JSON, XML, and NI binary container `.nkl` formats
    let nkl_json = br#"{
        "name": "Cyber Breaks",
        "bpm": 128,
        "loops": [
            { "slot": 0, "name": "Main Beat", "key": 48, "target_note": 60, "transpose": 0, "gain": 1.0 },
            { "slot": 1, "name": "Bass Loop", "key": 50, "target_note": 64, "transpose": 0, "gain": 0.9 }
        ],
        "fx": [
            { "key": 49, "type": "filter_sweep", "cutoff_hz": 280.0 },
            { "key": 51, "type": "half_speed" },
            { "key": 54, "type": "gate", "duty": 0.25, "rate_hz": 12.0 }
        ]
    }"#;
    let kit = load_nkl_bytes(nkl_json).unwrap();
    assert_eq!(kit.name, "Cyber Breaks");
    assert_eq!(kit.loops.len(), 2);
    assert_eq!(kit.fx.len(), 3);

    let nkl_xml = br#"<LeapKit name="LoFi Tape" bpm="92">
        <Loop slot="0" name="Drums" key="48" target_note="60" gain="1.0"/>
        <PerfFx key="49" type="stutter" division="0.25"/>
    </LeapKit>"#;
    let xml_kit = load_nkl_bytes(nkl_xml).unwrap();
    assert_eq!(xml_kit.name, "LoFi Tape");
    assert_eq!(xml_kit.loops[0].name, "Drums");

    let mut ni_bin = b"NKL\x00\x01\x00".to_vec();
    ni_bin.extend_from_slice(b"Analog Kit\x00KickLoop\x00SnareLoop\x00");
    let bin_kit = load_nkl_bytes(&ni_bin).unwrap();
    assert_eq!(bin_kit.name, "Analog Kit");
    assert_eq!(bin_kit.loops.len(), 2);

    // 2. Render dry Leap white-key trigger (C3=48 -> mapped target_note 60)
    let (mut dry_engine, _) = build_engine(zone.clone(), &store, &[]);
    install_leap_on_engine(&mut dry_engine, &kit);
    let mut dry_out = vec![[0.0f32; 2]; 4096];
    dry_engine.process(&mut dry_out, &[note_on(0, 48, 0.9)]);
    assert!(rms(&dry_out) > 0.1, "Leap white-key loop slot must sound");

    // 3. Hold black-key FilterSweep FX (C#3=49) + white-key loop (C3=48) -> distinct filtered audio
    let (mut fx_engine, _) = build_engine(zone.clone(), &store, &[]);
    install_leap_on_engine(&mut fx_engine, &kit);
    let mut fx_out = vec![[0.0f32; 2]; 4096];
    fx_engine.process(&mut fx_out, &[note_on(0, 49, 1.0), note_on(0, 48, 0.9)]);
    let fx_diff = diff_rms(&dry_out, &fx_out);
    assert!(
        fx_diff > 0.05,
        "Leap FilterSweep black key must audibly transform audio (diff_rms={fx_diff})"
    );

    // 4. Hold black-key HalfSpeed FX (D#3=51) -> octave down (-12st) pitch shift!
    let (mut half_engine, _) = build_engine(zone, &store, &[]);
    install_leap_on_engine(&mut half_engine, &kit);
    let mut half_out = vec![[0.0f32; 2]; 4096];
    half_engine.process(&mut half_out, &[note_on(0, 51, 1.0), note_on(0, 48, 0.9)]);
    let half_diff = diff_rms(&dry_out, &half_out);
    assert!(
        half_diff > 0.1,
        "Leap HalfSpeed black key must audibly shift pitch (diff_rms={half_diff})"
    );
}

#[test]
fn microtuning_scala_19tet_and_just_intonation_shift_audio_pitch() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zone = sine_zone(&mut store, C4_HZ, 60);

    // 1. Baseline 12-TET render of E4 (MIDI 64 -> 329.63 Hz)
    let (mut ref_engine, _) = build_engine(zone.clone(), &store, &[]);
    let mut out_12tet = vec![[0.0f32; 2]; 4096];
    ref_engine.process(&mut out_12tet, &[note_on(0, 64, 0.9)]);
    let f_12tet = estimate_freq_hz(&out_12tet[256..3800], f64::from(RATE));
    assert!(
        (f_12tet - 329.63).abs() < 1.5,
        "12-TET E4 expected ~329.63 Hz, got {f_12tet:.2} Hz"
    );

    // 2. 19-TET Scala .scl + .kbm anchored at C4 = 261.6256 Hz
    let scl_19tet = "\
! 19-TET
19-tone equal temperament
 19
!
 63.15789
 126.31579
 189.47368
 252.63158
 315.78947
 378.94737
 442.10526
 505.26316
 568.42105
 631.57895
 694.73684
 757.89474
 821.05263
 884.21053
 947.36842
 1010.52632
 1073.68421
 1136.84211
 2/1
";
    let kbm_c4 = "\
! Linear mapping anchored at C4
0
0
127
60
60
261.6255653
19
";
    let (mut tet19_engine, _) = build_engine(zone.clone(), &store, &[]);
    install_scala_on_engine(&mut tet19_engine, scl_19tet, Some(kbm_c4)).unwrap();
    let mut out_19tet = vec![[0.0f32; 2]; 4096];
    tet19_engine.process(&mut out_19tet, &[note_on(0, 64, 0.9)]);
    let f_19tet = estimate_freq_hz(&out_19tet[256..3800], f64::from(RATE));
    let expected_19tet = C4_HZ * 2.0_f64.powf(4.0 / 19.0); // ~302.75 Hz
    let d19 = diff_rms(&out_12tet, &out_19tet);
    assert!(
        d19 > 0.05,
        "19-TET E4 must audibly diverge from 12-TET (diff_rms={d19})"
    );
    assert!(
        (f_19tet - expected_19tet).abs() < 2.0,
        "19-TET E4 expected ~{expected_19tet:.2} Hz, got {f_19tet:.2} Hz"
    );

    // 3. 5-limit Just Intonation .scl + .kbm with unmapped key `x` at C#4 (61)
    let scl_ji = "\
! 5-limit JI
5-limit Just Intonation
 12
!
 16/15
 9/8
 6/5
 5/4
 4/3
 45/32
 3/2
 8/5
 5/3
 9/5
 15/8
 2/1
";
    let kbm_ji = "\
12
0
127
60
60
261.6255653
12
0
x
2
3
4
5
6
7
8
9
10
11
";
    let (mut ji_engine, _) = build_engine(zone.clone(), &store, &[]);
    install_scala_on_engine(&mut ji_engine, scl_ji, Some(kbm_ji)).unwrap();

    // Unmapped C#4 (61) must produce silence
    let mut out_unmapped = vec![[0.0f32; 2]; 1024];
    ji_engine.process(&mut out_unmapped, &[note_on(0, 61, 0.9)]);
    assert_eq!(
        rms(&out_unmapped),
        0.0,
        "Unmapped .kbm `x` key must stay silent"
    );

    // Pure major third E4 (5/4 = 327.03 Hz vs 12-TET 329.63 Hz, -13.69 cents)
    let mut out_ji = vec![[0.0f32; 2]; 4096];
    ji_engine.process(&mut out_ji, &[note_on(1024, 64, 0.9)]);
    let f_ji = estimate_freq_hz(&out_ji[256..3800], f64::from(RATE));
    let expected_ji = C4_HZ * 5.0 / 4.0; // 327.032 Hz
    let d_ji = diff_rms(&out_12tet, &out_ji);
    assert!(
        d_ji > 0.05,
        "Just Intonation E4 must audibly beat/shift vs 12-TET (diff_rms={d_ji})"
    );
    assert!(
        (f_ji - expected_ji).abs() < 1.5,
        "Just Intonation E4 expected ~{expected_ji:.2} Hz, got {f_ji:.2} Hz"
    );

    // 4. Integration with KSP set_global_key / set_global_scale + clear_microtuning
    let ksp_scale = "on init\n set_global_key(2)\n set_global_scale(1)\n end on";
    let (mut scale_engine, _) = build_engine(zone, &store, &[ksp_scale]);
    assert_eq!(scale_engine.global_key(), 2);
    assert_eq!(scale_engine.global_scale(), 1);
    scale_engine.apply_global_scale_just_intonation();
    assert!(scale_engine.microtuning().active);
    // Tonic D4 (62) is 0 cents offset; F#4 (66 = D + M3) is -13.686 cents pure 5/4
    assert!(scale_engine.microtuning().cent_offset(62).abs() < 0.05);
    assert!((scale_engine.microtuning().cent_offset(66) - (-13.686)).abs() < 0.1);

    clear_microtuning_on_engine(&mut scale_engine);
    assert!(!scale_engine.microtuning().active);
    let mut out_cleared = vec![[0.0f32; 2]; 4096];
    scale_engine.process(&mut out_cleared, &[note_on(0, 64, 0.9)]);
    assert!(
        diff_rms(&out_12tet, &out_cleared) < 1e-5,
        "clear_microtuning must restore exact 12-TET pitch"
    );
}
