//! The plugin driven the way a host drives it, without a host: state in,
//! reset, the control tick, audio blocks with notes, state out.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use kontra_host::state::{Saved, SavedPart};
#[cfg(feature = "compat")]
use moose::core::{ExactEvent, ExactEventBody, ExactNoteAddress};
use moose::prelude::*;

use crate::{Dsp, Kontra, KontraParams, Tick};

pub(super) const RATE: f64 = 48_000.0;
pub(super) const BLOCK: usize = 512;
pub(super) fn kontakt_dir() -> Option<PathBuf> {
    std::env::var_os("KONTRA_KONTAKT_DIR").map(PathBuf::from)
}

pub(super) fn uvi_dir() -> Option<PathBuf> {
    std::env::var_os("KONTRA_UVI_DIR").map(PathBuf::from)
}

#[test]
fn plugin_contract() {
    moose_test::assert_valid_info::<crate::PluginShell>();
    moose_test::assert_bus_config_instrument::<crate::PluginShell>();
    moose_test::assert_state_round_trip::<crate::PluginShell>();
    moose_test::assert_empty_state_no_crash::<crate::PluginShell>();
    moose_test::assert_corrupt_state_no_crash::<crate::PluginShell>();
}

/// Preserve the v3 plugin identifiers when changing its display name,
/// and verify Matari Audio branding + edition URL across both `compat` and `matari` builds.
#[test]
fn v3_has_its_own_identity() {
    let info = <crate::PluginShell as moose::core::plugin::PluginRuntime>::info();
    // Core's exporter replaces the manifest. A local feature-only check
    // still compiles against the personal checkout's manifest.
    if info.clap_id == "audio.matari.kontra-core" {
        assert_eq!(info.name, "KONTRA Core");
        assert_eq!(info.vendor, "Matari Audio");
        assert_eq!(info.url, "https://github.com/Matari-Audio/kontra-core");
        assert_eq!(info.vst3_id, "audio.matari.kontra-core");
        assert_eq!(&info.fourcc, b"KntC");
        assert_eq!(crate::NAME, "KONTRA Core");
    } else {
        assert_eq!(info.name, "KONTRA");
        assert_eq!(info.vendor, "DerpcatMusic");
        assert_eq!(info.url, "https://github.com/DerpcatMusic/KONTRA");
        assert_eq!(info.clap_id, "audio.matari.kontra-v3");
        assert_eq!(info.vst3_id, "audio.matari.kontra-v3");
        assert_eq!(&info.fourcc, b"Knt3");
    }
    if cfg!(feature = "compat") {
        assert_eq!(crate::VENDOR, "DerpcatMusic");
        assert_eq!(crate::NAME, "KONTRA");
        assert_eq!(crate::URL, "https://github.com/DerpcatMusic/KONTRA");
    } else {
        assert_eq!(crate::VENDOR, "Matari Audio");
        assert_eq!(crate::NAME, "KONTRA Core");
        assert_eq!(crate::URL, "https://github.com/Matari-Audio/kontra-core");
    }
    if cfg!(feature = "compat") {
        assert_eq!(crate::EDITION, "Compat");
    } else {
        assert_eq!(crate::EDITION, "Matari Audio Open Source");
    }
}

/// Shipped plugin builds (every non-`rt-paranoid` configuration) MUST install
/// `kontra_lua::alloc::Routed` as the crate's real `#[global_allocator]`, so
/// Luau audio callbacks allocate strictly inside per-state TLSF arenas with
/// zero `System.alloc` calls and zero spills.
#[cfg(not(feature = "rt-paranoid"))]
#[test]
fn shipped_plugin_routes_lua_audio_allocations_through_tlsf_arena() {
    use kontra_lua::{alloc, compile};

    // 1. Direct proof that `kontra-plugin`'s real crate `#[global_allocator]` is `Routed`:
    // allocations inside `Claim::audio()` land in the TLSF arena; outside land on System.
    let arena = alloc::Claim::arena();
    arena.reserve(4 << 20);
    let outside = vec![0xAAu8; 256];
    assert!(
        !alloc::is_arena_ptr(outside.as_ptr()),
        "allocations outside a Lua scope must go to the system heap"
    );
    let sys_before = alloc::audio_system_allocs();
    let spills_before = alloc::spills();
    let inside = {
        let _audio = arena.audio();
        let v = vec![0x55u8; 4096];
        assert!(
            alloc::is_arena_ptr(v.as_ptr()),
            "kontra-plugin must route audio-scope allocations through Routed's TLSF arena"
        );
        v
    };
    assert!(alloc::is_arena_ptr(inside.as_ptr()));
    drop(inside);
    assert_eq!(alloc::audio_system_allocs(), sys_before);
    assert_eq!(alloc::spills(), spills_before);

    // 2. End-to-end Luau script execution inside a live `kontra_engine::Engine`:
    // `onNote` allocates tables/strings on the audio thread with 0 system allocs and 0 spills.
    let source = "function onNote(e) local t = {} for i = 1, 64 do t[i] = {i, tostring(i)} end end";
    let compiled = compile(source, &[], &[]).expect("compile Luau script");
    let mut plan = kontra_engine::Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    let store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).expect("store");
    let mut engine = kontra_engine::Engine::new(std::sync::Arc::new(plan), store.client(), 48_000);
    let mut out = vec![[0.0f32; 2]; 64];
    let note_on = kontra_engine::Timed {
        at: kontra_engine::SampleTime(0),
        body: kontra_engine::Event::NoteOn {
            note: kontra_engine::HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id: 1,
                clap: true,
            },
            velocity: 0.8,
            tune: 0.0,
        },
    };
    let sys_before = alloc::audio_system_allocs();
    let spills_before = alloc::spills();
    for _ in 0..32 {
        engine.process(&mut out, &[note_on]);
    }
    assert_eq!(
        alloc::audio_system_allocs(),
        sys_before,
        "Luau audio callbacks in kontra-plugin must perform zero System.alloc calls"
    );
    assert_eq!(
        alloc::spills(),
        spills_before,
        "Luau audio callbacks in kontra-plugin must stay inside their TLSF arena"
    );
}

/// A plugin as a host has it after loading `saved` and activating.
pub(super) fn activate(saved: &str) -> (KontraParams, Dsp) {
    let params = KontraParams::new();
    *params.saved.write().unwrap() = saved.to_owned();
    params.restore();
    let mut dsp = Dsp::default();
    prepare_for_test(&mut dsp, &params, &AudioConfig::new(RATE, BLOCK));
    // The tests read the parts' interfaces, as an open editor does.
    params.shared.shown.store(true, Ordering::Release);
    Tick.run(&params);
    (params, dsp)
}

/// One block with `events`; the first output pair, interleaved.
pub(super) fn block(
    params: &KontraParams,
    dsp: &mut Dsp,
    events: &[moose::prelude::Event],
) -> Vec<f32> {
    let mut list = EventList::with_capacity(16);
    for &e in events {
        list.push(e);
    }
    let mut channels = vec![vec![0.0f32; BLOCK]; 2 * crate::OUTPUTS];
    {
        let mut outs: Vec<&mut [f32]> = channels.iter_mut().map(Vec::as_mut_slice).collect();
        let mut buffer = AudioBuffer::from_slices_checked(&[], &mut outs, BLOCK);
        let transport = TransportInfo::default();
        let mut out_events = EventList::with_capacity(16);
        // A bounce, as the host renders offline: every page read in time.
        let mut cx = ProcessContext::new(&transport, RATE, BLOCK, &mut out_events)
            .with_process_mode(ProcessMode::Offline);
        <Kontra as Plugin>::process(dsp, params, &mut buffer, &list, &mut cx);
    }
    channels[0]
        .iter()
        .zip(&channels[1])
        .flat_map(|(l, r)| [*l, *r])
        .collect()
}

fn note(on: bool, key: u8) -> moose::prelude::Event {
    let body = if on {
        EventBody::NoteOn {
            group: 0,
            channel: 0,
            note: key,
            velocity: 100,
        }
    } else {
        EventBody::NoteOff {
            group: 0,
            channel: 0,
            note: key,
            velocity: 0,
        }
    };
    moose::prelude::Event::new(0, body)
}

/// A second of one held note after a quarter second of quiet, as a player
/// gives a program time to settle; its RMS.
fn play(params: &KontraParams, dsp: &mut Dsp) -> f32 {
    // The control tick runs between blocks, as in a host: it answers the
    // files scripts load after `on init` (a MIDI player's patterns).
    let blocks = |s: f64| (s * RATE) as usize / BLOCK;
    for _ in 0..blocks(0.25) {
        Tick.run(params);
        block(params, dsp, &[]);
    }
    let mut audio = block(params, dsp, &[note(true, 60)]);
    for _ in 0..blocks(1.0) {
        Tick.run(params);
        audio.extend(block(params, dsp, &[]));
    }
    block(params, dsp, &[note(false, 60)]);
    (audio.iter().map(|x| x * x).sum::<f32>() / audio.len() as f32).sqrt()
}

/// A real library's instrument under `KONTRA_KONTAKT_DIR`; a test without it says
/// so and passes, as CI has no libraries.
fn library(path: &str) -> Option<PathBuf> {
    let path = kontakt_dir()?.join(path);
    if !path.exists() {
        eprintln!("skipped: no {}", path.display());
        return None;
    }
    Some(path)
}

/// Lets the commands sent so far reach the audio side and a capture of the
/// scripts' persistent values taken after them come back, as the control
/// tick does between blocks (a capture already on its way is read first).
pub(super) fn settle(params: &KontraParams, dsp: &mut Dsp) {
    for _ in 0..2 {
        Tick.run(params);
        block(params, dsp, &[]);
    }
    Tick.run(params);
}

/// [`settle`], then six seconds of audio: load-time script work runs a
/// share per block, and ANALOG STRINGS' persistence-changed callback (its
/// snapshot recall, after its own waits) takes about three seconds of
/// 512-frame blocks to finish.
fn settle_load(params: &KontraParams, dsp: &mut Dsp) {
    settle(params, dsp);
    for _ in 0..(6.0 * RATE) as usize / BLOCK {
        block(params, dsp, &[]);
    }
    settle(params, dsp);
}

/// Turns part 0's first integer control one step, as the user would; the
/// variable and the value it was turned to.
fn move_control(params: &KontraParams) -> Option<(String, i64)> {
    let mut guard = crate::lock(&params.shared.rack);
    let rack = guard.as_mut()?;
    let script = &rack.parts().first()?.as_ref()?.script;
    let (slot, var, id, script_index) = script.vars.iter().enumerate().find_map(|(slot, v)| {
        let var = v
            .vars
            .iter()
            .find(|x| x.control.is_some() && x.len == 1 && !x.real && !x.text)?;
        Some((slot, var.name.to_string(), var.control?, v.script))
    })?;
    let saved = rack.saved_scripts(0);
    let entry = saved
        .get(script_index)?
        .iter()
        .find(|e| e.split(' ').next() == Some(&*var))?;
    let now: i64 = entry.split(' ').nth(1)?.parse().ok()?;
    let to = if now > 0 { now - 1 } else { now + 1 };
    rack.set_control(0, u8::try_from(slot).ok()?, id, to);
    Some((var, to))
}

/// Loads `path` into part 0 through the state, plays, turns a control,
/// saves, reloads into a fresh plugin, plays again and saves again.
fn recall(path: PathBuf) -> Result<String, String> {
    let saved = Saved::new(vec![SavedPart {
        part: 0,
        path: path.clone(),
        channel: 0,
        output: 0,
        gain: 0.5,
        pan: 0.25,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    }]);
    let t = std::time::Instant::now();
    let (live, mut live_dsp) = activate(&saved.write());
    let load = t.elapsed();
    let before = play(&live, &mut live_dsp);
    let missing = crate::lock(&live.shared.rack)
        .as_ref()
        .and_then(kontra_host::rack::Rack::stats)
        .map_or(0, |s| s.missing_frames);
    // A host's plain reset at the same rate keeps the part: it plays at once,
    // without a control tick to reload it.
    prepare_for_test(&mut live_dsp, &live, &AudioConfig::new(RATE, BLOCK));
    let after_reset = play(&live, &mut live_dsp);
    settle(&live, &mut live_dsp);
    let moved = move_control(&live);
    settle(&live, &mut live_dsp);
    live.capture();
    let first = live.saved.read().unwrap().clone();
    let (again, mut again_dsp) = activate(&first);
    let after = play(&again, &mut again_dsp);
    settle(&again, &mut again_dsp);
    again.capture();
    let second = again.saved.read().unwrap().clone();
    let mut wrong = Vec::new();
    let mut read = Saved::read(&first);
    // What the scripts did is theirs, not the mix: values, the effect types
    // and responses they loaded after init, the engine parameters their
    // controls set, and the group purges, levels and round robins they set
    // (the re-save checks those).
    let scripts = read.parts.first_mut().map(|p| {
        p.slot_types.clear();
        p.slot_responses.clear();
        p.engine_pars.clear();
        (p.groups_purged, p.group_levels, p.group_cycles) = (None, None, None);
        std::mem::take(&mut p.scripts)
    });
    let values: Vec<String> = scripts.unwrap_or_default().into_iter().flatten().collect();
    if read != saved {
        wrong.push(format!("the mix saved differs from what loaded: {first}"));
    }
    if first != second {
        let (a, b) = (Saved::read(&first), Saved::read(&second));
        let (a, b) = (&a.parts[0].scripts, &b.parts[0].scripts);
        let diff: Vec<_> = (a.iter().flatten())
            .zip(b.iter().flatten())
            .filter(|(x, y)| x != y)
            .take(5)
            .collect();
        // Past the script values, name the part fields that moved.
        let part = |t: &str| {
            serde_json::from_str::<serde_json::Value>(t).ok()?["parts"][0]
                .as_object()
                .cloned()
        };
        let (pa, pb) = (
            part(&first).unwrap_or_default(),
            part(&second).unwrap_or_default(),
        );
        let fields: Vec<_> = (pa.keys().chain(pb.keys()))
            .filter(|k| *k != "scripts" && pa.get(*k) != pb.get(*k))
            .collect();
        let at = (first.bytes().zip(second.bytes()))
            .take_while(|(x, y)| x == y)
            .count();
        let near = |t: &str| {
            t.get(at.saturating_sub(80)..(at + 80).min(t.len()))
                .unwrap_or("")
                .to_owned()
        };
        wrong.push(format!(
            "re-save after reload differs: {diff:?} fields {fields:?} at {at}/{}/{}: {:?} vs {:?}",
            first.len(),
            second.len(),
            near(&first),
            near(&second)
        ));
    }
    if after_reset < before * 0.5 {
        wrong.push(format!(
            "a reset at the same rate lost the part: rms {after_reset}"
        ));
    }
    if missing > 0 {
        wrong.push(format!("the bounce missed {missing} frames"));
    }
    if before < 1e-4 {
        wrong.push(format!("silent: rms {before}"));
    }
    let db = 20.0 * (after / before.max(1e-9)).log10();
    if db.abs() > 1.0 {
        wrong.push(format!("reload plays {db:.2} dB from the live part"));
    }
    let turned = match &moved {
        Some((var, to)) if values.contains(&format!("{var} {to}")) => format!("{var} → {to} kept"),
        Some((var, to)) => format!("{var} → {to} not kept (the script set it back)"),
        None => "no integer control".to_owned(),
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let line = format!(
        "{name}: loaded in {load:.1?}, rms {before:.4} → {after:.4}, {} persistent values, {turned}",
        values.len()
    );
    if wrong.is_empty() {
        Ok(line)
    } else {
        Err(format!("{line}\n  {}", wrong.join("\n  ")))
    }
}

#[test]
fn real_instruments_load_play_save_and_reload() {
    let instruments = [
        "ANALOG STRINGS/Instruments/ANALOG STRINGS.nki",
        "Una Corda Library/Instruments/Una Corda Felt.nki",
        "Conflux 1.1.0 [Native Instruments]/Instruments/Conflux.nki",
    ];
    let mut paths: Vec<PathBuf> = instruments.iter().filter_map(|p| library(p)).collect();
    if let Some(extra) = std::env::var_os("KONTRA_EXTRA_NKI").map(PathBuf::from)
        && extra.exists()
    {
        paths.push(extra);
    }
    let mut failed = Vec::new();
    for path in paths {
        match recall(path) {
            Ok(line) => println!("{line}"),
            Err(e) => {
                println!("::error::real_instruments: {}", e.replace('\n', " // "));
                failed.push(e);
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// One block with `events`; output pairs 0 and 1, each summed to mono.
fn pairs(params: &KontraParams, dsp: &mut Dsp, events: &[moose::prelude::Event]) -> [Vec<f32>; 2] {
    let mut list = EventList::with_capacity(16);
    for &e in events {
        list.push(e);
    }
    let mut channels = vec![vec![0.0f32; BLOCK]; 2 * crate::OUTPUTS];
    {
        let mut outs: Vec<&mut [f32]> = channels.iter_mut().map(Vec::as_mut_slice).collect();
        let mut buffer = AudioBuffer::from_slices_checked(&[], &mut outs, BLOCK);
        let transport = TransportInfo::default();
        let mut out_events = EventList::with_capacity(16);
        let mut cx = ProcessContext::new(&transport, RATE, BLOCK, &mut out_events)
            .with_process_mode(ProcessMode::Offline);
        <Kontra as Plugin>::process(dsp, params, &mut buffer, &list, &mut cx);
    }
    let mono = |n: usize| {
        channels[2 * n]
            .iter()
            .zip(&channels[2 * n + 1])
            .map(|(l, r)| l + r)
            .collect()
    };
    [mono(0), mono(1)]
}

#[test]
fn auto_align_reports_the_latest_part_and_holds_the_other() {
    let (Some(a), Some(b)) = (
        library("ANALOG STRINGS/Instruments/ANALOG STRINGS.nki"),
        library("Una Corda Library/Instruments/Una Corda Felt.nki"),
    ) else {
        return;
    };
    let part = |part: usize, path: PathBuf| SavedPart {
        part,
        path,
        channel: 0,
        output: u8::try_from(part).unwrap(),
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    };
    let saved = Saved::new(vec![part(0, a), part(1, b)]);
    let (params, mut dsp) = activate(&saved.write());
    let onsets = |params: &KontraParams, dsp: &mut Dsp| {
        for _ in 0..(RATE as usize / 4 / BLOCK) {
            pairs(params, dsp, &[]);
        }
        let mut out = [Vec::new(), Vec::new()];
        let mut events = vec![note(true, 60)];
        for _ in 0..(RATE as usize / BLOCK) {
            let [x, y] = pairs(params, dsp, &events);
            events.clear();
            out[0].extend(x);
            out[1].extend(y);
        }
        pairs(params, dsp, &[note(false, 60)]);
        // Long enough for a string release to die away.
        for _ in 0..(8 * RATE as usize / BLOCK) {
            pairs(params, dsp, &[]);
        }
        out.map(|x| kontra_align::onset_ms(&x, RATE, kontra_align::ONSET_DB).unwrap_or(f32::NAN))
    };
    let [a0, b0] = onsets(&params, &mut dsp);
    assert_eq!(<Kontra as Plugin>::latency(&dsp), 0, "latency while off");
    params.align.set_value(true);
    let t = std::time::Instant::now();
    Tick.run(&params);
    let measured = t.elapsed();
    pairs(&params, &mut dsp, &[]);
    let latency = <Kontra as Plugin>::latency(&dsp);
    let ms = latency as f32 * 1000.0 / RATE as f32;
    let [a1, b1] = onsets(&params, &mut dsp);
    println!(
        "off: onsets {a0:.1} / {b0:.1} ms; on: latency {ms:.1} ms, onsets {a1:.1} / {b1:.1} ms; measured in {measured:.1?}"
    );
    assert!(latency > 0, "no latency reported");
    assert!((a1 - b1).abs() < 10.0, "parts not aligned: {a1} vs {b1}");
    assert!(
        (a1.max(b1) - a0.max(b0)).abs() < 10.0,
        "the latest part was held"
    );
    // A reload keeps what was measured: same latency, no measuring.
    params.capture();
    let state = params.saved.read().unwrap().clone();
    let (again, mut again_dsp) = activate(&state);
    again.align.set_value(true);
    let t = std::time::Instant::now();
    Tick.run(&again);
    let remeasured = t.elapsed();
    pairs(&again, &mut again_dsp, &[]);
    assert_eq!(
        <Kontra as Plugin>::latency(&again_dsp),
        latency,
        "reload latency"
    );
    assert!(
        remeasured.as_secs_f32() < 1.0,
        "the reload measured again: {remeasured:?}"
    );
    params.align.set_value(false);
    Tick.run(&params);
    pairs(&params, &mut dsp, &[]);
    assert_eq!(<Kontra as Plugin>::latency(&dsp), 0, "latency after off");
}

#[test]
fn a_library_control_moved_in_the_editor_reaches_its_script_and_shows() {
    let Some(path) = library("Una Corda Library/Instruments/Una Corda Felt.nki") else {
        return;
    };
    let saved = Saved::new(vec![SavedPart {
        part: 0,
        path,
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    }]);
    let (params, mut dsp) = activate(&saved.write());
    settle(&params, &mut dsp);
    // The first shown widget of a persistent integer control, and its value.
    let found = {
        let guard = crate::lock(&params.shared.rack);
        let rack = guard.as_ref().unwrap();
        let part = rack.parts()[0].as_ref().unwrap();
        let view = part.view.as_ref().expect("Una Corda has an interface");
        let vars = &part.script.vars[usize::from(view.slot)];
        let saved = rack.saved_scripts(0);
        view.tree().widgets.iter().enumerate().find_map(|(n, w)| {
            let var = vars
                .vars
                .iter()
                .find(|v| v.control == w.source_id && v.len == 1 && !v.real && !v.text)?;
            let entry = saved
                .get(vars.script)?
                .iter()
                .find(|e| e.split(' ').next() == Some(&*var.name))?;
            let now: i64 = entry.split(' ').nth(1)?.parse().ok()?;
            Some((
                n,
                var.name.to_string(),
                if now > 0 { now - 1 } else { now + 1 },
            ))
        })
    };
    let (widget, var, to) = found.expect("a persistent control with a widget");
    params
        .shared
        .request(crate::Request::Ui(crate::editor::Edit {
            slot: Some(0),
            action: kontra_ui::app::Action::Control {
                part: 0,
                widget,
                value: to as f64,
                cell: None,
                keys: Default::default(),
            },
            seq: 0,
        }));
    settle(&params, &mut dsp);
    settle(&params, &mut dsp);
    params.capture();
    let state = Saved::read(&params.saved.read().unwrap());
    let values: Vec<&String> = state.parts[0].scripts.iter().flatten().collect();
    assert!(
        values.iter().any(|v| **v == format!("{var} {to}")),
        "{var} → {to} did not reach the script"
    );
    // And the editor's tree shows it: read back from the running script.
    let (value, revision) = {
        let guard = crate::lock(&params.shared.rack);
        let view = guard.as_ref().unwrap().parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap();
        (view.tree().widgets[widget].value.clone(), view.revision)
    };
    assert_eq!(
        value,
        Some(kontra_ui_model::Value::Integer(to as i32)),
        "the tree shows {var}"
    );
    assert!(revision > 0, "the view never refreshed");
    println!("widget {widget}: {var} → {to} kept and shown (revision {revision})");
}

#[test]
fn a_preset_picked_in_the_browser_loads_and_plays() {
    if library("Una Corda Library/Instruments/Una Corda Felt.nki").is_none() {
        return;
    }
    let Some(kontakt) = kontakt_dir() else {
        return;
    };
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    params.shared.request(crate::Request::AddRoot(kontakt));
    let t = std::time::Instant::now();
    let found = loop {
        Tick.run(&params);
        let guard = crate::lock(&params.shared.browser);
        let b = guard.as_ref().unwrap();
        if !b.scanning() && !b.catalog.libraries.is_empty() {
            let at = b.catalog.libraries.iter().enumerate().find_map(|(n, l)| {
                let p = l
                    .presets
                    .iter()
                    .position(|p| p.ends_with("Una Corda Felt.nki"))?;
                Some((n, p))
            });
            break (at, b.catalog.libraries.len());
        }
        drop(guard);
        assert!(t.elapsed().as_secs() < 300, "the scan never finished");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let scan = t.elapsed();
    let ((library, preset), libraries) = (found.0.expect("Una Corda in the catalog"), found.1);
    params
        .shared
        .request(crate::Request::Browse(kontra_ui::app::Action::Load {
            library,
            preset,
            into: None,
        }));
    Tick.run(&params);
    let name = crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0]
        .as_ref()
        .map(|p| p.name.clone());
    let recent = crate::lock(&params.shared.browser)
        .as_ref()
        .unwrap()
        .recent();
    let rms = play(&params, &mut dsp);
    println!(
        "scan {scan:.1?}: {libraries} libraries; loaded {name:?}, rms {rms:.4}, recent {recent:?}"
    );
    assert!(name.is_some(), "nothing loaded");
    assert_eq!(recent, [(library, preset)]);
    assert!(rms > 1e-4, "silent: {rms}");
    // The part's arrows step through its library, and wrap.
    let path = |params: &KontraParams| {
        crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0]
            .as_ref()
            .and_then(|p| p.path.clone())
    };
    let browse = |action| {
        params.shared.request(crate::Request::Browse(action));
        Tick.run(&params);
    };
    let (dir, presets, felt) = {
        let b = crate::lock(&params.shared.browser);
        let shown = &b.as_ref().unwrap().catalog.libraries[library];
        let presets = shown.presets.clone();
        let felt = presets[preset].clone();
        (shown.dir.clone(), presets, felt)
    };
    // As Kontakt's instrument header: the arrows step through the
    // instrument and its snapshots (the whole library for one without).
    let after = |at: usize| {
        let family = kontra_ui_model::preset_family(&dir, &presets, Some(at));
        assert!(family.len() > 1);
        let k = family.iter().position(|&n| n == at).unwrap();
        (family[(k + 1) % family.len()], *family.last().unwrap())
    };
    let next = after(preset).0;
    assert!(
        presets[next].to_string_lossy().contains("Felt"),
        "{:?}",
        presets[next]
    );
    browse(kontra_ui::app::Action::Step { part: 0, by: 1 });
    assert_eq!(path(&params), Some(presets[next].clone()));
    // The header names the preset by its path, whatever its instrument's
    // own name (a snapshot recalled in place keeps the load).
    let shown = format!("{:?}", *params.shared.view.load());
    let want = format!("preset: Some({next})");
    assert!(shown.contains(&want), "the header's preset: {shown:.300}");
    browse(kontra_ui::app::Action::Step { part: 0, by: -1 });
    assert_eq!(path(&params), Some(felt.clone()), "back");
    browse(kontra_ui::app::Action::Switch { part: 0, preset: 0 });
    browse(kontra_ui::app::Action::Step { part: 0, by: -1 });
    assert_eq!(
        path(&params),
        Some(presets[after(0).1].clone()),
        "wraps below the first"
    );
    browse(kontra_ui::app::Action::Switch { part: 0, preset });
    let back = path(&params).unwrap();
    assert!(back.ends_with("Una Corda Felt.nki"), "{back:?}");
    // A snapshot the library ships is in the same list: picked, it applies
    // (the header names it, its values differ from the instrument's), and
    // the arrows step on from it through that list.
    let scripts = |params: &KontraParams| {
        crate::lock(&params.shared.rack)
            .as_ref()
            .unwrap()
            .saved_scripts(0)
    };
    let base = scripts(&params);
    let snap = (presets.iter())
        .position(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nksn"))
        })
        .expect("Una Corda ships snapshots");
    browse(kontra_ui::app::Action::Switch {
        part: 0,
        preset: snap,
    });
    assert_eq!(path(&params), Some(presets[snap].clone()));
    let shown = format!("{:?}", *params.shared.view.load());
    assert!(
        shown.contains(&format!("preset: Some({snap})")),
        "{shown:.300}"
    );
    assert_ne!(scripts(&params), base, "the snapshot changed nothing");
    browse(kontra_ui::app::Action::Step { part: 0, by: 1 });
    assert_eq!(path(&params), Some(presets[after(snap).0].clone()));
    browse(kontra_ui::app::Action::Switch { part: 0, preset });
    users_own_preset(&params, library, preset);
    // With the settings on, a second part takes its own channel and output.
    // An instrument double-clicked adds a part even with part 0 focused.
    browse(kontra_ui::app::Action::NewParts {
        next_channel: true,
        own_output: true,
    });
    browse(kontra_ui::app::Action::Load {
        library,
        preset,
        into: Some(0),
    });
    let mix = crate::lock(&params.shared.rack).as_ref().unwrap().parts()[1]
        .as_ref()
        .map(|p| (p.mix.channel, p.mix.output));
    assert_eq!(mix, Some((1, 1)));
}

/// ANALOG STRINGS' own arrows load an in-script preset and show its name
/// (`002. Blown Fuse`, then back to `NEO 99. Oscillating Current`, its own
/// list's order); the header follows each by name to the factory snapshot
/// of that name, unchanged.
#[test]
fn the_header_follows_an_instruments_own_preset_arrows_by_name() {
    let Some(analog) = library("ANALOG STRINGS/Instruments/ANALOG STRINGS.nki") else {
        return;
    };
    let Some(kontakt) = kontakt_dir() else {
        return;
    };
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    params.shared.request(crate::Request::AddRoot(kontakt));
    let t = std::time::Instant::now();
    while crate::lock(&params.shared.browser)
        .as_ref()
        .is_none_or(|b| b.scanning())
    {
        Tick.run(&params);
        assert!(t.elapsed().as_secs() < 300, "the scan never finished");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    params.shared.request(crate::Request::Load {
        part: Some(0),
        path: analog,
    });
    let settle = |dsp: &mut Dsp| {
        for _ in 0..60 {
            Tick.run(&params);
            block(&params, dsp, &[]);
        }
    };
    settle(&mut dsp);
    let part = |params: &KontraParams| {
        let rack = crate::lock(&params.shared.rack);
        let p = rack.as_ref().unwrap().parts()[0].as_ref().unwrap();
        (p.path.clone().unwrap(), p.modified)
    };
    // Each arrow pressed once, as a click sets a button that is off.
    for (arrow, want) in [
        ("$header__next_preset", "Blown Fuse.nksn"),
        ("$header__prev_preset", "Oscillating Current.nksn"),
    ] {
        {
            let mut rack = crate::lock(&params.shared.rack);
            let rack = rack.as_mut().unwrap();
            let p = rack.parts()[0].as_ref().unwrap();
            let tree = p.view.as_ref().unwrap().tree();
            let at = (tree.widgets.iter()).position(|w| w.name == arrow);
            rack.control(
                0,
                at.expect("ANALOG's arrow"),
                None,
                1.0,
                Default::default(),
            );
        }
        settle(&mut dsp);
        let (now, modified) = part(&params);
        println!("{arrow}: {} modified {modified}", now.display());
        assert!(
            now.ends_with(want) && !modified,
            "the header did not follow: {now:?}"
        );
    }
}

/// A folder of this test alone, removed when dropped (also when an
/// assertion fails).
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self(std::env::temp_dir().join(format!("kontra-{name}-{}-{n}", std::process::id())))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// UVI's side of the player's own preset (VWinds Clarinet A): two knobs
/// and a menu moved, saved from the header, and a project reload plays it
/// with the panel values it saved.
#[test]
fn a_uvi_preset_saved_in_the_header_reopens_with_its_panel() {
    use kontra_ui::app::{Action, PresetEdit};
    let Some(root) = uvi_dir().map(|d| d.join("VWinds - Clarinets")) else {
        // silent-skip-ok: optional local VWinds UVI library via env var, absent on CI
        eprintln!("skipped: KONTRA_UVI_DIR unset");
        return;
    };
    if !root.exists() {
        // silent-skip-ok: needs the local VWinds UVI library, absent on CI
        eprintln!("skipped: no {}", root.display());
        return;
    }
    let scratch = Scratch::new("uvi-presets");
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    params.shared.request(crate::Request::AddRoot(root));
    let t = std::time::Instant::now();
    let (library, preset) = loop {
        Tick.run(&params);
        let guard = crate::lock(&params.shared.browser);
        let b = guard.as_ref().unwrap();
        let found = b.catalog.libraries.iter().enumerate().find_map(|(n, l)| {
            let p = l
                .presets
                .iter()
                .position(|p| p.ends_with("Clarinet A.uvip"))?;
            Some((n, p))
        });
        if let Some(found) = found.filter(|_| !b.scanning()) {
            break found;
        }
        drop(guard);
        assert!(
            t.elapsed().as_secs() < 300,
            "the scan never found Clarinet A"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    crate::lock(&params.shared.browser)
        .as_mut()
        .unwrap()
        .set_user(scratch.0.clone());
    let browse = |action| {
        params.shared.request(crate::Request::Browse(action));
        Tick.run(&params);
    };
    browse(Action::Load {
        library,
        preset,
        into: None,
    });
    settle(&params, &mut dsp);
    let moved = move_panel(&params);
    settle(&params, &mut dsp);
    settle(&params, &mut dsp);
    let now = crate::lock(&params.shared.rack)
        .as_ref()
        .unwrap()
        .saved_scripts(0)
        .concat();
    for (name, to) in &moved {
        let entry = now
            .iter()
            .find(|e| e.split_once('=').is_some_and(|(n, _)| n == name));
        let value = entry.and_then(|e| e.split_once('=')?.1.parse::<f64>().ok());
        assert!(
            value.is_some_and(|v| (v - to).abs() < 1e-3),
            "{name} → {to}: {entry:?}"
        );
    }
    browse(Action::Preset {
        part: 0,
        edit: PresetEdit::Save("Mine".into()),
    });
    let playing = |params: &KontraParams| {
        let rack = crate::lock(&params.shared.rack);
        let rack = rack.as_ref().unwrap();
        let p = rack.parts()[0].as_ref().unwrap();
        (p.path.clone().unwrap(), p.modified, rack.saved_scripts(0))
    };
    let (mine, modified, values) = playing(&params);
    assert!(mine.ends_with("Mine.kontra") && !modified, "{mine:?}");
    assert!(
        values.concat().iter().any(|e| e.contains('=')),
        "no panel values: {values:?}"
    );
    params.capture();
    let state = params.saved.read().unwrap().clone();
    let (again, mut again_dsp) = activate(&state);
    settle(&again, &mut again_dsp);
    assert_eq!(playing(&again), (mine, false, values));
}

/// Moves part 0's first two persistent knobs a quarter of their range and
/// its first persistent menu to its third item, by the Lua widget's name;
/// each name and the value it was set to.
fn move_panel(params: &KontraParams) -> Vec<(String, f64)> {
    use kontra_ui_model::Kind;
    let (moves, saved) = {
        let guard = crate::lock(&params.shared.rack);
        let rack = guard.as_ref().unwrap();
        let view = (rack.parts()[0].as_ref().unwrap().view.as_ref()).expect("a panel");
        let saved = rack.saved_scripts(0).concat();
        let listed =
            |name: &str| (saved.iter()).any(|e| e.split_once('=').is_some_and(|(n, _)| n == name));
        let mut knobs = Vec::new();
        let mut menu = None;
        let widgets = view.tree().widgets.iter().enumerate();
        for (n, w) in widgets.filter(|(_, w)| !w.name.is_empty() && listed(&w.name)) {
            match &w.kind {
                Kind::Knob { range, .. } if knobs.len() < 2 && range.max > range.min => {
                    let to = range.min + (range.max - range.min) * 0.25;
                    knobs.push((n, w.name.clone(), to));
                }
                Kind::Menu { items } if menu.is_none() && items.len() > 2 => {
                    menu = Some((n, w.name.clone(), 3.0));
                }
                _ => {}
            }
        }
        (knobs.into_iter().chain(menu).collect::<Vec<_>>(), saved)
    };
    assert_eq!(moves.len(), 3, "two knobs and a menu among {saved:?}");
    for (widget, _, value) in &moves {
        params
            .shared
            .request(crate::Request::Ui(crate::editor::Edit {
                slot: Some(0),
                action: kontra_ui::app::Action::Control {
                    part: 0,
                    widget: *widget,
                    value: *value,
                    cell: None,
                    keys: Default::default(),
                },
                seq: 0,
            }));
    }
    moves
        .into_iter()
        .map(|(_, name, value)| (name, value))
        .collect()
}

/// The player's own preset of the part playing `preset`: saved into the
/// presets folder, listed under its library and named by the header,
/// picked back with the values it saved, renamed, then deleted.
fn users_own_preset(params: &KontraParams, library: usize, preset: usize) {
    use kontra_ui::app::{Action, PresetEdit};
    let scratch = Scratch::new("user-presets");
    let folder = scratch.0.clone();
    crate::lock(&params.shared.browser)
        .as_mut()
        .unwrap()
        .set_user(folder.clone());
    let browse = |action| {
        params.shared.request(crate::Request::Browse(action));
        Tick.run(params);
    };
    let playing = || {
        let rack = crate::lock(&params.shared.rack);
        let rack = rack.as_ref().unwrap();
        let p = rack.parts()[0].as_ref().unwrap();
        (p.path.clone().unwrap(), p.modified, rack.saved_scripts(0))
    };
    let listed = |path: &std::path::Path| {
        let b = crate::lock(&params.shared.browser);
        let presets = &b.as_ref().unwrap().catalog.libraries[library].presets;
        presets.iter().position(|p| p == path)
    };
    browse(Action::Preset {
        part: 0,
        edit: PresetEdit::Save("Mine".into()),
    });
    let (mine, modified, values) = playing();
    assert!(
        mine.starts_with(&folder) && mine.ends_with("Mine.kontra"),
        "{mine:?}"
    );
    assert!(!modified);
    let at = listed(&mine).expect("listed with its library");
    let shown = format!("{:?}", *params.shared.view.load());
    assert!(
        shown.contains(&format!("preset: Some({at})")),
        "{shown:.300}"
    );
    // Picked again from another preset: the values it saved, exactly.
    browse(Action::Switch { part: 0, preset });
    browse(Action::Switch {
        part: 0,
        preset: at,
    });
    assert_eq!(playing(), (mine.clone(), false, values.clone()));
    // Double-clicked in the browser with part 0 focused: a preset recalls
    // into that part, never into a new one.
    browse(Action::Switch { part: 0, preset });
    browse(Action::Load {
        library,
        preset: at,
        into: Some(0),
    });
    assert_eq!(playing(), (mine.clone(), false, values.clone()));
    let rack = crate::lock(&params.shared.rack);
    assert!(rack.as_ref().unwrap().parts()[1].is_none(), "no new part");
    drop(rack);
    // A project reload plays the same preset with the same values.
    params.capture();
    let state = params.saved.read().unwrap().clone();
    let (again, _again_dsp) = activate(&state);
    Tick.run(&again);
    let reloaded = {
        let rack = crate::lock(&again.shared.rack);
        let rack = rack.as_ref().unwrap();
        let p = rack.parts()[0].as_ref().unwrap();
        (p.path.clone().unwrap(), p.modified, rack.saved_scripts(0))
    };
    assert_eq!(reloaded, (mine.clone(), false, values));
    browse(Action::Preset {
        part: 0,
        edit: PresetEdit::Rename("Yours".into()),
    });
    let (yours, ..) = playing();
    assert!(yours.ends_with("Yours.kontra") && !mine.exists() && listed(&yours).is_some());
    // A project saved now does not need the preset's file to reopen.
    let (_, _, kept) = playing();
    params.capture();
    let project = params.saved.read().unwrap().clone();
    // Deleted: the part plays on, as its base instrument, changed.
    browse(Action::Preset {
        part: 0,
        edit: PresetEdit::Delete,
    });
    let (base, modified, _) = playing();
    assert!(base.ends_with("Una Corda Felt.nki") && modified, "{base:?}");
    assert!(!yours.exists() && listed(&yours).is_none());
    let (reopened, _reopened_dsp) = activate(&project);
    Tick.run(&reopened);
    let rack = crate::lock(&reopened.shared.rack);
    let rack = rack.as_ref().unwrap();
    let p = rack.parts()[0].as_ref().expect("the part reopens");
    let base = p.path.clone().unwrap();
    assert!(
        base.ends_with("Una Corda Felt.nki") && p.modified,
        "{base:?}"
    );
    assert_eq!(rack.saved_scripts(0), kept, "with the project's values");
}

/// Sets Shreddage's console control `name` to `value`, as its UI would,
/// and lets the scripts and the effects they load settle.
#[cfg(feature = "compat")]
fn console(params: &KontraParams, dsp: &mut Dsp, name: &str, value: i64) {
    {
        let mut guard = crate::lock(&params.shared.rack);
        let rack = guard.as_mut().unwrap();
        let part = rack.parts()[0].as_ref().unwrap();
        let (slot, id) = (part.faces.iter().enumerate())
            .find_map(|(slot, f)| Some((slot, f.as_ref()?.control_id(name)?)))
            .unwrap_or_else(|| panic!("no control {name}"));
        rack.set_control(0, u8::try_from(slot).unwrap(), id, value);
    }
    for _ in 0..40 {
        Tick.run(params);
        block(params, dsp, &[]);
    }
}

/// Shreddage with its second channel's first FX slot (slot index 8, `Bus(1)`
/// slot 0) set to EQ3BAND from its own console menu, the slot shown, and
/// that band's gain cut fully (a boost clips); the plugin. The first
/// channel (Neck) is saved at volume 0 (`%_channel_data` 1 1 0 …), so an
/// EQ there is silent in Kontakt too.
#[cfg(feature = "compat")]
fn shreddage_eq() -> Option<(KontraParams, Dsp, f32)> {
    let path = std::env::var_os("KONTRA_SHREDDAGE_NKI")
        .map(PathBuf::from)
        .filter(|p| p.exists())?;
    let saved = Saved::new(vec![SavedPart {
        part: 0,
        path,
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    }]);
    let (params, mut dsp) = activate(&saved.write());
    settle(&params, &mut dsp);
    let dry = band(&params, &mut dsp);
    // The menu's items hold unit ids; 1 is EQ3BAND (`%fx_unit_engine_par`).
    console(&params, &mut dsp, "$_ChannelFxSlotType8", 1);
    console(&params, &mut dsp, "$_ChannelFxSlotSelect8", 1);
    // Edit pane control 5 is the EQ's second band gain (1.45 kHz).
    console(&params, &mut dsp, "$EditPaneSlider5", 0);
    Some((params, dsp, dry))
}

/// Part 0's effect types loaded after init, as `[(rack, slot, type)]`.
/// The effect types part 0's scripts loaded after `on init`, as (rack,
/// slot, Kontakt type id, subtype).
#[cfg(feature = "compat")]
fn slot_types(params: &KontraParams) -> String {
    let guard = crate::lock(&params.shared.rack);
    let part = guard.as_ref().and_then(|r| r.parts()[0].as_ref());
    let loaded = part.map(|p| {
        let types = p.plan.as_ref().map(|plan| &plan.slot_shapes.types);
        (p.slot_types.iter())
            .map(|&(at, slot, ty)| {
                let ty = types.and_then(|t| t.get(usize::from(ty)));
                (at, slot, ty.map(|t| (t.id, t.subtype)))
            })
            .collect::<Vec<_>>()
    });
    format!("{loaded:?}")
}

#[cfg(feature = "compat")]
#[test]
fn shreddage_loads_an_eq_from_its_console_and_a_reload_keeps_it() {
    let Some((live, mut live_dsp, _)) = shreddage_eq() else {
        return;
    };
    // EQ3BAND is the EQ subtype 24.
    let eq = "Some([(Bus(1), 0, Some((24, true)))])";
    assert_eq!(slot_types(&live), eq, "the console's menu loads EQ3BAND");
    settle(&live, &mut live_dsp);
    live.capture();
    let first = live.saved.read().unwrap().clone();
    let (again, mut again_dsp) = activate(&first);
    settle(&again, &mut again_dsp);
    assert_eq!(
        slot_types(&again),
        eq,
        "a reload puts it back before on init"
    );
    again.capture();
    let second = again.saved.read().unwrap().clone();
    let units = |json: &str| {
        let s = Saved::read(json);
        (s.parts[0].scripts.iter().flatten())
            .find(|e| e.starts_with("%_rack_unit_id "))
            .cloned()
    };
    // Channel 1's first slot (index 8) holds unit 1, EQ3BAND.
    let unit = |u: &String| u.split(' ').nth(9) == Some("1");
    assert!(units(&first).is_some_and(|u| unit(&u)));
    assert_eq!(
        units(&first),
        units(&second),
        "the console's own record comes back"
    );
    assert_eq!(first, second, "re-save after reload is identical");
}

/// A user preset carries the effect types its scripts loaded after init:
/// picked into a fresh part, the EQ is back in its slot.
#[cfg(feature = "compat")]
#[test]
fn a_user_preset_keeps_an_effect_its_script_loaded() {
    let Some((live, mut live_dsp, _)) = shreddage_eq() else {
        return;
    };
    settle(&live, &mut live_dsp);
    let folder = Scratch::new("user-fx");
    let mut rack = crate::lock(&live.shared.rack);
    let create = kontra_host::presets::Overwrite::Create;
    let path = rack
        .as_mut()
        .unwrap()
        .save_preset(0, &folder.0, "Shreddage", "EQ", create);
    drop(rack);
    let path = path.unwrap();
    let user = kontra_host::presets::read(&path).expect("saved");
    assert_eq!(user.slot_types.len(), 1, "{user:?}");
    let (fresh, mut fresh_dsp) = activate(&Saved::new(Vec::new()).write());
    let loaded = crate::lock(&fresh.shared.rack)
        .as_mut()
        .unwrap()
        .load(0, &path);
    assert!(loaded.is_ok(), "{loaded:?}");
    settle(&fresh, &mut fresh_dsp);
    assert_eq!(slot_types(&fresh), slot_types(&live));
}

#[cfg(feature = "compat")]
#[test]
fn shreddage_eq_band_gain_is_audible_and_survives_reload() {
    let Some((live, mut live_dsp, dry)) = shreddage_eq() else {
        return;
    };
    let wet = band(&live, &mut live_dsp);
    // C4 here −1.8 dB (C3 in the render example −3.1); the round robins
    // move it ±0.04 dB.
    assert!(
        dry - wet > 1.0,
        "band 2 fully cut moved {:.2} dB",
        wet - dry
    );
    live.capture();
    let (again, mut again_dsp) = activate(&live.saved.read().unwrap());
    settle(&again, &mut again_dsp);
    let reloaded = band(&again, &mut again_dsp);
    assert!(
        (reloaded - wet).abs() < 0.5,
        "{wet:.2} dB live, {reloaded:.2} reloaded"
    );
}

/// Six notes of C4 (past Shreddage's round robins): the energy between
/// about 1 and 2 kHz against all of it, in dB. A round robin moves it a
/// little; an EQ band there at full boost or cut moves it a lot.
#[cfg(feature = "compat")]
fn band(params: &KontraParams, dsp: &mut Dsp) -> f32 {
    let blocks = |s: f64| (s * RATE) as usize / BLOCK;
    let k = |hz: f64| 1.0 - (-2.0 * std::f64::consts::PI * hz / RATE).exp();
    let (k1, k2) = (k(1000.0), k(2000.0));
    let (mut band, mut all, mut y1, mut y2) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for _ in 0..6 {
        let mut audio = block(params, dsp, &[note(true, 60)]);
        for _ in 0..blocks(0.75) {
            audio.extend(block(params, dsp, &[]));
        }
        block(params, dsp, &[note(false, 60)]);
        for _ in 0..blocks(0.5) {
            block(params, dsp, &[]);
        }
        for x in audio.chunks(2).map(|f| f64::from(f[0] + f[1])) {
            y1 += k1 * (x - y1);
            y2 += k2 * (x - y2);
            band += (y2 - y1) * (y2 - y1);
            all += x * x;
        }
    }
    (10.0 * (band / all.max(1e-12)).log10()) as f32
}

/// HOW-TO-TRY-V3's first run, headless: v2's folders and a UVI folder the
/// player adds are scanned, and a preset of each library loads, plays,
/// saves and reloads.
#[test]
#[ignore = "about 80 s in debug: run with --ignored before offering a build"]
fn a_first_run_lists_v2s_libraries_and_their_presets_play_and_recall() {
    let Some(uvi) = uvi_dir() else {
        eprintln!("skipped: KONTRA_UVI_DIR unset");
        return;
    };
    let v2 = dirs::config_dir().map(|c| c.join("kontra").join("settings.json"));
    let Some(v2) = v2.filter(|p| p.exists() && uvi.exists()) else {
        eprintln!("skipped: no v2 settings or no {}", uvi.display());
        return;
    };
    let dir = std::env::temp_dir().join(format!("kontra-first-run-{}", std::process::id()));
    // A run that died left its prefs: a first run starts without them.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("kontra")).unwrap();
    std::fs::copy(&v2, dir.join("kontra").join("settings.json")).unwrap();
    let mut browser = kontra_host::browser::Browser::open(Some(&dir), Some(&dir));
    browser.add_root(uvi);
    let t = std::time::Instant::now();
    while browser.scanning() && t.elapsed().as_secs() < 300 {
        browser.poll();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    println!("scanned in {:.1?}", t.elapsed());
    let mut failed = Vec::new();
    for name in ["Una Corda", "ANALOG STRINGS", "Augmented Orchestra"] {
        let libraries = &browser.catalog.libraries;
        let Some(n) = libraries.iter().position(|l| l.name.contains(name)) else {
            failed.push(format!("{name}: not listed"));
            continue;
        };
        println!("{name}: {} presets", libraries[n].presets.len());
        match browser.preset(n, 0).map(recall) {
            Some(Ok(line)) => println!("{line}"),
            Some(Err(e)) => failed.push(e),
            None => failed.push(format!("{name}: no presets")),
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn a_librarys_cover_reads_from_its_resource_container() {
    let Some(nicnt) = library("Una Corda Library/Una Corda.nicnt") else {
        return;
    };
    // A second container adds nothing: the first reads the whole library's.
    let loose = nicnt.with_file_name("cover.png");
    let keys = crate::editor::art(&[nicnt.clone(), nicnt.with_extension("nkr"), loose.clone()]);
    assert_eq!(keys.len(), 3, "{keys:?}");
    assert_eq!(keys.last(), Some(&loose.to_string_lossy().into_owned()));
    let keys = &keys[..2];
    for key in keys {
        let png = crate::editor::cover(key);
        assert!(png.is_some_and(|b| b.starts_with(b"\x89PNG")), "no {key:?}");
    }
}

/// A host that hands back the state it saved (Bitwig: at creation, then
/// again as it activates) loads the instrument once, not again.
#[test]
fn the_same_state_restored_again_loads_nothing_twice() {
    let Some(path) = library("Una Corda Library/Instruments/Una Corda Felt.nki") else {
        return;
    };
    let saved = Saved::new(vec![SavedPart {
        part: 0,
        path,
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    }]);
    let (params, mut dsp) = activate(&saved.write());
    settle(&params, &mut dsp);
    let load = |params: &KontraParams| {
        let rack = crate::lock(&params.shared.rack);
        let part = rack
            .as_ref()
            .and_then(|r| r.parts().first()?.as_ref().map(|p| p.script.generation()));
        part.expect("Una Corda loaded")
    };
    let first = load(&params);
    params.capture();
    for _ in 0..2 {
        params.restore();
        settle(&params, &mut dsp);
        assert_eq!(load(&params), first, "the same state loaded the part again");
    }
}

#[test]
fn reopened_editor_waits_for_a_fresh_snapshot_even_when_the_rack_is_unchanged() {
    let (params, mut dsp) = activate("");
    settle(&params, &mut dsp);
    params.shared.shown.store(false, Ordering::Release);
    params.shared.dirty.store(false, Ordering::Release);

    // Reopening must not need the rack lock; a background load can hold it.
    {
        let _rack = crate::lock(&params.shared.rack);
        params.shared.open_editor();
        assert!(!params.shared.view.is_ready());
    }

    Tick.run(&params);
    assert!(params.shared.view.is_ready());
    assert!(
        params.shared.dirty.load(Ordering::Acquire),
        "a fresh snapshot must draw even if the rack did not change"
    );
}

/// An idle rack asks the editor for no frames: a tick that changes nothing
/// it shows leaves it clean, and one that does marks it.
#[test]
fn an_idle_tick_draws_no_frame() {
    let (params, mut dsp) = activate("");
    // The browser's opening scan lands on a tick of its own, however late
    // a loaded machine finishes it: wait it out before timing idle ticks.
    let t = std::time::Instant::now();
    while params.shared.scanning.load(Ordering::Acquire) && t.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(5));
        Tick.run(&params);
    }
    settle(&params, &mut dsp);
    params.shared.dirty.store(false, Ordering::Release);
    for _ in 0..3 {
        Tick.run(&params);
        block(&params, &mut dsp, &[]);
    }
    assert!(
        !params.shared.dirty.load(Ordering::Acquire),
        "an idle tick asked for a frame"
    );
    params.shared.request(crate::Request::Load {
        part: None,
        path: PathBuf::from("/no/such.nki"),
    });
    Tick.run(&params);
    assert!(
        params.shared.dirty.load(Ordering::Acquire),
        "a report drew nothing"
    );
    // A request that changes nothing the editor's copy watches (here a
    // star on no library) still draws: a script's answer to a click may not.
    params.shared.dirty.store(false, Ordering::Release);
    params
        .shared
        .request(crate::Request::Browse(kontra_ui::app::Action::Star(
            0, true,
        )));
    Tick.run(&params);
    assert!(
        params.shared.dirty.load(Ordering::Acquire),
        "a request drew nothing"
    );
}

/// A UVI program's own page: a knob moved in the editor runs the script's
/// `changed`, the note plays louder or softer, and a reload keeps it.
fn uvi_knob_moves_the_sound_and_survives_reload(program: &str, knob: &str, to: f64) {
    let Some(path) = uvi_dir().map(|d| d.join(program)) else {
        eprintln!("skipped: KONTRA_UVI_DIR unset");
        return;
    };
    // The program is a member of its bank, a file.
    if !path.ancestors().any(Path::is_file) {
        eprintln!("skipped: no {}", path.display());
        return;
    }
    let part = |path: PathBuf| SavedPart {
        part: 0,
        path,
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    };
    let (params, mut dsp) = activate(&Saved::new(vec![part(path)]).write());
    settle(&params, &mut dsp);
    let before = play(&params, &mut dsp);
    let shown = |params: &KontraParams| {
        let guard = crate::lock(&params.shared.rack);
        let part = guard.as_ref()?.parts()[0].as_ref()?;
        let tree = part.view.as_ref()?.tree();
        let n = tree.widgets.iter().position(|w| w.name == knob)?;
        Some((n, tree.widgets[n].value.clone()))
    };
    let (widget, _) = shown(&params).unwrap_or_else(|| panic!("{program}: no {knob}"));
    params
        .shared
        .request(crate::Request::Ui(crate::editor::Edit {
            slot: Some(0),
            action: kontra_ui::app::Action::Control {
                part: 0,
                widget,
                value: to,
                cell: None,
                keys: Default::default(),
            },
            seq: 0,
        }));
    settle(&params, &mut dsp);
    settle(&params, &mut dsp);
    let after = play(&params, &mut dsp);
    let db = |a: f32, b: f32| 20. * (b / a.max(1e-9)).log10();
    assert!(
        db(before, after).abs() > 1.,
        "{knob} → {to} moved {:.2} dB",
        db(before, after)
    );
    assert_eq!(
        shown(&params).and_then(|s| s.1),
        Some(kontra_ui_model::Value::Real(to))
    );
    params.capture();
    let saved = params.saved.read().unwrap().clone();
    let entry = format!("{knob}={to}");
    let state = Saved::read(&saved);
    assert!(
        state.parts[0].scripts.iter().flatten().any(|v| *v == entry),
        "{entry} was not saved"
    );
    let (again, mut again_dsp) = activate(&saved);
    settle(&again, &mut again_dsp);
    assert_eq!(
        shown(&again).and_then(|s| s.1),
        Some(kontra_ui_model::Value::Real(to))
    );
    // The live note was the program's second: round robins move on per note.
    play(&again, &mut again_dsp);
    let reloaded = play(&again, &mut again_dsp);
    assert!(
        db(after, reloaded).abs() < 0.5,
        "{after:.4} live, {reloaded:.4} reloaded"
    );
    println!(
        "{knob} → {to}: {:+.2} dB, kept on reload ({:+.2} dB)",
        db(before, after),
        db(after, reloaded)
    );
}

#[test]
fn a_vwinds_knob_moved_on_its_page_changes_the_sound_and_survives_reload() {
    uvi_knob_moves_the_sound_and_survives_reload(
        "VWinds - Clarinets/VWinds-BbClarinet.ufs/Presets/Bb Clarinet.uvip",
        "Air",
        127.,
    );
}

#[test]
#[ignore = "Augmented Orchestra takes about a minute to load in debug"]
fn an_augmented_orchestra_knob_moved_on_its_page_changes_the_sound_and_survives_reload() {
    let program = std::env::var("KONTRA_UVI_TEST_PROGRAM").unwrap_or_else(|_| {
        "Augmented Orchestra/Augmented Orchestra.ufs/Presets/00 Orchestra/01 Strings/V Strings Bartok.uvip".to_owned()
    });
    uvi_knob_moves_the_sound_and_survives_reload(&program, "PartVolume_0", 0.25);
}

#[test]
fn a_host_save_waits_out_a_tick_but_not_a_load() {
    let (params, _dsp) = activate(&Saved::new(Vec::new()).write());
    *params.saved.write().unwrap() = "before the load".into();
    // A tick loading a program holds the rack for seconds.
    let held = crate::lock(&params.shared.rack);
    params.shared.gate.set_holding(true);
    let t = std::time::Instant::now();
    params.capture();
    assert!(t.elapsed() < Duration::from_millis(50), "{:?}", t.elapsed());
    assert_eq!(*params.saved.read().unwrap(), "before the load");
    // Any other tick is short: the save waits for it and writes the rack.
    params.shared.gate.set_holding(false);
    std::thread::scope(|s| {
        s.spawn(|| params.capture());
        std::thread::sleep(Duration::from_millis(20));
        drop(held);
    });
    let saved = params.saved.read().unwrap().clone();
    assert!(saved.contains("parts"), "the save wrote no rack: {saved}");
}

/// A load asked for shows as loading until the tick carries it out, even
/// one that fails.
#[test]
fn a_load_shows_until_the_tick_is_done_with_it() {
    let (params, _dsp) = activate("");
    assert!(!params.shared.loading());
    params
        .shared
        .request(crate::Request::Browse(kontra_ui::app::Action::Replace {
            part: 0,
            library: 0,
            preset: 0,
        }));
    assert!(params.shared.loading(), "a replace asked for shows nothing");
    Tick.run(&params);
    assert!(!params.shared.loading(), "the tick left it loading");
}

/// Areia's timer hides "Host not connected" on its first tick, with the
/// transport stopped and nothing clicked; the audio thread never stalls on
/// the control tick's capture of its persistent cells (it scanned every
/// control per cell: about 9 s per capture, so no timer ran and a page
/// switch showed the panel; then 11 ms, a whole block, per capture).
#[test]
fn a_script_timer_runs_with_the_transport_stopped_and_no_block_stalls() {
    let Some(path) = library(
        "Areia 1.2.0 [Audio Imperia]/Instruments/01 Core Technique Patches/01 Areia - 16 Violins - Core Techniques.nki",
    ) else {
        return;
    };
    let saved = Saved::new(vec![SavedPart {
        part: 0,
        path,
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    }]);
    let (params, mut dsp) = activate(&saved.write());
    let panel = |params: &KontraParams| {
        let guard = crate::lock(&params.shared.rack);
        let part = guard.as_ref().unwrap().parts()[0].as_ref().unwrap();
        let t = part.view.as_ref().unwrap().tree();
        let n = (t.widgets.iter()).position(|w| &*w.name == "$label_no_audio_connected_text");
        t.visible(kontra_ui_model::WidgetRef(n.expect("Areia's panel")))
    };
    assert!(panel(&params), "init shows the panel until the timer runs");
    // The editor closed: the timer runs all the same, and an idle tick
    // stays cheap.
    params.shared.shown.store(false, Ordering::Release);
    let (mut commands, mut ticks) = (0, Duration::ZERO);
    for _ in 0..TICKS {
        let t = std::time::Instant::now();
        Tick.run(&params);
        ticks += t.elapsed();
        live_block(&params, &mut dsp);
        let stats = crate::lock(&params.shared.rack)
            .as_ref()
            .and_then(|r| r.stats());
        commands = commands.max(stats.map_or(0, |s| s.slowest_commands_ns));
    }
    let tick = ticks / TICKS;
    assert!(tick < IDLE_TICK, "an idle tick took {tick:?}");
    // Opened, the interface catches up with what the timer did.
    params.shared.shown.store(true, Ordering::Release);
    for _ in 0..2 {
        Tick.run(&params);
        live_block(&params, &mut dsp);
    }
    Tick.run(&params);
    assert!(!panel(&params), "the timer never hid the panel");
    // Its 1.28 million persistent cells are read a budget a block: the
    // commands keep to 5% of a block. A debug build on a shared CI runner
    // only proves no block stalls (the old capture took a whole block):
    // its slowest of 20 wall-clock blocks measured 5.8 ms under load.
    // Its timer's own script work is the playtest's to bound.
    let real_ns = BLOCK as f64 * 1e9 / RATE;
    let share = if cfg!(debug_assertions) { 1.0 } else { 0.05 };
    assert!(
        commands as f64 <= share * real_ns,
        "a block's commands took {commands} ns of {real_ns} ns"
    );
}

/// Idle ticks the timer test times.
const TICKS: u32 = 20;

/// The most an idle tick of a loaded Areia may take on average, at 20 ticks
/// a second (1 ms there is 2% of one core; measured 34 us, the capture's
/// room reused).
const IDLE_TICK: Duration = Duration::from_millis(if cfg!(debug_assertions) { 10 } else { 1 });

/// One live block with no events and the transport stopped, as a host
/// plays a part nobody is playing.
fn live_block(params: &KontraParams, dsp: &mut Dsp) {
    let list = EventList::with_capacity(16);
    let mut channels = vec![vec![0.0f32; BLOCK]; 2 * crate::OUTPUTS];
    let mut outs: Vec<&mut [f32]> = channels.iter_mut().map(Vec::as_mut_slice).collect();
    let mut buffer = AudioBuffer::from_slices_checked(&[], &mut outs, BLOCK);
    let transport = TransportInfo::default();
    let mut out_events = EventList::with_capacity(16);
    let mut cx = ProcessContext::new(&transport, RATE, BLOCK, &mut out_events);
    <Kontra as Plugin>::process(dsp, params, &mut buffer, &list, &mut cx);
}

/// An instrument under this machine's Kontakt libraries, whether the test
/// root `KONTRA_KONTAKT_DIR` is set or the user's own root
/// (`$KONTRA_LIBRARY_ROOT`, else `~/Armory/VSTs/Kontakt1`); a test without it
/// says so and passes, as CI has no libraries.
fn armory(path: &str) -> Option<PathBuf> {
    let own = std::env::var_os("KONTRA_LIBRARY_ROOT").map_or_else(
        || {
            std::env::var_os("HOME")
                .map_or_else(|| PathBuf::from("/home"), PathBuf::from)
                .join("Armory/VSTs/Kontakt1")
        },
        PathBuf::from,
    );
    for root in kontakt_dir().into_iter().chain([own]) {
        let path = root.join(path);
        if path.exists() {
            return Some(path);
        }
    }
    eprintln!("skipped: no {path}");
    None
}

/// A state holding `path` in part 0.
fn one_part(path: &Path) -> String {
    Saved::new(vec![SavedPart {
        part: 0,
        path: path.to_owned(),
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    }])
    .write()
}

/// The multi from the user's report: five C.A.P.S.U.L.E. slots. Slot 1 asks
/// for the performance view and carries the artwork (373 widgets); slot 0 is
/// a helper's admin page (137 widgets of which three show) and slots 2-4 are
/// 3-4 widget overlays. The editor must open the page the script asked
/// Kontakt to show, not the first page with a face: the latter is a black
/// rectangle with a "LOAD" button, which is what the user saw.
#[test]
fn a_multis_page_is_the_performance_view_not_its_first_slot() {
    const GLORY: &str = "Glory Days - Big Band Horns/Instruments/GDH - Glory Days - Big Band Horns 1.0/Multi Instruments/01. Trumpet 1/01. Trumpet 1 Multi.nki";
    let Some(path) = armory(GLORY) else {
        return;
    };
    let (params, mut dsp) = activate(&one_part(&path));
    settle(&params, &mut dsp);
    let (slot, widgets, performance, pictures) = {
        let guard = crate::lock(&params.shared.rack);
        let part = guard
            .as_ref()
            .and_then(|rack| rack.parts()[0].as_ref())
            .expect("part 0");
        let view = part.view.as_ref().expect("a view");
        let tree = view.tree();
        (
            view.slot,
            tree.widgets.len(),
            tree.performance,
            (tree.assets.iter())
                .filter(|a| matches!(a.kind, kontra_ui_model::AssetKind::Image(_)))
                .count(),
        )
    };
    println!(
        "Glory Days: slot {slot}, {widgets} widgets, performance {performance}, {pictures} pictures"
    );
    assert!(performance, "slot {slot} is not the performance view");
    assert_eq!(
        slot, 1,
        "the editor opened slot {slot}: the first page with a face, not the performance view"
    );
    assert!(widgets > 300, "slot {slot} shows {widgets} widgets");
    assert!(
        pictures > 100,
        "the page names {pictures} pictures, so it is not the instrument's page"
    );
}

/// A snapshot that saves other effects recalls into the part playing its
/// base without holding the rack or the audio thread for the read: its
/// plan is made on a thread, and a tick restarts the part on it. Prints
/// the time the recall held the rack, the time until the part plays the
/// snapshot's effects, the slowest tick and the slowest audio block while
/// a note plays through it, and the effects that changed.
#[test]
#[ignore = "real libraries; run with --ignored --nocapture"]
fn a_snapshot_recalls_its_effects_without_holding_the_rack() {
    use std::time::{Duration, Instant};
    let cases = [
        (
            "ANALOG STRINGS/Instruments/ANALOG STRINGS.nki",
            "ANALOG STRINGS/Snapshots/ANALOG STRINGS/Factory/Blown Fuse.nksn",
        ),
        (
            "Una Corda Library/Instruments/Una Corda Cotton.nki",
            "Una Corda Library/Snapshots/Una Corda Cotton/Cotton - Tape Echo.nksn",
        ),
    ];
    for (base, snapshot) in cases {
        let (Some(base), Some(snapshot)) = (library(base), library(snapshot)) else {
            continue;
        };
        let saved = Saved::new(vec![SavedPart {
            part: 0,
            path: base,
            channel: 0,
            output: 0,
            gain: 1.0,
            pan: 0.0,
            tune: 0.0,
            solo: false,
            mute: false,
            scripts: Vec::new(),
            delays: None,
            slot_types: Vec::new(),
            slot_responses: Vec::new(),
            mixer: Vec::new(),
            load_overrides: Default::default(),
            preset: None,
            modified: false,
            note_length: false,
            sound_edits: Vec::new(),
            editor_ops: Vec::new(),
            direct_controls: Vec::new(),
            groups_purged: None,
            group_levels: None,
            group_cycles: None,
            engine_pars: Vec::new(),
        }]);
        let (params, mut dsp) = activate(&saved.write());
        settle(&params, &mut dsp);
        let effects = |params: &KontraParams| {
            let rack = crate::lock(&params.shared.rack);
            let p = rack.as_ref().and_then(|r| r.parts()[0].as_ref());
            let plan = p.and_then(|p| p.plan.clone()).unwrap();
            let generation = p.map(|p| p.script.generation());
            (plan, generation)
        };
        let (before, generation) = effects(&params);
        block(&params, &mut dsp, &[note(true, 60)]);
        let t = Instant::now();
        let loaded = crate::lock(&params.shared.rack)
            .as_mut()
            .unwrap()
            .load(0, &snapshot);
        let held = t.elapsed();
        assert!(loaded.is_ok(), "{loaded:?}");
        let (mut slowest_block, mut slowest_tick) = (Duration::ZERO, Duration::ZERO);
        // Clock-free: the engines the recall puts in. A snapshot reaches
        // the audio thread whole, once: one install, nothing landing block
        // by block (its `on init` and values ran off the audio thread).
        let (mut installs, mut playing, mut switched, mut after) = (0, generation, None, 0);
        // Up to the block that applies the install, and 8 after it.
        while after < 9 {
            let b = Instant::now();
            block(&params, &mut dsp, &[]);
            slowest_block = slowest_block.max(b.elapsed());
            after += usize::from(switched.is_some());
            let k = Instant::now();
            Tick.run(&params);
            slowest_tick = slowest_tick.max(k.elapsed());
            let now = effects(&params).1;
            if now != playing {
                (installs, playing) = (installs + 1, now);
                switched.get_or_insert(t.elapsed());
            }
            assert!(t.elapsed().as_secs() < 30, "the snapshot's plan never came");
        }
        assert_eq!(
            installs, 1,
            "the recall reaches the audio thread as one engine"
        );
        let switched = switched.unwrap_or_default();
        block(&params, &mut dsp, &[note(false, 60)]);
        let (after, _) = effects(&params);
        // Two slots as text, from a little before where they first differ.
        let diff = |x: &Option<kontra_host::rack::ir::Effect>, y: &Option<_>| {
            let (x, y) = (format!("{x:?}"), format!("{y:?}"));
            let at = x.bytes().zip(y.bytes()).take_while(|(a, b)| a == b).count();
            let from =
                |t: &str| -> String { t.chars().skip(at.saturating_sub(20)).take(60).collect() };
            format!("…{} -> …{}", from(&x), from(&y))
        };
        // Every slot of two whole insert lists, added and removed ones too.
        let mut changed = Vec::new();
        let mut slots = |at: String, a: &[Option<_>], b: &[Option<_>]| {
            for s in 0..a.len().max(b.len()) {
                let (x, y) = (a.get(s).cloned().flatten(), b.get(s).cloned().flatten());
                if x != y {
                    changed.push(format!("{at} slot {s}: {}", diff(&x, &y)));
                }
            }
        };
        for (n, (a, b)) in before.groups.iter().zip(&after.groups).enumerate() {
            let purged = if a.purged { " (purged)" } else { "" };
            slots(format!("group {n}{purged}"), &a.inserts, &b.inserts);
        }
        for (n, (a, b)) in before.buses.iter().zip(&after.buses).enumerate() {
            slots(format!("bus {n}"), &a.inserts, &b.inserts);
        }
        let racks = [
            ("insert", &before.inserts, &after.inserts),
            ("send", &before.sends, &after.sends),
            ("main", &before.main, &after.main),
        ];
        for (name, a, b) in racks {
            slots(format!("instrument {name}"), a, b);
        }
        let rack_changed = racks.iter().filter(|(_, a, b)| a != b).count();
        let sounding = changed.iter().filter(|c| !c.contains("purged")).count();
        println!(
            "{}: recall held the rack {held:?}; plays the snapshot's effects after {switched:?}; \
             slowest tick {slowest_tick:?}, slowest block {slowest_block:?} of {:?}; \
             {} slots changed ({sounding} outside purged groups), {rack_changed} instrument racks",
            snapshot.display(),
            Duration::from_secs_f64(BLOCK as f64 / RATE),
            changed.len(),
        );
        for c in changed.iter().filter(|c| !c.contains("purged")).take(12) {
            println!("  {c}");
        }
        assert!(!changed.is_empty() || rack_changed > 0, "no effect changed");
    }
}

/// Kontakt's user snapshots list under `User Content/<instrument>`, never
/// by their absolute folder, and not as the player's own (`User/`, which
/// the editor offers to rename and delete): Kontakt's files are only read.
#[test]
fn kontakts_user_snapshots_list_under_user_content() {
    let mut browser = kontra_host::browser::Browser::open(None, None);
    let content = PathBuf::from("/home/me/Documents/Native Instruments/User Content");
    browser.prefs.kontakt_snapshots = Some(content.clone());
    browser.catalog.libraries = vec![kontra_library::Library {
        dir: PathBuf::from("/libs/Strings"),
        name: "Strings".into(),
        presets: vec![
            PathBuf::from("/libs/Strings/Instruments/Strings.nki"),
            content.join("Strings/Mine.nksn"),
        ],
        ..Default::default()
    }];
    let listed = crate::editor::libraries(&browser);
    let names = listed
        .first()
        .map(|l| l.presets.clone())
        .unwrap_or_default();
    assert_eq!(names, ["Instruments/Strings", "User Content/Strings/Mine"]);
}

/// Conflux's header Edit tab, a native page's tap: pressed and let go, the
/// page shows its Edit page, as Kontakt does.
#[test]
fn conflux_edit_tab_switches_the_page() {
    let Some(path) = library("Conflux 1.1.0 [Native Instruments]/Instruments/Conflux.nki") else {
        return;
    };
    let saved = Saved::new(vec![SavedPart {
        part: 0,
        path,
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    }]);
    let (params, mut dsp) = activate(&saved.write());
    settle(&params, &mut dsp);
    let shown = |params: &KontraParams| {
        let guard = crate::lock(&params.shared.rack);
        let view = guard.as_ref().unwrap().parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap();
        let tree = view.tree();
        // Topmost first, as a click finds them.
        let taps: Vec<(usize, f64, f64)> = (tree.draw_order(kontra_ui_model::PageRef(0)))
            .into_iter()
            .rev()
            .filter_map(|r| Some((r.0, tree.widgets.get(r.0)?)))
            .filter(|(_, w)| w.name.starts_with("native_ui tap") && !w.hidden)
            .map(|(n, w)| (n, w.rect.x, w.rect.y))
            .collect();
        let visible = tree.widgets.iter().filter(|w| !w.hidden).count();
        (taps, visible, tree.widgets.len())
    };
    let (taps, before, _) = shown(&params);
    let mut header: Vec<_> = taps
        .iter()
        .filter(|t| t.2 < 60. && t.1 > 700.)
        .copied()
        .collect();
    header.sort_by(|a, b| a.1.total_cmp(&b.1));
    // A tab is two stacked taps, its outer gesture and the on_tap inside
    // it; a click reaches the topmost, the inner one.
    header.dedup_by(|tap, kept| tap.1 == kept.1);
    // The header's Play, Edit and Settings tabs, left to right.
    let edit = header.get(1).expect("Play, Edit, Settings").0;
    for value in [1., 0.] {
        params
            .shared
            .request(crate::Request::Ui(crate::editor::Edit {
                slot: Some(0),
                action: kontra_ui::app::Action::Control {
                    part: 0,
                    widget: edit,
                    value,
                    cell: None,
                    keys: Default::default(),
                },
                seq: 0,
            }));
        settle(&params, &mut dsp);
    }
    settle(&params, &mut dsp);
    let (_, after, _) = shown(&params);
    assert_ne!(before, after, "the Edit tab changed nothing shown");
}

/// A bug in the render must cost one silent block and a message, never an
/// unwind into the host; the next block plays on.
#[test]
fn a_panic_in_the_render_is_one_silent_block_and_the_next_plays() {
    let scratch = Scratch::new("render-panic");
    std::fs::create_dir_all(&scratch.0).unwrap();
    // One second of a 440 Hz sine, 16-bit mono at 48 kHz, played by one SFZ region.
    let samples: Vec<u8> = (0..48_000)
        .flat_map(|n| {
            let x = (n as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin();
            ((x * 20_000.0) as i16).to_le_bytes()
        })
        .collect();
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + samples.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend(48_000u32.to_le_bytes());
    wav.extend(96_000u32.to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend((samples.len() as u32).to_le_bytes());
    wav.extend(samples);
    std::fs::write(scratch.0.join("sine.wav"), wav).unwrap();
    let sfz = scratch.0.join("sine.sfz");
    std::fs::write(
        &sfz,
        "<region> sample=sine.wav key=60 loop_mode=loop_continuous\n",
    )
    .unwrap();
    let saved = Saved::new(vec![SavedPart {
        part: 0,
        path: sfz,
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    }]);
    let (params, mut dsp) = activate(&saved.write());
    let peak = |audio: &[f32]| audio.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    block(&params, &mut dsp, &[note(true, 60)]);
    assert!(
        peak(&block(&params, &mut dsp, &[])) > 0.01,
        "the note plays"
    );
    // A library load can hold this lock for seconds. Reset must finish
    // while it is held, end the note, and keep the part playable.
    {
        let _loading = params.shared.rack.lock().unwrap();
        <Kontra as Plugin>::reset(&mut dsp, &params);
    }
    for _ in 0..4 {
        block(&params, &mut dsp, &[]);
    }
    assert_eq!(peak(&block(&params, &mut dsp, &[])), 0.0);
    block(&params, &mut dsp, &[note(true, 60)]);
    assert!(
        peak(&block(&params, &mut dsp, &[])) > 0.01,
        "reset kept the part"
    );
    // The next render panics: that block is silent, the host is not unwound
    // into, and the fault is flagged for the player.
    params.shared.inject_panic.store(true, Ordering::Release);
    let silent = block(&params, &mut dsp, &[]);
    assert_eq!(peak(&silent), 0.0, "a panicking render is silence");
    assert!(params.shared.fault.load(Ordering::Acquire));
    // The tick tells the player once.
    Tick.run(&params);
    assert!(!params.shared.fault.load(Ordering::Acquire));
    // And the note plays on in the next block.
    let mut later = 0.0f32;
    for _ in 0..4 {
        later = later.max(peak(&block(&params, &mut dsp, &[])));
    }
    assert!(later > 0.01, "the render recovers after the fault");
}

/// A panel control the player moved takes a host macro, and the host's
/// automation of that macro then moves the control: its script gets it.
#[test]
fn a_host_macro_learns_a_touched_control_and_drives_it() {
    let Some(path) = library("Una Corda Library/Instruments/Una Corda Felt.nki") else {
        return;
    };
    let saved = Saved::new(vec![SavedPart {
        part: 0,
        path,
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset: None,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    }]);
    let (params, mut dsp) = activate(&saved.write());
    settle(&params, &mut dsp);
    // A shown knob or slider of a persistent integer control, its range.
    let found = {
        let guard = crate::lock(&params.shared.rack);
        let rack = guard.as_ref().unwrap();
        let part = rack.parts()[0].as_ref().unwrap();
        let view = part.view.as_ref().unwrap();
        let vars = &part.script.vars[usize::from(view.slot)];
        view.tree().widgets.iter().find_map(|w| {
            let (min, max) = crate::macros::range(w)?;
            let knob = matches!(
                w.kind,
                kontra_ui_model::Kind::Knob { .. } | kontra_ui_model::Kind::Slider { .. }
            );
            let var = vars
                .vars
                .iter()
                .find(|v| v.control == w.source_id && v.len == 1 && !v.real && !v.text)?;
            (knob && max - min >= 4.0 && !w.hidden)
                .then(|| (w.clone(), var.name.to_string(), min, max))
        })
    };
    let (widget, var, min, max) = found.expect("a persistent knob on Una Corda's panel");
    // The player's touch: the first macro takes it.
    let (id, _) =
        crate::macros::touch(&params, 0, "Una Corda", &widget, min).expect("a free macro");
    assert_eq!(id, crate::macros::FIRST);
    // The host reads its name: the part's, then the control's.
    let shown = params.parameter_presentation(id);
    assert!(shown.is_some_and(|s| s.name.starts_with("Una Corda: ")));
    assert!(params.macro_renamed(id) && !params.macro_renamed(id));
    // The host automates Macro 1 to three quarters of the control's range.
    let to = (min + 0.75 * (max - min)).round();
    let m = crate::macros::read(&params.macros.read().unwrap())[0]
        .clone()
        .unwrap();
    crate::macros::param(&params, 0)
        .unwrap()
        .set_value(m.normalized(to));
    settle(&params, &mut dsp);
    settle(&params, &mut dsp);
    params.capture();
    let state = Saved::read(&params.saved.read().unwrap());
    let values: Vec<&String> = state.parts[0].scripts.iter().flatten().collect();
    assert!(
        values.iter().any(|v| **v == format!("{var} {to}")),
        "Macro 1 → {to} did not reach {var}: {values:?}"
    );
}

/// One 64-frame block with `events`: part 0's left channel.
#[cfg(feature = "compat")]
fn block_64(params: &KontraParams, dsp: &mut Dsp, events: &[moose::prelude::Event]) -> Vec<f32> {
    block_64_exact(params, dsp, events, &[])
}

/// [`block_64`] with host-native events too.
#[cfg(feature = "compat")]
fn block_64_exact(
    params: &KontraParams,
    dsp: &mut Dsp,
    events: &[moose::prelude::Event],
    exact: &[ExactEvent],
) -> Vec<f32> {
    const FRAMES: usize = 64;
    let mut list = EventList::with_capacity(16);
    for &e in events {
        list.push(e);
    }
    for &e in exact {
        list.try_push_exact(e).unwrap();
    }
    let mut channels = vec![vec![0.0f32; FRAMES]; 2 * crate::OUTPUTS];
    {
        let mut outs: Vec<&mut [f32]> = channels.iter_mut().map(Vec::as_mut_slice).collect();
        let mut buffer = AudioBuffer::from_slices_checked(&[], &mut outs, FRAMES);
        let transport = TransportInfo::default();
        let mut out_events = EventList::with_capacity(16);
        let mut cx = ProcessContext::new(&transport, RATE, FRAMES, &mut out_events);
        <Kontra as Plugin>::process(dsp, params, &mut buffer, &list, &mut cx);
    }
    channels.swap_remove(0)
}

/// Installs a part in the rack whose one zone plays a constant level on
/// every key, run by KSP `source`; the store its sample lives in, and the
/// last message the script's init sent.
#[cfg(feature = "compat")]
fn dc_part(params: &KontraParams, source: &str) -> (kontra_stream::Store, String) {
    use std::sync::Arc;

    use kontra_engine::{Engine, Plan, Region, Zone};
    use kontra_host::rack::{Mix, Part};
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 48_000;
    let key = BlobKey {
        file: "dc".into(),
        offset: 0,
        fmt,
    };
    let bytes = (0..frames).flat_map(|_| 0.5f32.to_le_bytes()).collect();
    let sample = (store.load(
        &key,
        Arc::new(MemSource::new(fmt, bytes)),
        frames,
        std::slice::from_ref(&(0..frames)),
    ))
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
    let mut zone = Zone::new(region, 60, 48_000);
    zone.keys = 0..=127;
    let mut plan = Plan::new(vec![zone], 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    let script = kontra_ksp::compile(source, &[]).unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let engine = Engine::new(Arc::new(plan), store.client(), 48_000);
    let message = engine.last_message().to_owned();
    let part = Part {
        editor_state: Default::default(),
        path: None,
        source: None,
        preferred_container: None,
        recall: kontra_engine::Recall::Restart,
        name: "dc".into(),
        diagnostics: vec![],
        faces: vec![],
        mix: Mix::DEFAULT,
        solo: false,
        mute: false,
        script: Default::default(),
        plan: None,
        delays: None,
        view: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        load_overrides: Default::default(),
        modified: false,
        note_length: false,
        named: Default::default(),
        sounds: Default::default(),
        mixer: Default::default(),
    };
    let mut guard = crate::lock(&params.shared.rack);
    guard.as_mut().unwrap().install(0, Box::new(engine), part);
    (store, message)
}

/// The first frame of `out` that sounds.
#[cfg(feature = "compat")]
fn first_sound(out: &[f32]) -> Option<usize> {
    out.iter().position(|x| *x != 0.0)
}

#[cfg(feature = "compat")]
#[test]
fn a_host_macro_move_inside_a_block_lands_on_its_frame() {
    use kontra_host::rack::{Control, MacroTarget, Scale};

    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    // A script that plays the zone when its knob moves.
    let (_store, k) = dc_part(
        &params,
        "on init
            declare ui_knob $k (0, 100, 1)
            message(get_ui_id($k))
        end on
        on ui_control ($k)
            play_note(60, 100, 0, -1)
        end on",
    );
    let generation = crate::lock(&params.shared.rack)
        .as_ref()
        .and_then(|r| r.part_generation(0))
        .unwrap();
    let target = MacroTarget {
        part: 0,
        generation,
        slot: 0,
        control: Control::Integer(k.parse().unwrap()),
        scale: Scale::Range {
            min: 0.0,
            max: 100.0,
        },
    };
    crate::lock(&params.shared.rack)
        .as_mut()
        .unwrap()
        .set_macro(0, Some(target));
    assert!(block_64(&params, &mut dsp, &[]).iter().all(|x| *x == 0.0));
    // The host moves Macro 1 at frame 37 of the next block.
    let change = EventBody::ParamChange {
        id: crate::macros::FIRST,
        value: 0.5,
    };
    let out = block_64(&params, &mut dsp, &[moose::prelude::Event::new(37, change)]);
    let first = first_sound(&out);
    assert!(
        first.is_some_and(|f| f >= 37),
        "sound before the move's frame, or none: first non-zero frame {first:?}"
    );
}

#[cfg(feature = "compat")]
#[test]
fn the_host_transport_starting_inside_a_block_reaches_the_script_at_its_frame() {
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    // The script plays when the song starts at bar 3 at 120 bpm.
    let (_store, _) = dc_part(
        &params,
        "on init
            set_listener($NI_SIGNAL_TRANSP_START, 1)
        end on
        on listener
            if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TRANSP_START and $NI_SONG_POSITION = 960 * 8 and $DURATION_QUARTER = 500000)
                play_note(60, 100, 0, -1)
            end if
        end on",
    );
    assert!(block_64(&params, &mut dsp, &[]).iter().all(|x| *x == 0.0));
    let start = EventBody::Transport(TransportInfo {
        playing: true,
        tempo: 120.0,
        position_beats: 8.0,
        time_sig_num: 4,
        time_sig_den: 4,
        ..TransportInfo::default()
    });
    let out = block_64(&params, &mut dsp, &[moose::prelude::Event::new(37, start)]);
    let first = first_sound(&out);
    assert!(
        first.is_some_and(|f| f >= 37),
        "the start sounded before its frame, or never: first non-zero frame {first:?}"
    );
}

#[cfg(feature = "compat")]
#[test]
fn a_clap_pressure_expression_reaches_the_scripts_poly_at_at_its_frame() {
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    // The script plays a second note when key 60's pressure passes 100.
    let (_store, _) = dc_part(
        &params,
        "on poly_at
            if ($POLY_AT_NUM = 60 and %POLY_AT[60] > 100)
                play_note(72, 100, 0, -1)
            end if
        end on",
    );
    block_64(&params, &mut dsp, &[note(true, 60)]);
    let held = block_64(&params, &mut dsp, &[]);
    // The host presses key 60's note harder at frame 37 (CLAP pressure).
    let press = ExactEvent::new(
        37,
        ExactEventBody::NoteExpression {
            expression_id: 6,
            address: ExactNoteAddress::from_raw_signed(0, 0, 60, -1),
            value: 0.9,
        },
    );
    let out = block_64_exact(&params, &mut dsp, &[], &[press]);
    let level = held[63];
    assert!(level > 0.1, "the held note does not sound: {level}");
    assert!(
        out[..37].iter().all(|x| (x - level).abs() < 1e-4),
        "the second note sounded before the pressure's frame"
    );
    assert!(
        out[40..].iter().all(|x| *x > level + 0.1),
        "the pressure did not reach on poly_at at its frame: {:?}",
        &out[36..44]
    );
}

/// The host saves the project, closes the plug-in and opens the project in
/// a new one: parameter values and persisted fields, as a host keeps them.
fn reopen(params: &KontraParams) -> (KontraParams, Dsp) {
    params.capture();
    let (ids, values) = params.collect_values();
    let persist = params.serialize_persist();
    let again = KontraParams::new();
    let pairs: Vec<(u32, f64)> = ids.into_iter().zip(values).collect();
    again.restore_state(&pairs, &persist);
    again.restore();
    let mut dsp = Dsp::default();
    prepare_for_test(&mut dsp, &again, &AudioConfig::new(RATE, BLOCK));
    again.shared.shown.store(true, Ordering::Release);
    Tick.run(&again);
    (again, dsp)
}

#[test]
fn a_project_with_a_kontakt_and_a_uvi_part_reopens_as_it_was_saved() {
    let Some(kontakt) = library("Una Corda Library/Instruments/Una Corda Felt.nki") else {
        return;
    };
    let Some(uvi) = uvi_dir()
        .map(|d| d.join("VWinds - Clarinets/VWinds-BbClarinet.ufs/Presets/Bb Clarinet.uvip"))
    else {
        // silent-skip-ok: optional local VWinds UVI library via env var, absent on CI
        eprintln!("skipped: KONTRA_UVI_DIR unset");
        return;
    };
    if !uvi.ancestors().any(Path::is_file) {
        // silent-skip-ok: optional local VWinds UVI library, absent on CI
        eprintln!("skipped: no {}", uvi.display());
        return;
    }
    let part = |part: usize, path: PathBuf, preset: Option<PathBuf>| SavedPart {
        part,
        path,
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
        solo: false,
        mute: false,
        scripts: Vec::new(),
        delays: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        mixer: Vec::new(),
        load_overrides: Default::default(),
        preset,
        modified: false,
        note_length: false,
        sound_edits: Vec::new(),
        editor_ops: Vec::new(),
        direct_controls: Vec::new(),
        groups_purged: None,
        group_levels: None,
        group_cycles: None,
        engine_pars: Vec::new(),
    };
    let saved = Saved::new(vec![part(0, kontakt, None), part(1, uvi, None)]);
    let (params, mut dsp) = activate(&saved.write());
    settle(&params, &mut dsp);
    // On each part the player turns a panel knob, and a macro learns it.
    let mut moved = Vec::new();
    for n in 0..2 {
        let mut guard = crate::lock(&params.shared.rack);
        let rack = guard.as_mut().unwrap();
        let p = rack.parts()[n].as_ref().unwrap();
        let title = p.name.clone();
        let view = p
            .view
            .as_ref()
            .unwrap_or_else(|| panic!("part {n}: no panel"));
        let found = view.tree().widgets.iter().enumerate().find_map(|(i, w)| {
            let knob = matches!(
                w.kind,
                kontra_ui_model::Kind::Knob { .. } | kontra_ui_model::Kind::Slider { .. }
            );
            let (min, max) = crate::macros::range(w)?;
            (knob && !w.hidden && w.automation.allowed && max > min)
                .then(|| (i, w.clone(), min + 0.75 * (max - min)))
        });
        let (widget, w, to) = found.unwrap_or_else(|| panic!("part {n}: no knob"));
        rack.control(n, widget, None, to, Default::default());
        moved.push(w.name.clone());
        crate::macros::touch(&params, n, &title, &w, to).expect("a free macro");
    }
    settle(&params, &mut dsp);
    settle(&params, &mut dsp);
    params.capture();
    let state = params.saved.read().unwrap().clone();
    let macros = params.macros.read().unwrap().clone();
    assert_eq!(macros.lines().count(), 2, "{macros}");
    let names: Vec<_> = (0..2)
        .map(|n| {
            params
                .parameter_presentation(crate::macros::id(n))
                .map(|p| p.name)
        })
        .collect();
    assert!(
        names.iter().all(Option::is_some),
        "unnamed macros: {names:?}"
    );

    let (again, mut again_dsp) = reopen(&params);
    settle(&again, &mut again_dsp);
    settle(&again, &mut again_dsp);
    again.capture();
    assert_eq!(*again.macros.read().unwrap(), macros, "the macros changed");
    let names_again: Vec<_> = (0..2)
        .map(|n| {
            again
                .parameter_presentation(crate::macros::id(n))
                .map(|p| p.name)
        })
        .collect();
    assert_eq!(names_again, names, "the macro names changed");
    let (was, now) = (
        Saved::read(&state),
        Saved::read(&again.saved.read().unwrap()),
    );
    assert_eq!(now.parts.len(), 2, "a part did not come back");
    for (a, name) in was.parts.iter().zip(&moved) {
        let entries = a.scripts.iter().flatten();
        let has =
            |e: &&String| e.starts_with(&format!("{name}=")) || e.starts_with(&format!("{name} "));
        assert!(
            entries.clone().any(|e| has(&e)),
            "part {}: {name} not saved",
            a.part
        );
    }
    for (a, b) in was.parts.iter().zip(&now.parts) {
        assert_eq!(a.path, b.path);
        assert_eq!(a.preset, b.preset, "part {}: its preset changed", a.part);
        assert_eq!(
            a.scripts, b.scripts,
            "part {}: its script values changed",
            a.part
        );
    }
}

#[test]
fn a_part_playing_a_snapshot_reopens_with_it_without_a_library_scan() {
    let Some(snapshot) = library("ANALOG STRINGS/Snapshots/ANALOG STRINGS/Factory/Blown Fuse.nksn")
    else {
        return;
    };
    // No library roots: nothing is scanned, the snapshot finds its base.
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    params.shared.request(crate::Request::Load {
        part: Some(0),
        path: snapshot.clone(),
    });
    settle_load(&params, &mut dsp);
    let playing = |params: &KontraParams| {
        let rack = crate::lock(&params.shared.rack);
        let p = rack.as_ref()?.parts()[0].as_ref()?;
        Some((p.path.clone()?, p.name.clone()))
    };
    let (path, name) = playing(&params).expect("the snapshot did not load");
    assert_eq!(path, snapshot);
    params.capture();
    let saved = Saved::read(&params.saved.read().unwrap());
    let part = &saved.parts[0];
    assert!(
        part.path.extension().is_some_and(|e| e == "nki"),
        "the base is not saved: {part:?}"
    );
    assert_eq!(part.preset.as_deref(), Some(snapshot.as_path()));

    let (again, mut again_dsp) = reopen(&params);
    settle_load(&again, &mut again_dsp);
    assert_eq!(
        playing(&again),
        Some((snapshot, name)),
        "the snapshot did not come back"
    );
    again.capture();
    let now = Saved::read(&again.saved.read().unwrap());
    assert_eq!(
        now.parts[0].scripts, part.scripts,
        "its script values changed"
    );
}

/// Activates `dsp` the way a host does before the first block: the one it
/// held is deactivated first.
fn prepare_for_test(dsp: &mut Dsp, params: &KontraParams, audio: &AudioConfig) {
    <Kontra as Plugin>::deactivate(std::mem::take(dsp));
    *dsp = <Kontra as Plugin>::activate(params, audio, &InitContext::default()).expect("activate");
}

/// UI actions still wake `Tick` via the editor's task spawner even when the
/// host suspends audio processing (e.g. Bitwig track sleep or stopped engine).
#[test]
fn ui_requests_wake_tick_when_audio_is_suspended() {
    moose::core::tasks::warm_pool();
    let (params, _dsp) = activate("");
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let spawner = moose::prelude::TaskSpawner::<Tick>::new(move |_| {
        let _ = tx.send(());
    });
    params.shared.set_tasks(Some(spawner));

    params
        .shared
        .request(crate::Request::Browse(kontra_ui::app::Action::Refresh));
    assert!(
        rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok(),
        "Request::Browse did not wake Tick while audio was suspended"
    );

    params.shared.request_ui(crate::editor::Edit {
        slot: None,
        action: kontra_ui::app::Action::Refresh,
        seq: 0,
    });
    assert!(
        rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok(),
        "Request::Ui did not wake Tick while audio was suspended"
    );
}

/// A folder picker failure on Linux (missing/broken xdg-desktop-portal) is
/// reported in the editor notices instead of silently disappearing.
#[test]
fn folder_picker_error_surfaces_as_a_visible_notice() {
    let (params, mut dsp) = activate("");
    settle(&params, &mut dsp);
    params.shared.shown.store(true, Ordering::Release);
    params.shared.dirty.store(false, Ordering::Release);

    params
        .shared
        .folder
        .record_error_for_test("portal unavailable");
    assert!(params.shared.has_pending_work());

    Tick.run(&params);
    assert!(!params.shared.has_pending_work());
    assert!(params.shared.dirty.load(Ordering::Acquire));

    let view = params.shared.view.load();
    assert!(
        view.reports()
            .iter()
            .any(|line| line.contains("portal unavailable") && line.contains("drag and drop")),
        "expected portal error notice in report, got: {:?}",
        view.reports()
    );
}

#[test]
fn protection_status_maps_into_editor_libraries_for_all_systems() {
    use kontra_library::{Format, ProtectionStatus, ProtectionSystem};
    use kontra_ui::app::Protection;

    let mut browser = kontra_host::browser::Browser::open(None, None);
    browser.catalog.libraries = vec![
        kontra_library::Library {
            dir: PathBuf::from("/libs/OpenBank"),
            name: "OpenBank".into(),
            format: Format::Uvi,
            protection: ProtectionStatus::Open,
            ..Default::default()
        },
        kontra_library::Library {
            dir: PathBuf::from("/libs/PaceBank.ufs"),
            name: "PaceBank".into(),
            format: Format::Uvi,
            protection: ProtectionStatus::Protected {
                system: ProtectionSystem::PaceIlok,
                detail: "PACE/iLok encrypted archive".into(),
            },
            ..Default::default()
        },
        kontra_library::Library {
            dir: PathBuf::from("/libs/NiBank"),
            name: "NiBank".into(),
            format: Format::Kontakt,
            protection: ProtectionStatus::Protected {
                system: ProtectionSystem::NativeAccess,
                detail: "Native Access activation required".into(),
            },
            ..Default::default()
        },
        kontra_library::Library {
            dir: PathBuf::from("/libs/OtherBank"),
            name: "OtherBank".into(),
            format: Format::Uvi,
            protection: ProtectionStatus::Protected {
                system: ProtectionSystem::Unknown("Custom DRM".into()),
                detail: "Unknown DRM container".into(),
            },
            ..Default::default()
        },
    ];

    let listed = crate::editor::libraries(&browser);
    let protections: Vec<&Protection> = listed.iter().map(|l| &l.protection).collect();
    assert_eq!(
        protections,
        vec![
            &Protection::Open,
            &Protection::Protected {
                system: ProtectionSystem::PaceIlok.to_string(),
                detail: "PACE/iLok encrypted archive".into(),
            },
            &Protection::Protected {
                system: ProtectionSystem::NativeAccess.to_string(),
                detail: "Native Access activation required".into(),
            },
            &Protection::Protected {
                system: ProtectionSystem::Unknown("Custom DRM".into()).to_string(),
                detail: "Unknown DRM container".into(),
            },
        ]
    );
}

#[test]
fn block_size_growth_on_reactivate_preserves_loaded_parts_without_reload() {
    let dir =
        std::env::temp_dir().join(format!("kontra-plugin-block-growth-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sfz = dir.join("Saw.sfz");
    std::fs::write(&sfz, "<region> sample=*saw key=60\n").unwrap();

    let params = KontraParams::new();
    let small = AudioConfig::new(RATE, 256);
    let dsp = Kontra::activate(&params, &small, &InitContext::default()).unwrap();
    params.shared.request(crate::Request::Load {
        part: Some(0),
        path: sfz,
    });
    Tick.run(&params);
    let gen_before = crate::lock(&params.shared.rack)
        .as_ref()
        .and_then(|r| r.parts().first())
        .and_then(Option::as_ref)
        .map(|p| p.script.generation())
        .expect("part 0 loaded");

    // Deactivate and reactivate at the same sample rate with a larger max_block_size.
    Kontra::deactivate(dsp);
    let large = AudioConfig::new(RATE, 2048);
    let dsp2 = Kontra::activate(&params, &large, &InitContext::default()).unwrap();
    assert_eq!(
        dsp2.audio.as_ref().map(|a| a.max_block()),
        Some(2048),
        "audio scratch buffers grew to new max_block_size"
    );
    // No Restore request was queued and the part keeps its exact load generation.
    assert!(
        !params.shared.has_pending_work(),
        "block-size growth must not queue a Restore reload"
    );
    let gen_after = crate::lock(&params.shared.rack)
        .as_ref()
        .and_then(|r| r.parts().first())
        .and_then(Option::as_ref)
        .map(|p| p.script.generation())
        .expect("part 0 still loaded");
    assert_eq!(gen_after, gen_before);
    Kontra::deactivate(dsp2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The parts the rack holds: (part, name).
fn part_names(params: &KontraParams) -> Vec<(usize, String)> {
    let rack = crate::lock(&params.shared.rack);
    (rack
        .as_ref()
        .map(|r| r.parts())
        .unwrap_or_default()
        .iter()
        .enumerate())
    .filter_map(|(n, p)| Some((n, p.as_ref()?.name.clone())))
    .collect()
}

/// A Conflux factory patch is a multi of a sample-less MIDI player slot
/// ("Airy") and the Conflux synth: it opens one part, named after the
/// patch, that plays.
#[test]
fn a_conflux_patch_opens_one_part_named_after_it() {
    let Some(patch) = library("Conflux 1.1.0 [Native Instruments]/Multis/Airy Soul.nkm") else {
        return;
    };
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    params.shared.request(crate::Request::Load {
        part: None,
        path: patch,
    });
    settle(&params, &mut dsp);
    assert_eq!(part_names(&params), vec![(0, "Airy Soul".to_owned())]);
    let rms = play(&params, &mut dsp);
    assert!(rms > 1e-4, "silent: rms {rms}");
}

/// Exercise the browser's add-to-empty-rack path with a real nested snapshot.
#[cfg(feature = "compat")]
#[test]
#[ignore = "requires KONTRA_KONTAKT_DIR with ANALOG STRINGS installed"]
fn browser_opens_child_snapshot_and_reports_its_base() {
    let snapshot = library("ANALOG STRINGS/Snapshots/ANALOG STRINGS/Factory/5STRNGCharge.nksn")
        .expect("KONTRA_KONTAKT_DIR must include the factory snapshot");
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    crate::lock(&params.shared.browser)
        .as_mut()
        .unwrap()
        .catalog
        .libraries
        .push(kontra_library::Library {
            name: "ANALOG STRINGS".into(),
            dir: snapshot.ancestors().nth(4).unwrap().to_owned(),
            presets: vec![snapshot.clone()],
            ..Default::default()
        });
    params
        .shared
        .request(crate::Request::Browse(kontra_ui::app::Action::Load {
            library: 0,
            preset: 0,
            into: None,
        }));
    settle(&params, &mut dsp);
    let mut part = kontra_ui::app::Part::default();
    {
        let guard = crate::lock(&params.shared.rack);
        let rack = guard.as_ref().unwrap();
        let loaded = rack.parts()[0]
            .as_ref()
            .expect("snapshot should open a new part");
        assert_eq!(loaded.path.as_ref(), Some(&snapshot));
        crate::diagnostics_report::populate_part_health(rack, 0, &mut part);
    }
    let h = part.health_summary.as_ref().unwrap();
    assert_eq!(h.source_file.as_deref(), Some("ANALOG STRINGS.nki"));
    assert_eq!(h.dropped_zones(), 0);
    assert!(h.zones_prepared > 0);
    assert_eq!(part.script_issues.len(), 3);
    let rms = play(&params, &mut dsp);
    println!("snapshot health {h:?}, rms {rms}");
    assert!(rms > 1e-4, "silent: rms {rms}");
}

/// An ANALOG STRINGS snapshot unpurges the groups its script plays (Blown
/// Fuse: 71 and 172, which the base has purged): it sounds.
#[test]
fn an_analog_strings_snapshot_plays_its_own_groups() {
    let Some(snapshot) = library("ANALOG STRINGS/Snapshots/ANALOG STRINGS/Factory/Blown Fuse.nksn")
    else {
        return;
    };
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    params.shared.request(crate::Request::Load {
        part: Some(0),
        path: snapshot,
    });
    settle(&params, &mut dsp);
    let rms = play(&params, &mut dsp);
    assert!(rms > 1e-4, "silent: rms {rms}");
}

/// An ANALOG STRINGS snapshot saved with its other bus pair live
/// (Quarterstra: buses 1 and 2 at -120 dB, `$instrument_bus_offset_` 2)
/// sounds: it is recalled onto its loaded base, so the script's second
/// `on persistence_changed` moves its groups to the live pair.
#[test]
fn an_analog_strings_snapshot_on_its_other_buses_sounds() {
    let Some(snapshot) =
        library("ANALOG STRINGS/Snapshots/ANALOG STRINGS/Factory/Quarterstra.nksn")
    else {
        return;
    };
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    params.shared.request(crate::Request::Load {
        part: Some(0),
        path: snapshot,
    });
    settle_load(&params, &mut dsp);
    let rms = play(&params, &mut dsp);
    assert!(rms > 1e-4, "silent: rms {rms}");
}

/// A Conflux snapshot whose `on init` moves a bank zone into the playing
/// group (Antarctica: zone 15 into group 0, keys 0-127) sounds: notes start
/// from the zones as `on init` left them, not as the instrument saved them.
#[test]
fn a_conflux_snapshot_plays_the_zone_its_init_moved() {
    let Some(snapshot) =
        library("Conflux 1.1.0 [Native Instruments]/Snapshots/Conflux/Bass/Antarctica.nksn")
    else {
        return;
    };
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    params.shared.request(crate::Request::Load {
        part: Some(0),
        path: snapshot,
    });
    settle_load(&params, &mut dsp);
    let rms = play(&params, &mut dsp);
    assert!(rms > 1e-4, "silent: rms {rms}");
}

/// About and the format descriptors carry the release line's version
/// (`0.MINOR.PATCH`), never the v3 architecture's "3.0.0"; the build is
/// stamped with a UTC time, and the changelog's newest release is first.
#[test]
fn about_shows_the_release_version_and_build() {
    let b = crate::BUILD;
    let parts: Vec<&str> = b.version.split('.').collect();
    assert_eq!(parts.len(), 3, "{}", b.version);
    assert!(
        parts.first().and_then(|p| p.parse::<u32>().ok()).is_some(),
        "semver major version: {}",
        b.version
    );
    assert!(
        parts.iter().all(|p| p.parse::<u32>().is_ok()),
        "{}",
        b.version
    );
    // `YYYY-MM-DD HH:MM UTC` in release / CI / `SOURCE_DATE_EPOCH`, or `"dev"` locally.
    if b.built == "dev" {
        assert_eq!(b.revision, "dev");
    } else {
        let built = b.built.as_bytes();
        assert_eq!(built.len(), 20, "{}", b.built);
        assert!(
            b.built.ends_with(" UTC") && built[4] == b'-' && built[13] == b':',
            "{}",
            b.built
        );
    }
    assert!(!b.revision.is_empty() && !b.target.is_empty());
    assert!(b.formats.contains("CLAP"), "{}", b.formats);
    let releases = kontra_ui::app::changelog(b.changelog);
    let newest = releases
        .first()
        .map(|r| r.heading.as_str())
        .unwrap_or_default();
    assert!(
        newest.starts_with(b.version),
        "newest changelog entry {newest:?} is {}",
        b.version
    );
    assert!(releases.len() > 20 && releases.iter().all(|r| !r.lines.is_empty()));
}

/// The tick returns at once while a load waits on a slow disk (a FIFO no
/// one writes yet): the read runs on the rack's loader thread, the editor
/// shows a load, and a later tick installs the part once the disk answers.
#[cfg(unix)]
#[test]
fn the_tick_returns_while_a_load_waits_on_the_disk() {
    let (params, _dsp) = activate("");
    (crate::lock(&params.shared.rack).as_mut().unwrap()).load_in_background(|| {});
    let dir = std::env::temp_dir().join(format!("kontra-slow-tick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let slow = dir.join("slow.sfz");
    let made = std::process::Command::new("mkfifo").arg(&slow).status();
    assert!(made.unwrap().success());
    let path = slow.clone();
    params
        .shared
        .request(crate::Request::Load { part: None, path });
    let ticked = std::time::Instant::now();
    Tick.run(&params);
    assert!(
        ticked.elapsed() < Duration::from_millis(500),
        "the tick waited on the read"
    );
    assert!(params.shared.loading(), "the editor shows the load");
    // The disk answers: each open of the FIFO reads the instrument.
    std::thread::spawn(move || {
        for _ in 0..8 {
            let _ = std::fs::write(&slow, "<region> sample=*sine key=60\n");
        }
    });
    let until = std::time::Instant::now() + Duration::from_secs(20);
    while params.shared.loading() && std::time::Instant::now() < until {
        Tick.run(&params);
        std::thread::yield_now();
    }
    assert!(!params.shared.loading(), "the load ended");
    let rack = crate::lock(&params.shared.rack);
    let part = rack.as_ref().unwrap().parts()[0].as_ref();
    assert!(
        part.is_some(),
        "the part is in: {:?}",
        params.shared.view.load().reports()
    );
}

/// A load lands with no input event and no audio block: the loader thread
/// wakes the tick that installs it (the editor sat at "Reading instrument
/// 0 %" until a click ran one).
#[test]
fn a_background_load_wakes_the_tick_that_installs_it() {
    moose::core::tasks::warm_pool();
    let (params, _dsp) = activate("");
    let (tx, woke) = std::sync::mpsc::channel::<()>();
    params
        .shared
        .set_tasks(Some(moose::prelude::TaskSpawner::<Tick>::new(move |_| {
            let _ = tx.send(());
        })));
    crate::load_in_background(
        &params.shared,
        crate::lock(&params.shared.rack).as_mut().unwrap(),
    );
    // The read waits on a FIFO, so every wake before it answers is drained.
    let dir = std::env::temp_dir().join(format!("kontra-load-wake-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let slow = dir.join("slow.sfz");
    let made = std::process::Command::new("mkfifo").arg(&slow).status();
    assert!(made.unwrap().success());
    let path = slow.clone();
    params
        .shared
        .request(crate::Request::Load { part: None, path });
    // This tick hands the read to the loader.
    Tick.run(&params);
    assert!(params.shared.loading(), "the read runs on the loader");
    while woke.try_recv().is_ok() {}
    std::thread::spawn(move || {
        for _ in 0..8 {
            let _ = std::fs::write(&slow, "<region> sample=*sine key=60\n");
        }
    });
    // Only the ticks something woke run, as in a host with no input.
    let until = std::time::Instant::now() + Duration::from_secs(20);
    while params.shared.loading() {
        let left = until.saturating_duration_since(std::time::Instant::now());
        assert!(
            woke.recv_timeout(left).is_ok(),
            "the finished load woke no tick"
        );
        Tick.run(&params);
    }
    assert!(crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0].is_some());
}

fn load_ksp_ui_part(params: &KontraParams, name: &str, source: &str) {
    use kontra_host::rack::ir;
    let mut inst = ir::Instrument {
        name: name.into(),
        ..ir::Instrument::DEFAULT
    };
    inst.scripts.push(ir::Script {
        name: "main".into(),
        slot: 0,
        dialect: ir::Dialect::Ksp,
        source: source.into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    });
    let mut guard = crate::lock(&params.shared.rack);
    guard.as_mut().unwrap().load_ir(0, inst, None).unwrap();
}

/// AC3: 16 consecutive drag moves for the same continuous control collapse to
/// 1 KSP `on ui_control` invocation (latest value) while preserving button
/// press/release edges and inter-control ordering.
#[test]
fn lifecycle_drag_coalescing_collapses_16_moves_preserving_edges_and_order() {
    use kontra_ui::app::Action;
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    params.shared.open_editor();
    load_ksp_ui_part(
        &params,
        "CoalesceTest",
        "on init
            make_perfview
            declare ui_slider $s (0, 100)
            declare ui_button $btn
            declare ui_slider $other (0, 100)
            declare ui_label $log (1, 1)
            declare $s_runs := 0
            declare $btn_edges := 0
            declare $other_runs := 0
            set_text($log, \"0,0,0,0,0\")
        end on
        on ui_control ($s)
            $s_runs := $s_runs + 1
            set_text($log, $s_runs & \",\" & $s & \",\" & $btn_edges & \",\" & $other_runs & \",\" & $other)
        end on
        on ui_control ($btn)
            $btn_edges := $btn_edges + 1
            set_text($log, $s_runs & \",\" & $s & \",\" & $btn_edges & \",\" & $other_runs & \",\" & $other)
        end on
        on ui_control ($other)
            $other_runs := $other_runs + 1
            set_text($log, $s_runs & \",\" & $s & \",\" & $btn_edges & \",\" & $other_runs & \",\" & $other)
        end on",
    );
    settle(&params, &mut dsp);
    let (s_idx, btn_idx, other_idx, log_idx) = {
        let guard = crate::lock(&params.shared.rack);
        let widgets = &guard.as_ref().unwrap().parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree()
            .widgets;
        (
            widgets.iter().position(|w| w.name == "$s").unwrap(),
            widgets.iter().position(|w| w.name == "$btn").unwrap(),
            widgets.iter().position(|w| w.name == "$other").unwrap(),
            widgets.iter().position(|w| w.name == "$log").unwrap(),
        )
    };
    let send = |widget: usize, value: f64| {
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: Action::Control {
                part: 0,
                widget,
                cell: None,
                value,
                keys: Default::default(),
            },
            seq: 0,
        })
    };
    // 16 rapid drag moves for $s -> should collapse to 1 call with value 16.
    for v in 1..=16 {
        send(s_idx, f64::from(v));
    }
    // Button press + release -> BOTH edges must survive (2 calls).
    send(btn_idx, 1.0);
    send(btn_idx, 0.0);
    // 4 rapid moves for $other -> should collapse to 1 call with value 40.
    for v in [10.0, 20.0, 30.0, 40.0] {
        send(other_idx, v);
    }
    // 2 trailing moves for $s -> separate burst after $other, 1 call with value 60.
    send(s_idx, 50.0);
    let last_seq = send(s_idx, 60.0);

    // One Tick + one audio block + one Tick completes the round-trip.
    Tick.run(&params);
    block(&params, &mut dsp, &[]);
    Tick.run(&params);

    let guard = crate::lock(&params.shared.rack);
    let view = guard.as_ref().unwrap().parts()[0]
        .as_ref()
        .unwrap()
        .view
        .as_ref()
        .unwrap();
    assert_eq!(
        view.applied_seq, last_seq,
        "final coalesced seq must be echoed back by audio"
    );
    assert_eq!(
        view.tree().widgets[log_idx].text,
        "2,60,2,1,40",
        "expected 2 $s runs (16 collapsed + 2 collapsed), value 60, 2 $btn edges, 1 $other run (4 collapsed), value 40"
    );
}

/// AC1: Event-driven `Kontra::process` wakes `Tick` immediately after audio
/// processes a UI control (0 ms poll wait), uses only 2 Hz (500 ms) CPU-meter
/// housekeeping when the editor is open and idle (never 20 Hz polling), and
/// spawns 0 ticks when the editor is closed and idle.
#[test]
fn lifecycle_audio_wakes_tick_immediately_on_drag_and_stays_quiet_when_idle() {
    use std::sync::mpsc;
    moose::core::tasks::warm_pool();
    let (params, mut dsp) = activate(&Saved::new(Vec::new()).write());
    params.shared.open_editor();
    load_ksp_ui_part(
        &params,
        "WakeTest",
        "on init
            make_perfview
            declare ui_slider $s (0, 100)
            make_persistent($s)
        end on",
    );
    settle(&params, &mut dsp);

    let (tx, rx) = mpsc::channel();
    let spawner: moose::prelude::TaskSpawner<Tick> = moose::prelude::TaskSpawner::new(move |_| {
        let _ = tx.send(());
    });
    let any_tasks = moose::core::tasks::AnyTaskSpawner::new(&spawner);
    let list = EventList::with_capacity(16);
    let mut channels = vec![vec![0.0f32; BLOCK]; 2 * crate::OUTPUTS];
    let run_block = |dsp: &mut Dsp, params: &KontraParams, channels: &mut [Vec<f32>]| {
        let mut outs: Vec<&mut [f32]> = channels.iter_mut().map(Vec::as_mut_slice).collect();
        let mut buffer = AudioBuffer::from_slices_checked(&[], &mut outs, BLOCK);
        let transport = TransportInfo::default();
        let mut out_events = EventList::with_capacity(16);
        let mut cx = ProcessContext::new(&transport, RATE, BLOCK, &mut out_events)
            .with_process_mode(ProcessMode::Offline)
            .with_tasks(&any_tasks);
        <Kontra as Plugin>::process(dsp, params, &mut buffer, &list, &mut cx);
    };
    // Drain any initial wake.
    run_block(&mut dsp, &params, &mut channels);
    Tick.run(&params);
    while rx.try_recv().is_ok() {}

    // 100 idle audio blocks (~1.07 s @ 512/48k) with editor open:
    // 2 Hz housekeeping (~2 ticks) for live CPU/Peak meter decay, never 20 Hz polling.
    let mut open_idle_ticks = 0usize;
    for b in 0..100 {
        run_block(&mut dsp, &params, &mut channels);
        // Under optimized profiles (dsp-dev), 100 empty blocks finish faster than
        // the background task pool worker thread can deliver a coalesced Tick.
        if (b == 50 || b == 99)
            && rx
                .recv_timeout(std::time::Duration::from_millis(50))
                .is_ok()
        {
            open_idle_ticks += 1;
        }
        while rx.try_recv().is_ok() {
            open_idle_ticks += 1;
        }
    }
    assert!(
        (1..=3).contains(&open_idle_ticks),
        "100 idle blocks (~1.07 s) with editor open should fire 2 Hz housekeeping (1..=3 ticks), got {open_idle_ticks}"
    );

    // 100 idle audio blocks with editor closed -> 0 Tick wakes!
    params.shared.shown.store(false, Ordering::Release);
    for i in 0..100 {
        run_block(&mut dsp, &params, &mut channels);
        assert!(
            rx.try_recv().is_err(),
            "closed-editor idle block {i} must not wake Tick"
        );
    }
    params.shared.open_editor();
    run_block(&mut dsp, &params, &mut channels);
    Tick.run(&params);
    while rx.try_recv().is_ok() {}

    // One UI slider move -> single audio block wakes Tick immediately!
    params.shared.request_ui(crate::editor::Edit {
        slot: Some(0),
        action: kontra_ui::app::Action::Control {
            part: 0,
            widget: 0,
            cell: None,
            value: 42.0,
            keys: Default::default(),
        },
        seq: 0,
    });
    Tick.run(&params);
    run_block(&mut dsp, &params, &mut channels);
    assert!(
        rx.recv_timeout(std::time::Duration::from_millis(500))
            .is_ok(),
        "audio block returning LookFrame for drag MUST wake Tick immediately"
    );
}

/// Regression: opening a DAW project without ever opening the KONTRA editor
/// must still wake `Tick` and restore saved parts in both host callback orders
/// (`restore` before `activate`, `activate` before `restore`), and across a
/// sample-rate change that rebuilds the rack.
#[test]
fn project_load_restores_parts_without_opening_editor() {
    use std::sync::mpsc;

    moose::core::tasks::warm_pool();
    let dir = std::env::temp_dir().join(format!("kontra-headless-restore-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sfz = dir.join("tone.sfz");
    std::fs::write(&sfz, "<region> sample=*sine key=60\n").unwrap();

    let saved = Saved::new(vec![SavedPart::new(
        0,
        sfz.clone(),
        kontra_host::rack::Mix::DEFAULT,
    )])
    .write();

    // Case 1: Host calls load_state (`restore`) BEFORE `activate`, editor never opened.
    {
        let (tx, rx) = mpsc::channel();
        let spawner: moose::prelude::TaskSpawner<Tick> =
            moose::prelude::TaskSpawner::new(move |_| {
                let _ = tx.send(());
            });
        let any_tasks = moose::core::tasks::AnyTaskSpawner::new(&spawner);
        let init_cx = moose::prelude::InitContext::new(Some(any_tasks));

        let params = KontraParams::new();
        assert!(!params.shared.shown.load(Ordering::Acquire));
        *params.saved.write().unwrap() = saved.clone();
        params.restore();

        let mut dsp =
            <Kontra as Plugin>::activate(&params, &AudioConfig::new(RATE, BLOCK), &init_cx)
                .expect("activate succeeds");
        assert!(
            rx.recv_timeout(Duration::from_millis(500)).is_ok(),
            "activate must wake Tick for pending restore even when editor is closed"
        );
        Tick.run(&params);
        assert!(
            crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0].is_some(),
            "part must be loaded without opening editor (restore -> activate)"
        );
        let audio = block(&params, &mut dsp, &[note(true, 60)]);
        assert!(
            audio.iter().any(|&s| s.abs() > 1e-4),
            "headless restored part must produce audio"
        );
    }

    // Case 2: Host calls `activate` BEFORE load_state (`restore`), editor never opened.
    {
        let (tx, rx) = mpsc::channel();
        let spawner: moose::prelude::TaskSpawner<Tick> =
            moose::prelude::TaskSpawner::new(move |_| {
                let _ = tx.send(());
            });
        let any_tasks = moose::core::tasks::AnyTaskSpawner::new(&spawner);
        let init_cx = moose::prelude::InitContext::new(Some(any_tasks));

        let params = KontraParams::new();
        let dsp = <Kontra as Plugin>::activate(&params, &AudioConfig::new(RATE, BLOCK), &init_cx)
            .expect("activate succeeds");
        // Empty fresh instance with closed editor should not wake Tick needlessly.
        assert!(
            rx.try_recv().is_err(),
            "fresh empty headless instance must not spuriously wake Tick"
        );

        *params.saved.write().unwrap() = saved;
        params.restore();
        assert!(
            rx.recv_timeout(Duration::from_millis(500)).is_ok(),
            "restore must wake Tick immediately even when editor is closed"
        );
        Tick.run(&params);
        assert!(
            crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0].is_some(),
            "part must be loaded without opening editor (activate -> restore)"
        );

        // Case 3: Sample-rate change rebuilds the rack while editor stays closed.
        while rx.try_recv().is_ok() {}
        <Kontra as Plugin>::deactivate(dsp);
        let mut dsp2 =
            <Kontra as Plugin>::activate(&params, &AudioConfig::new(44_100.0, BLOCK), &init_cx)
                .expect("reactivate at new rate succeeds");
        assert!(
            rx.recv_timeout(Duration::from_millis(500)).is_ok(),
            "sample-rate change must wake Tick to reload previous parts when editor is closed"
        );
        Tick.run(&params);
        assert!(
            crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0].is_some(),
            "part must reload after sample-rate change without opening editor"
        );
        let audio = block(&params, &mut dsp2, &[note(true, 60)]);
        assert!(
            audio.iter().any(|&s| s.abs() > 1e-4),
            "headless reloaded part must produce audio after sample-rate change"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// End-to-end kit-view click path (`Action::PartNote` -> `editor::played` ->
/// `Player::play` -> audio thread): with `Action::NoteLength(0, true)` applied,
/// a held click on a one-shot drum sustains until release and fades to silence
/// over `NOTE_LENGTH_FADE_SECONDS` on release.
#[test]
fn kit_click_sustains_while_held_and_stops_on_release_with_note_length_on() {
    use kontra_engine::{Engine, NOTE_LENGTH_FADE_SECONDS, Plan, Region, Zone};
    use kontra_host::rack::{Mix, Part};
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
    use kontra_ui::app::Action;

    let params = KontraParams::new();
    let mut dsp = <Kontra as Plugin>::activate(
        &params,
        &AudioConfig::new(RATE, BLOCK),
        &InitContext::new(None),
    )
    .expect("activate");

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let frames = 48_000u64 * 2;
    let bytes: Vec<u8> = (0..frames).flat_map(|_| 0.5f32.to_le_bytes()).collect();
    let sample = store
        .load(
            &BlobKey {
                file: "kit-click".into(),
                offset: frames,
                fmt,
            },
            Arc::new(MemSource::new(fmt, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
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
        36,
        RATE as u32,
    );
    zone.keys = 36..=36;
    zone.one_shot = true;
    let mut plan = Plan::new(vec![zone], 8);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    let engine = Engine::new(Arc::new(plan), store.client(), RATE as u32);
    let part = Part {
        editor_state: Default::default(),
        path: None,
        source: None,
        preferred_container: None,
        recall: kontra_engine::Recall::Restart,
        name: "Kit".into(),
        diagnostics: vec![],
        #[cfg(feature = "compat")]
        faces: vec![],
        mix: Mix::DEFAULT,
        solo: false,
        mute: false,
        note_length: false,
        script: Default::default(),
        plan: None,
        delays: None,
        view: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        load_overrides: Default::default(),
        modified: false,
        named: Default::default(),
        sounds: Default::default(),
        mixer: Default::default(),
    };
    {
        let mut guard = crate::lock(&params.shared.rack);
        let rack = guard.as_mut().unwrap();
        rack.install(0, Box::new(engine), part);
        crate::editor::apply(
            rack,
            crate::editor::Edit {
                slot: Some(0),
                action: Action::NoteLength(0, true),
                seq: 1,
            },
        );
    }

    let player = crate::lock(&params.shared.player).clone().unwrap();
    let nl_fade = (NOTE_LENGTH_FADE_SECONDS * RATE).round() as usize;
    let blocks_for = |n: usize| n.div_ceil(BLOCK) + 2;

    // Press: Action::PartNote { on: true } -> sustained sound across hold blocks.
    assert!(
        player.play(
            crate::editor::played(&Action::PartNote {
                part: 0,
                key: 36,
                velocity: 110,
                on: true,
            })
            .unwrap()
        )
    );
    let mut last_held = 0.0f32;
    for _ in 0..blocks_for(nl_fade * 2) {
        let out = block(&params, &mut dsp, &[]);
        last_held = out.last().copied().unwrap_or(0.0);
    }
    assert!(
        last_held.abs() > 0.2,
        "held kit click must sustain while held: {last_held}"
    );

    // Release: Action::PartNote { on: false } -> fades cleanly to silence.
    assert!(
        player.play(
            crate::editor::played(&Action::PartNote {
                part: 0,
                key: 36,
                velocity: 0,
                on: false,
            })
            .unwrap()
        )
    );
    let mut after = Vec::new();
    for _ in 0..blocks_for(nl_fade * 2) {
        after.extend(block(&params, &mut dsp, &[]));
    }
    // `block()` returns stereo-interleaved samples (2 floats per frame).
    assert!(
        after[(nl_fade + 4) * 2..].iter().all(|s| s.abs() < 1e-5),
        "released kit click must stop within {nl_fade} frames when note_length is on"
    );
}

#[test]
fn bus_layouts_expose_multi_out_and_standalone_stereo_with_consistent_topology() {
    use moose::core::{BusActivation, BusKind, BusRouting, bus_routing::bus_layouts_fit_routing};

    let layouts = Kontra::bus_layouts();
    assert_eq!(layouts.len(), 2, "multi-out + stereo standalone layouts");
    assert!(bus_layouts_fit_routing(&layouts));

    // Layout 0: 16 stereo outputs = 32 channels (default for DAWs).
    let multi = &layouts[0];
    assert_eq!(multi.total_input_channels(), 0);
    assert_eq!(multi.total_output_channels(), (crate::OUTPUTS * 2) as u32);
    assert!(multi.outputs.iter().all(|b| b.enabled));

    // Layout 1 (`STANDALONE_BUS_LAYOUT`): Stereo (st.1) = 2 channels, st.2..=st.16 disabled.
    let stereo = &layouts[crate::STANDALONE_BUS_LAYOUT];
    assert_eq!(stereo.total_input_channels(), 0);
    assert_eq!(stereo.total_output_channels(), 2);
    assert!(stereo.outputs[0].enabled);
    assert!(stereo.outputs[1..].iter().all(|b| !b.enabled));

    // VST3 topology consistency: identical bus count and Main/Sidechain kinds across all layouts.
    let kinds = |l: &BusLayout| l.outputs.iter().map(|b| b.kind).collect::<Vec<BusKind>>();
    assert_eq!(kinds(multi), kinds(stereo));
    assert_eq!(kinds(multi)[0], BusKind::Main);
    assert!(kinds(multi)[1..].iter().all(|&k| k == BusKind::Sidechain));

    // Active output mask folds inactive VST3 aux buses and stereo standalone cleanly.
    let mut stereo_routing = BusRouting::new();
    assert!(stereo_routing.push_output(2, BusActivation::Active));
    for _ in 1..crate::OUTPUTS {
        assert!(stereo_routing.push_output(0, BusActivation::Inactive));
    }
    assert_eq!(crate::active_outputs_mask(&stereo_routing, 2), 0b1);

    let mut vst3_partial = BusRouting::new();
    assert!(vst3_partial.push_output(2, BusActivation::Active));
    assert!(vst3_partial.push_output(2, BusActivation::Inactive));
    assert!(vst3_partial.push_output(2, BusActivation::Active));
    assert_eq!(crate::active_outputs_mask(&vst3_partial, 32), 0b101);

    // Fallback when routing metadata is absent (unit test / minimal host).
    let empty = BusRouting::new();
    assert_eq!(crate::active_outputs_mask(&empty, 2), 0b1);
    assert_eq!(crate::active_outputs_mask(&empty, 32), u16::MAX);

    // Non-contiguous active output routing: st.1 active (ch 0..2), st.2 omitted (0 ch, Inactive),
    // st.3 active (ch 2..4). A part on Ch 3 routed Direct to st.3 must land on host ch 2..4.
    let (params, mut dsp) = activate("");
    {
        let mut rack_guard = crate::lock(&params.shared.rack);
        let rack = rack_guard.as_mut().unwrap();
        let inst = kontra_host::rack::ir::Instrument {
            name: "Saw".into(),
            buses: vec![kontra_host::rack::ir::Bus::new("Main")],
            groups: vec![kontra_host::rack::ir::Group {
                name: "Main".into(),
                bus: 0,
                generator: Some(kontra_host::rack::ir::Generator::Oscillator {
                    wave: kontra_host::rack::ir::Wave::Saw,
                    tune_semitones: 0.0,
                    phase: 0.0,
                }),
                envelope: kontra_host::rack::ir::Envelope::GATE,
                zones: vec![kontra_host::rack::ir::Zone {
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
                    end: 0,
                    start_mod: 0,
                    loops: Vec::new(),
                    one_shot: false,
                    reverse: false,
                    mix: Vec::new(),
                    slot: 0,
                    envelopes: Vec::new(),
                }],
                ..kontra_host::rack::ir::Group::DEFAULT
            }],
            ..kontra_host::rack::ir::Instrument::DEFAULT
        };
        rack.load_ir(0, inst, None).unwrap();
        rack.set_mix(
            0,
            kontra_host::rack::Mix {
                channel: 0,
                output: 2, // Ch 3 -> st.3
                gain: 1.0,
                pan: 0.0,
                silent: false,
            },
        );
        rack.set_console_route(2, kontra_protocol::mixer::ChannelRoute::Direct);
    }
    let mut non_contig = BusRouting::new();
    assert!(non_contig.push_output(2, BusActivation::Active));
    assert!(non_contig.push_output(0, BusActivation::Inactive));
    assert!(non_contig.push_output(2, BusActivation::Active));
    assert_eq!(crate::active_outputs_mask(&non_contig, 4), 0b101);

    let mut channels = vec![vec![0.0f32; BLOCK]; 4];
    {
        let mut outs: Vec<&mut [f32]> = channels.iter_mut().map(Vec::as_mut_slice).collect();
        let mut buf = AudioBuffer::from_slices_checked(&[], &mut outs, BLOCK);
        let mut events = EventList::with_capacity(4);
        events.push(note(true, 60));
        let transport = TransportInfo::default();
        let mut out_events = EventList::with_capacity(4);
        let mut cx = ProcessContext::new(&transport, RATE, BLOCK, &mut out_events)
            .with_process_mode(ProcessMode::Offline);
        cx.bus_routing = non_contig;
        <Kontra as Plugin>::process(&mut dsp, &params, &mut buf, &events, &mut cx);
    }
    let st1_peak = channels[0]
        .iter()
        .chain(&channels[1])
        .fold(0.0f32, |m, &s| m.max(s.abs()));
    let st3_peak = channels[2]
        .iter()
        .chain(&channels[3])
        .fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        st1_peak < 1e-6,
        "st.1 (ch 0..2) must stay silent when part routes Direct to active st.3: {st1_peak}"
    );
    assert!(
        st3_peak > 0.1,
        "non-contiguous active st.3 must land in host ch 2..4 (got {st3_peak})"
    );
}

/// Regression: when a DAW (e.g. REAPER) calls `save_state` / `capture()`
/// immediately after the user tweaks an envelope in the Sound tab or Editor
/// Mode before the next audio-driven `Tick` runs, `capture()` must flush
/// pending `Request::Ui` / `Request::Edit` into the rack before serializing.
#[test]
fn capture_flushes_pending_envelope_and_edit_requests_before_saving() {
    let dir = std::env::temp_dir().join(format!(
        "kontra_capture_flush_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let wav_path = dir.join("tone.wav");
    let frames = 4800usize;
    let data_bytes = (frames * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&96_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        let s = (((i as f32 * 220.0 / 48_000.0) % 1.0 * 2.0 - 1.0) * 12_000.0) as i16;
        wav.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(&wav_path, wav).unwrap();
    let ds_path = dir.join("EnvFlush.dspreset");
    std::fs::write(
        &ds_path,
        r#"<DecentSampler minVersion="1.0.0">
  <groups attack="0.05" decay="0.1" sustain="1.0" release="1.5">
    <group name="Main" attack="0.05" decay="0.1" sustain="1.0" release="1.5">
      <sample path="tone.wav" rootNote="60" loNote="0" hiNote="127"/>
    </group>
  </groups>
</DecentSampler>"#,
    )
    .unwrap();

    let (params, _dsp) = activate("");
    {
        let mut reqs = crate::lock(&params.shared.requests);
        reqs.push(crate::QueuedRequest {
            rev: 0,
            req: crate::Request::Load {
                part: Some(0),
                path: ds_path.clone(),
            },
        });
    }
    Tick.run(&params);

    // Queue envelope edits WITHOUT calling `Tick.run` first, then invoke `capture()`.
    {
        let mut reqs = crate::lock(&params.shared.requests);
        reqs.push(crate::QueuedRequest {
            rev: 0,
            req: crate::Request::Ui(crate::editor::Edit {
                slot: Some(0),
                seq: 1,
                action: kontra_ui::app::Action::Sound {
                    part: 0,
                    group: None,
                    param: kontra_ui::app::Param::Attack,
                    value: 0.008,
                },
            }),
        });
        reqs.push(crate::QueuedRequest {
            rev: 0,
            req: crate::Request::Ui(crate::editor::Edit {
                slot: Some(0),
                seq: 2,
                action: kontra_ui::app::Action::Sound {
                    part: 0,
                    group: None,
                    param: kontra_ui::app::Param::Release,
                    value: 0.12,
                },
            }),
        });
    }
    params.capture();

    let json = params.saved.read().unwrap().clone();
    let parsed = Saved::parse(&json).expect("saved state parses");
    assert_eq!(
        parsed.parts[0].sound_edits.len(),
        2,
        "capture() must flush pending Sound envelope edits before saving: {:?}",
        parsed.parts[0].sound_edits
    );

    // Restore into a fresh plugin instance and verify 8ms attack / 120ms release survive!
    let (params2, _dsp2) = activate(&json);
    let rack2 = crate::lock(&params2.shared.rack);
    let env = rack2.as_ref().unwrap().parts()[0]
        .as_ref()
        .unwrap()
        .sounds
        .envelope(0)
        .unwrap();
    assert!(
        (env[0] - 0.008).abs() < 0.002 && (env[4] - 0.12).abs() < 0.002,
        "reopened plugin must preserve 8ms attack / 120ms release (not 50ms / 1.5s): {env:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn multi_instance_plugins_share_one_stream_store_pool() {
    let mut instances: Vec<(KontraParams, Dsp)> = (0..4).map(|_| activate("")).collect();
    for (params, _) in &instances {
        let guard = crate::lock(&params.shared.rack);
        let rack = guard.as_ref().unwrap();
        assert!(
            rack.store().shared_pool_strong_count() >= 4,
            "activated plugin instances must share StoreCore pool (got {})",
            rack.store().shared_pool_strong_count()
        );
    }
    for (_, dsp) in instances.drain(..) {
        <Kontra as Plugin>::deactivate(dsp);
    }
}

#[test]
fn pre_activate_editor_initializes_rack_loads_parts_and_adopts_or_migrates_on_activate() {
    let dir = std::env::temp_dir().join(format!(
        "kontra_pre_activate_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sfz_path = dir.join("pre_activate_tone.sfz");
    std::fs::write(&sfz_path, "<region> sample=*sine key=60\n").unwrap();

    // Case A: Editor opens and loads a part BEFORE `Kontra::activate` at matching 48 kHz rate.
    {
        let params = std::sync::Arc::new(KontraParams::new());
        assert!(!params.shared.activated.load(Ordering::Acquire));
        params.shared.open_editor();
        Tick.run(&params);

        assert!(
            crate::lock(&params.shared.rack).is_some()
                && crate::lock(&params.shared.parked).is_some(),
            "pre-activate Tick::run must lazily initialize Rack and parked RackAudio"
        );
        assert!(
            params.shared.view.is_ready(),
            "editor Snapshot must become ready before activate()"
        );

        params.shared.request(crate::Request::Load {
            part: Some(0),
            path: sfz_path.clone(),
        });
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: kontra_ui::app::Action::Volume(0, -6.0),
            seq: 0,
        });
        Tick.run(&params);

        {
            let view = params.shared.view.load();
            assert!(view.ready());
            let rack_guard = crate::lock(&params.shared.rack);
            let rack = rack_guard.as_ref().unwrap();
            assert!(rack.parts()[0].is_some(), "part loaded pre-activate");
            let gain = rack.parts()[0].as_ref().unwrap().mix.gain;
            assert!(
                (gain - 0.501_187_2).abs() < 0.01,
                "pre-activate mix applied: {gain}"
            );
        }

        // Now host activates at 48 kHz: must adopt parked RackAudio directly without losing part 0!
        let mut dsp = <Kontra as Plugin>::activate(
            &params,
            &AudioConfig::new(RATE, BLOCK),
            &InitContext::default(),
        )
        .expect("activate 48k");
        assert!(params.shared.activated.load(Ordering::Acquire));
        assert!(
            crate::lock(&params.shared.parked).is_none(),
            "activate at matching rate must adopt parked RackAudio"
        );
        let out = block(&params, &mut dsp, &[note(true, 60)]);
        assert!(
            out.iter().any(|&s| s.abs() > 1e-3),
            "adopted pre-activate part must render audio immediately on first block"
        );

        // Deactivating returns RackAudio to parked and clears `activated` so idle ticks stay live.
        <Kontra as Plugin>::deactivate(dsp);
        assert!(!params.shared.activated.load(Ordering::Acquire));
        assert!(crate::lock(&params.shared.parked).is_some());
    }

    // Case B: Editor opens and loads a part pre-activate (48 kHz), then host activates at 96 kHz.
    {
        let params = std::sync::Arc::new(KontraParams::new());
        params.shared.open_editor();
        params.shared.request(crate::Request::Load {
            part: Some(0),
            path: sfz_path.clone(),
        });
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: kontra_ui::app::Action::Pan(0, -0.5),
            seq: 0,
        });
        Tick.run(&params);
        assert!(crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0].is_some());

        let mut dsp_96k = <Kontra as Plugin>::activate(
            &params,
            &AudioConfig::new(96_000.0, BLOCK),
            &InitContext::default(),
        )
        .expect("activate 96k");
        assert!(params.shared.activated.load(Ordering::Acquire));
        assert!(
            params.shared.has_pending_work(),
            "rate-mismatch activate must queue Restore for pre-activate parts"
        );
        Tick.run(&params);

        {
            let rack_guard = crate::lock(&params.shared.rack);
            let rack = rack_guard.as_ref().unwrap();
            assert_eq!(rack.rate(), 96_000);
            let part0 = rack.parts()[0].as_ref().expect("part migrated to 96 kHz");
            assert!((part0.mix.pan - (-0.5)).abs() < 1e-4);
        }

        let mut list = EventList::with_capacity(4);
        list.push(note(true, 60));
        let mut channels = vec![vec![0.0f32; BLOCK]; 2 * crate::OUTPUTS];
        {
            let mut outs: Vec<&mut [f32]> = channels.iter_mut().map(Vec::as_mut_slice).collect();
            let mut buffer = AudioBuffer::from_slices_checked(&[], &mut outs, BLOCK);
            let transport = TransportInfo::default();
            let mut out_events = EventList::with_capacity(4);
            let mut cx = ProcessContext::new(&transport, 96_000.0, BLOCK, &mut out_events)
                .with_process_mode(ProcessMode::Offline);
            <Kontra as Plugin>::process(&mut dsp_96k, &params, &mut buffer, &list, &mut cx);
        }
        assert!(
            channels[0].iter().any(|&s| s.abs() > 1e-3),
            "migrated 96 kHz part must produce audio"
        );
        <Kontra as Plugin>::deactivate(dsp_96k);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn suspended_process_retains_optimistic_mine_edits_past_300ms_and_coalesces_pending() {
    use std::time::Instant;

    let (params, mut dsp) = activate("");
    {
        let mut guard = crate::lock(&params.shared.rack);
        let rack = guard.as_mut().unwrap();
        let mut inst = kontra_host::rack::ir::Instrument {
            name: "SuspendTest".into(),
            ..kontra_host::rack::ir::Instrument::DEFAULT
        };
        inst.scripts.push(kontra_host::rack::ir::Script {
            name: "main".into(),
            slot: 0,
            dialect: kontra_host::rack::ir::Dialect::Ksp,
            source: "on init
                make_perfview
                declare ui_knob $cutoff (0, 1000, 1)
            end on"
                .into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        });
        rack.load_ir(0, inst, None).unwrap();
    }
    settle(&params, &mut dsp);

    let knob_idx = {
        let view = params.shared.view.load();
        let rack = crate::lock(&params.shared.rack);
        drop(view);
        rack.as_ref().unwrap().parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree()
            .widgets
            .iter()
            .position(|w| w.name == "$cutoff")
            .unwrap()
    };

    // Host now suspends `process()` (`audio_epoch` stops advancing).
    let frozen_epoch = params.shared.audio_epoch.load(Ordering::Acquire);
    let mut mine = crate::editor::Mine::default();
    let t0 = Instant::now();

    // Flood 600 knob drag steps across ticks while `process()` is suspended.
    let mut last_seq = 0u64;
    for step in 1..=600u64 {
        let action = kontra_ui::app::Action::Control {
            part: 0,
            widget: knob_idx,
            cell: None,
            value: (step + 200) as f64,
            keys: Default::default(),
        };
        last_seq = params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: action.clone(),
            seq: 0,
        });
        let generation = crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0]
            .as_ref()
            .unwrap()
            .script
            .generation();
        mine.note(0, generation, last_seq, frozen_epoch, &action);
        if step % 150 == 0 {
            Tick.run(&params);
        }
    }
    Tick.run(&params);

    {
        let rack_guard = crate::lock(&params.shared.rack);
        let pending = rack_guard.as_ref().unwrap().pending_commands();
        assert!(
            pending <= 2,
            "suspended Rack pending queue must coalesce duplicate knob drags (got {pending})"
        );
    }

    // 450 ms (> 250 ms HOLD) passes with `audio_epoch` still stationary: must NOT snap back!
    {
        let view = params.shared.view.load();
        let released = mine.prune(
            &view.parts,
            view.applied,
            frozen_epoch,
            t0 + Duration::from_millis(450),
        );
        assert!(
            released.is_empty(),
            "optimistic edit must not expire at 450 ms while audio_epoch is stationary"
        );
    }

    // Resume `process()` for 2 blocks + Tick: audio thread executes coalesced move and ACKs `last_seq`.
    settle(&params, &mut dsp);
    let resumed_epoch = params.shared.audio_epoch.load(Ordering::Acquire);
    assert!(resumed_epoch >= frozen_epoch + 2);
    {
        let view = params.shared.view.load();
        let released = mine.prune(
            &view.parts,
            view.applied,
            resumed_epoch,
            t0 + Duration::from_millis(500),
        );
        assert_eq!(
            released,
            [(0, knob_idx)],
            "audio ACK releases optimistic hold"
        );
    }

    // Also verify unacknowledged fallback timer starts ONLY after `audio_epoch` advances >= 2
    // and prunes cleanly once 250 ms elapses after that advance.
    let generation = crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0]
        .as_ref()
        .unwrap()
        .script
        .generation();
    let synthetic_seq = last_seq + 500;
    mine.note(
        0,
        generation,
        synthetic_seq,
        resumed_epoch,
        &kontra_ui::app::Action::Control {
            part: 0,
            widget: knob_idx,
            cell: None,
            value: 999.0,
            keys: Default::default(),
        },
    );
    {
        let view = params.shared.view.load();
        // Stationary for 400 ms: still held.
        assert!(
            mine.prune(
                &view.parts,
                synthetic_seq,
                resumed_epoch,
                t0 + Duration::from_millis(900),
            )
            .is_empty()
        );
        // Advance `audio_epoch` by 2 blocks at t = +1000 ms: starts 250 ms timer.
        let t_resumed2 = t0 + Duration::from_millis(1_000);
        assert!(
            mine.prune(&view.parts, synthetic_seq, resumed_epoch + 2, t_resumed2)
                .is_empty()
        );
        assert!(
            mine.prune(
                &view.parts,
                synthetic_seq,
                resumed_epoch + 3,
                t_resumed2 + Duration::from_millis(120),
            )
            .is_empty()
        );
        let pruned = mine.prune(
            &view.parts,
            synthetic_seq,
            resumed_epoch + 4,
            t_resumed2 + Duration::from_millis(260),
        );
        assert_eq!(
            pruned,
            [(0, knob_idx)],
            "must prune once audio_epoch advanced >= 2 and 250 ms elapsed"
        );
    }

    <Kontra as Plugin>::deactivate(dsp);
}

#[test]
fn export_report_creates_missing_parent_directories() {
    let dir = std::env::temp_dir().join(format!(
        "kontra_export_report_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let report_path = dir.join("nested").join("logs").join("kontra-report.txt");
    crate::editor::write_diagnostics_report(&report_path, "KONTRA Diagnostics Report\nOK\n")
        .expect("creates missing parent dirs and writes report");
    let body = std::fs::read_to_string(&report_path).unwrap();
    assert!(body.contains("KONTRA Diagnostics Report"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn standalone_tempo_override_drives_groove_time_without_changing_daw_tempo() {
    let shared = crate::Shared::default();
    // A DAW host's tempo wins while the runner is a host plug-in.
    shared.standalone.store(false, Ordering::Relaxed);
    shared.set_manual_bpm(150.0);
    assert_eq!(shared.effective_tempo(128.0), 128.0);
    assert_eq!(shared.host_bpm(), 128.0);
    // In the standalone runner the UI BPM is what scripts' ticks_to_ms/wait see.
    shared.standalone.store(true, Ordering::Relaxed);
    assert_eq!(shared.effective_tempo(128.0), 150.0);
    assert_eq!(shared.host_bpm(), 128.0);
    shared.set_manual_bpm(96.0);
    assert_eq!(shared.effective_tempo(128.0), 96.0);
    // Without a manual override the standalone follows its transport (--bpm).
    let fresh = crate::Shared::default();
    fresh.standalone.store(true, Ordering::Relaxed);
    assert_eq!(fresh.effective_tempo(140.0), 140.0);
    assert_eq!(fresh.manual_bpm(), 140.0);
}

#[test]
fn capture_during_inflight_load_is_bounded_and_preserves_recent_edits_roundtrip() {
    use kontra_ui::app::{Action, Param};

    let dir = std::env::temp_dir().join(format!(
        "kontra_capture_journal_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sfz_a = dir.join("part_a.sfz");
    let sfz_b = dir.join("part_b.sfz");
    std::fs::write(&sfz_a, "<region> sample=*sine key=60\n").unwrap();
    std::fs::write(&sfz_b, "<region> sample=*saw key=64\n").unwrap();

    // Start with part 0 committed in the rack and StateJournal.
    let initial = Saved::new(vec![SavedPart::new(
        0,
        sfz_a.clone(),
        kontra_host::rack::Mix::DEFAULT,
    )])
    .write();
    let (params, _dsp) = activate(&initial);
    assert!(
        crate::lock(&params.shared.rack).as_ref().unwrap().parts()[0].is_some(),
        "part 0 loaded before slow load starts"
    );

    // Case 1: Slow load holds the rack with `gate.holding = true` while user makes
    // mix, routing, note-length, sound, console, and queued Load edits.
    {
        let held = crate::lock(&params.shared.rack);
        params.shared.gate.set_holding(true);

        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: Action::Volume(0, -6.0),
            seq: 0,
        });
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: Action::Pan(0, 0.35),
            seq: 0,
        });
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: Action::Channel(0, 4),
            seq: 0,
        });
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: Action::Output(0, 3),
            seq: 0,
        });
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: Action::Mute(0, true),
            seq: 0,
        });
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: Action::NoteLength(0, true),
            seq: 0,
        });
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: Action::Sound {
                part: 0,
                group: Some(0),
                param: Param::Attack,
                value: 0.042,
            },
            seq: 0,
        });
        params.shared.request_ui(crate::editor::Edit {
            slot: None,
            action: Action::ConsoleVolume {
                channel: 0,
                db: -3.0,
            },
            seq: 0,
        });
        params.shared.request(crate::Request::Load {
            part: Some(1),
            path: sfz_b.clone(),
        });
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(1),
            action: Action::Pan(1, -0.5),
            seq: 0,
        });

        let t0 = std::time::Instant::now();
        params.capture();
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_millis(50),
            "capture() with holding slow load took {elapsed:?} (>= 50 ms)"
        );
        params.shared.gate.set_holding(false);
        drop(held);
    }

    let json = params.saved.read().unwrap().clone();
    let captured = Saved::parse(&json).expect("valid captured JSON");
    assert_eq!(
        captured.parts.len(),
        2,
        "must preserve part 0 and queued part 1 load"
    );
    let p0 = captured
        .parts
        .iter()
        .find(|p| p.part == 0)
        .expect("part 0 present");
    assert!((p0.gain - moose::prelude::db_to_linear(-6.0)).abs() < 1e-4);
    assert!((p0.pan - 0.35).abs() < 1e-4);
    assert_eq!(p0.channel, 4);
    assert_eq!(p0.output, 2);
    assert!(p0.mute);
    assert!(p0.note_length);
    assert!(
        p0.sound_edits.iter().any(|e| e.group == Some(0)
            && e.param == kontra_host::sound::Param::Attack
            && (e.value - 0.042).abs() < 1e-6),
        "pending sound edit lost: {:?}",
        p0.sound_edits
    );
    let p1 = captured
        .parts
        .iter()
        .find(|p| p.part == 1)
        .expect("part 1 present");
    assert_eq!(p1.path, sfz_b);
    assert!((p1.pan - (-0.5)).abs() < 1e-4);
    assert!(
        captured
            .console_channels
            .iter()
            .any(|c| c.index == 0 && (c.volume_db - (-3.0)).abs() < 1e-4),
        "pending console volume edit lost: {:?}",
        captured.console_channels
    );

    // Round-trip into a fresh plugin instance and verify both parts & edits restore.
    let (reloaded, _dsp2) = activate(&json);
    let rack_guard = crate::lock(&reloaded.shared.rack);
    let rack = rack_guard.as_ref().unwrap();
    let rp0 = rack.parts()[0].as_ref().expect("restored part 0");
    assert!((rp0.mix.gain - moose::prelude::db_to_linear(-6.0)).abs() < 1e-4);
    assert!((rp0.mix.pan - 0.35).abs() < 1e-4);
    assert_eq!(rp0.mix.channel, 4);
    assert_eq!(rp0.mix.output, 2);
    assert!(rp0.mute);
    assert!(rp0.note_length);
    let rp1 = rack.parts()[1].as_ref().expect("restored part 1");
    assert!((rp1.mix.pan - (-0.5)).abs() < 1e-4);
    drop(rack_guard);

    // Case 2: Rack mutex held WITHOUT `gate.holding` (e.g. wedged thread):
    // `capture()` waits at most `CAPTURE_LOCK_WAIT` (35 ms) rather than
    // deadlocking on `held` (held by this thread), and still preserves edits.
    // Allow generous OS scheduling headroom under loaded CI runners.
    {
        let held = crate::lock(&params.shared.rack);
        params.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: Action::Solo(0, true),
            seq: 0,
        });
        let t0 = std::time::Instant::now();
        params.capture();
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_millis(250),
            "capture() on non-holding contended rack took {elapsed:?} (>= 250 ms)"
        );
        drop(held);
    }
    let captured2 = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert!(
        captured2
            .parts
            .iter()
            .find(|p| p.part == 0)
            .expect("part 0")
            .solo,
        "solo edit made during contended rack must be preserved"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn capture_with_pending_load_does_not_run_tick_and_preserves_causal_order() {
    use kontra_ui::app::Action;

    let dir = std::env::temp_dir().join(format!(
        "kontra_capture_causal_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sfz_a = dir.join("old.sfz");
    let sfz_b = dir.join("new.sfz");
    std::fs::write(&sfz_a, "<region> sample=*sine key=60\n").unwrap();
    std::fs::write(&sfz_b, "<region> sample=*saw key=64\n").unwrap();

    let initial = Saved::new(vec![SavedPart::new(
        0,
        sfz_a.clone(),
        kontra_host::rack::Mix::DEFAULT,
    )])
    .write();
    let (params, _dsp) = activate(&initial);

    // Queue a replacement load on part 0 followed by a pan edit targeting the NEW part.
    params.shared.request(crate::Request::Load {
        part: Some(0),
        path: sfz_b.clone(),
    });
    params.shared.request_ui(crate::editor::Edit {
        slot: Some(0),
        action: Action::Pan(0, 0.75),
        seq: 0,
    });

    params.capture();
    // `capture()` must NOT have executed `Tick::run` synchronously, so the old
    // instrument is still in the live rack while the captured JSON records the
    // queued replacement AND the post-load pan edit in exact causal order.
    {
        let rack = crate::lock(&params.shared.rack);
        let live_path = rack.as_ref().unwrap().parts()[0]
            .as_ref()
            .and_then(|p| p.path.as_ref())
            .cloned();
        assert_eq!(
            live_path.as_deref(),
            Some(sfz_a.as_path()),
            "capture() must not run Tick synchronously to execute Request::Load"
        );
    }
    let captured = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert_eq!(captured.parts.len(), 1);
    assert_eq!(captured.parts[0].path, sfz_b);
    assert!((captured.parts[0].pan - 0.75).abs() < 1e-4);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn j2_contended_capture_with_empty_pending_still_persists_committed_base() {
    let dir = std::env::temp_dir().join(format!(
        "kontra_j2_capture_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sfz = dir.join("committed.sfz");
    std::fs::write(&sfz, "<region> sample=*sine key=60\n").unwrap();

    // Activate empty (so `params.saved` is initially empty), then load part 0
    // via `Request::Load` + `Tick.run` WITHOUT calling `capture()` yet.
    let (params, _dsp) = activate("");
    params.shared.request(crate::Request::Load {
        part: Some(0),
        path: sfz.clone(),
    });
    Tick.run(&params);
    assert!(
        crate::lock(&params.shared.state_journal).pending.is_empty(),
        "Tick.run must have consumed the Load into journal.base"
    );

    // Clear `params.saved` to simulate stale/empty host buffer before contention.
    *params.saved.write().unwrap() = String::new();

    // Hold `rack` with `gate.holding = true` and `pending` empty.
    let held = crate::lock(&params.shared.rack);
    params.shared.gate.set_holding(true);
    let t0 = std::time::Instant::now();
    params.capture();
    let elapsed = t0.elapsed();
    params.shared.gate.set_holding(false);
    drop(held);

    assert!(
        elapsed < Duration::from_millis(50),
        "capture() stalled for {elapsed:?}"
    );
    let captured = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert_eq!(captured.parts.len(), 1, "committed base must not be lost");
    assert_eq!(captured.parts[0].path, sfz);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn j4_build_rack_retains_deferred_pending_edits_across_rate_change() {
    use kontra_ui::app::Action;

    let dir = std::env::temp_dir().join(format!(
        "kontra_j4_build_rack_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sfz_a = dir.join("old.sfz");
    let sfz_b = dir.join("new.sfz");
    std::fs::write(&sfz_a, "<region> sample=*sine key=60\n").unwrap();
    std::fs::write(&sfz_b, "<region> sample=*saw key=64\n").unwrap();

    let initial = Saved::new(vec![SavedPart::new(
        0,
        sfz_a,
        kontra_host::rack::Mix::DEFAULT,
    )])
    .write();
    let (params, dsp) = activate(&initial);

    // Queue a Load followed by a Pan edit BEFORE triggering a 48k -> 96k rebuild.
    params.shared.request(crate::Request::Load {
        part: Some(0),
        path: sfz_b.clone(),
    });
    params.shared.request_ui(crate::editor::Edit {
        slot: Some(0),
        action: Action::Pan(0, 0.6),
        seq: 0,
    });

    <Kontra as Plugin>::deactivate(dsp);
    let init_cx = InitContext::new(None);
    let _dsp2 = <Kontra as Plugin>::activate(&params, &AudioConfig::new(96_000.0, BLOCK), &init_cx)
        .expect("reactivate at 96 kHz");

    assert!(
        !crate::lock(&params.shared.state_journal).pending.is_empty(),
        "build_rack must retain journal.pending entries for deferred Load + Ui edits"
    );
    params.capture();
    let captured = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert_eq!(captured.parts.len(), 1);
    assert_eq!(captured.parts[0].path, sfz_b);
    assert!((captured.parts[0].pan - 0.6).abs() < 1e-4);

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn j1_j5_coalesced_deferred_edits_do_not_leak_and_wake_tick_after_restore() {
    use kontra_ui::app::Action;
    use std::sync::mpsc;

    let dir = std::env::temp_dir().join(format!(
        "kontra_j1_j5_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fifo = dir.join("slow.nkm");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );

    let (params, _dsp) = activate("");
    let (wake_tx, wake_rx) = mpsc::channel();
    if let Some(rack) = crate::lock(&params.shared.rack).as_mut() {
        rack.load_in_background(move || {
            let _ = wake_tx.send(());
        });
    }

    // Queue an async restore whose `multi_scripts` open blocks on the FIFO so
    // `rack.has_pending_restore()` stays true across the first `Tick.run()`.
    let mut saved = Saved::new(Vec::new());
    saved.multi = Some(fifo.clone());
    *params.saved.write().unwrap() = saved.write();
    params.restore();

    // Drag ConsoleVolume 5× during the pending restore so `coalesce_queued_requests`
    // collapses all 5 entries into one `revs = [r1, r2, r3, r4, r5]`.
    for db in [-10.0, -8.0, -6.0, -4.0, -2.0] {
        params.shared.request_ui(crate::editor::Edit {
            slot: None,
            action: Action::ConsoleVolume { channel: 0, db },
            seq: 0,
        });
    }
    Tick.run(&params);
    assert!(
        crate::lock(&params.shared.rack)
            .as_ref()
            .unwrap()
            .has_pending_restore(),
        "FIFO must hold restore on background loader thread"
    );
    // J1: only the final coalesced revision (`-2.0 dB`) remains in `journal.pending`.
    assert_eq!(
        crate::lock(&params.shared.state_journal).pending.len(),
        1,
        "superseded coalesced revisions must be pruned immediately when deferred"
    );
    params.capture();
    let mid = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert!(
        mid.console_channels
            .iter()
            .any(|c| c.index == 0 && (c.volume_db - (-2.0)).abs() < 1e-4),
        "mid-restore capture must keep final -2.0 dB value, got {:?}",
        mid.console_channels
    );

    // Unblock the FIFO (empty bytes cause immediate multi_scripts parse error & finish).
    while wake_rx.try_recv().is_ok() {}
    let fifo_writer = std::thread::spawn(move || {
        let _ = std::fs::write(&fifo, b"");
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if wake_rx.recv_timeout(Duration::from_millis(20)).is_ok() {
            break;
        }
    }
    let _ = fifo_writer.join();

    // Wait until the restore job finishes and verify Tick wakes for deferred work (J5).
    params
        .shared
        .pending_tick
        .store(false, std::sync::atomic::Ordering::Release);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline
        && crate::lock(&params.shared.rack)
            .as_ref()
            .unwrap()
            .has_pending_restore()
    {
        Tick.run(&params);
        std::thread::yield_now();
    }
    assert!(
        !crate::lock(&params.shared.rack)
            .as_ref()
            .unwrap()
            .has_pending_restore()
    );
    // J5: either the follow-up wake flag fired or the deferred edit already ran
    // on the same tick after top-of-tick `finish_loads()` drained the restore.
    assert!(
        params
            .shared
            .pending_tick
            .load(std::sync::atomic::Ordering::Acquire)
            || crate::lock(&params.shared.requests).is_empty(),
        "Tick must wake itself when deferred_after_restore becomes runnable (J5)"
    );
    Tick.run(&params);
    assert!(
        crate::lock(&params.shared.state_journal).pending.is_empty(),
        "journal.pending must be empty once deferred coalesced edit runs (J1)"
    );
    params.capture();
    let final_saved = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert!(
        final_saved
            .console_channels
            .iter()
            .any(|c| c.index == 0 && (c.volume_db - (-2.0)).abs() < 1e-4),
        "final captured console volume must be -2.0 dB, got {:?}",
        final_saved.console_channels
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stale_capture_does_not_overwrite_newer_tick_base() {
    use kontra_ui::app::Action;
    use std::sync::{Arc, mpsc};

    let dir = std::env::temp_dir().join(format!(
        "kontra_base_gen_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sfz = dir.join("base.sfz");
    std::fs::write(&sfz, "<region> sample=*sine key=60\n").unwrap();

    let initial = Saved::new(vec![SavedPart::new(
        0,
        sfz,
        kontra_host::rack::Mix::DEFAULT,
    )])
    .write();
    let (params, _dsp) = activate(&initial);
    let params = Arc::new(params);
    // Ensure the initial restore has landed completely before testing the gap.
    let restore_deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < restore_deadline
        && crate::lock(&params.shared.state_journal).restore_pending
    {
        Tick.run(&params);
        std::thread::yield_now();
    }
    assert!(
        !crate::lock(&params.shared.state_journal).restore_pending,
        "initial restore must finish before capture gap test"
    );

    // Queue an edit that `capture()` itself will apply before dropping `rack`.
    params.shared.request_ui(crate::editor::Edit {
        slot: Some(0),
        action: Action::Volume(0, -3.0),
        seq: 0,
    });

    // Deterministic channel-synchronized interleaving: pause `capture()` right
    // after it drops `rack_guard` and before it locks `requests -> state_journal`,
    // while a worker thread runs `Tick::run()` to apply `Pan(0, 0.75)` and commit
    // a newer `journal.base` (pruning `Pan` from `pending`).
    let params_bg = Arc::clone(&params);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    *crate::lock(&params.shared.capture_gap_hook) = Some(Box::new(move || {
        let _ = entered_tx.send(());
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("worker must finish Tick::run within 5s");
    }));

    let worker = std::thread::spawn(move || {
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("capture() must enter gap hook within 5s");
        params_bg.shared.request_ui(crate::editor::Edit {
            slot: Some(0),
            action: Action::Pan(0, 0.75),
            seq: 0,
        });
        Tick.run(&params_bg);
        // `Tick::run()` pruned its own `Pan` revision and committed `pan = 0.75`;
        // only `capture()`'s in-flight `Volume` revision remains until `capture()` resumes.
        let (pending_len, base_pan) = {
            let j = crate::lock(&params_bg.shared.state_journal);
            (j.pending.len(), j.base.parts[0].pan)
        };
        let _ = done_tx.send(());
        assert_eq!(
            pending_len, 1,
            "Tick::run must prune Pan while leaving capture()'s unpruned Volume rev"
        );
        assert!(
            (base_pan - 0.75).abs() < 1e-4,
            "Tick::run must have committed pan=0.75 before capture() resumed, got {base_pan}"
        );
    });

    params.capture();
    worker.join().expect("worker thread panicked");
    assert!(
        crate::lock(&params.shared.state_journal).pending.is_empty(),
        "capture() must finish pruning its own applied Volume rev"
    );

    let saved = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert_eq!(saved.parts.len(), 1);
    let expected_gain = 10.0_f32.powf(-3.0 / 20.0);
    assert!(
        (saved.parts[0].gain - expected_gain).abs() < 1e-3,
        "capture()'s own -3 dB edit must survive, got gain={}",
        saved.parts[0].gain
    );
    assert!(
        (saved.parts[0].pan - 0.75).abs() < 1e-4,
        "newer Tick::run() pan=0.75 must NOT be overwritten by stale capture(), got pan={}",
        saved.parts[0].pan
    );

    // Subsequent fallback capture must still see the newer base (not stale pre-Tick snapshot).
    let journal_base_pan = crate::lock(&params.shared.state_journal).base.parts[0].pan;
    assert!(
        (journal_base_pan - 0.75).abs() < 1e-4,
        "journal.base must retain pan=0.75, got {journal_base_pan}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn overlay_preserves_edit_undo_redo_and_toggle_ab_while_rack_locked() {
    use kontra_protocol::edit::EditOp;

    let dir = std::env::temp_dir().join(format!(
        "kontra_overlay_edit_history_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sfz = dir.join("edited.sfz");
    std::fs::write(&sfz, "<region> sample=*sine key=60\n").unwrap();

    let initial = Saved::new(vec![SavedPart::new(
        0,
        sfz,
        kontra_host::rack::Mix::DEFAULT,
    )])
    .write();
    let (params, _dsp) = activate(&initial);

    let op1 = EditOp::SetInstrumentMix {
        volume_db: -4.0,
        pan: 0.25,
        tune_semitones: 0.0,
    };
    let op2 = EditOp::SetInstrumentMix {
        volume_db: -1.5,
        pan: -0.5,
        tune_semitones: 2.0,
    };

    // Hold `rack` so every `capture()` takes the non-blocking journal fallback path.
    let held = crate::lock(&params.shared.rack);
    params.shared.gate.set_holding(true);

    // Edit (tx_id=7 coalesced) -> Undo -> Redo -> ToggleAb -> ToggleAb.
    params.shared.request(crate::Request::Edit {
        part: 0,
        tx_id: 7,
        op: op1,
    });
    params.shared.request(crate::Request::Edit {
        part: 0,
        tx_id: 7,
        op: op2.clone(),
    });
    params.shared.request(crate::Request::UndoEdit(0));
    params.capture();
    let after_undo = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert!(
        after_undo.parts[0].editor_ops.is_empty(),
        "UndoEdit must pop the coalesced Edit tx, got {:?}",
        after_undo.parts[0].editor_ops
    );

    params.shared.request(crate::Request::RedoEdit(0));
    params.capture();
    let after_redo = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert_eq!(
        after_redo.parts[0].editor_ops,
        vec![op2.clone()],
        "RedoEdit must restore the coalesced EditOp on fallback capture()"
    );

    params.shared.request(crate::Request::ToggleAb(0));
    params.capture();
    let after_ab_orig = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert_eq!(
        after_ab_orig.parts[0].editor_ops,
        vec![op2.clone()],
        "ToggleAb to Original must NEVER erase committed editor_ops from DAW state"
    );

    params.shared.request(crate::Request::ToggleAb(0));
    params.capture();
    let after_ab_edit = Saved::parse(&params.saved.read().unwrap()).expect("valid JSON");
    assert_eq!(
        after_ab_edit.parts[0].editor_ops,
        vec![op2],
        "second ToggleAb must restore active editor_ops"
    );

    params.shared.gate.set_holding(false);
    drop(held);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resolve_reveal_path_resolves_virtual_containers_and_libraries_preserve_all_formats() {
    let dir = std::env::temp_dir().join(format!(
        "kontra-plugin-reveal-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let sdx_dir = dir.join("SL-Avatar");
    std::fs::create_dir_all(&sdx_dir).unwrap();
    let ufs_file = dir.join("Bank.ufs");
    let nkx_file = dir.join("Lib.nkx");
    let real_nki = dir.join("Strings.nki");
    std::fs::write(&ufs_file, b"ufs").unwrap();
    std::fs::write(&nkx_file, b"nkx").unwrap();
    std::fs::write(&real_nki, b"nki").unwrap();

    // Real file resolves to itself.
    assert_eq!(
        crate::editor::resolve_reveal_path(&real_nki.display().to_string()),
        real_nki
    );
    // Virtual UFS slash path resolves to Bank.ufs on disk.
    let virtual_ufs = format!("{}/Presets/Pads/Foo.uvip", ufs_file.display());
    assert_eq!(crate::editor::resolve_reveal_path(&virtual_ufs), ufs_file);
    // Virtual :: container paths resolve to container file on disk.
    let virtual_ufs_colon = format!("{}::Presets/Foo.uvip", ufs_file.display());
    assert_eq!(
        crate::editor::resolve_reveal_path(&virtual_ufs_colon),
        ufs_file
    );
    let virtual_nkx = format!("{}::Samples/kick.ncw", nkx_file.display());
    assert_eq!(crate::editor::resolve_reveal_path(&virtual_nkx), nkx_file);
    // Virtual Toontrack preset inside real directory resolves to SL-Avatar directory.
    let virtual_sdx = format!("{}/virtual.s20", sdx_dir.display());
    assert_eq!(crate::editor::resolve_reveal_path(&virtual_sdx), sdx_dir);

    // Every kontra_library::Format maps faithfully into app::Format without squashing to Kontakt.
    let all_pairs = [
        (
            kontra_library::Format::Kontra,
            kontra_ui::app::Format::Kontra,
        ),
        (kontra_library::Format::Sfz, kontra_ui::app::Format::Sfz),
        (kontra_library::Format::Sf2, kontra_ui::app::Format::Sf2),
        (
            kontra_library::Format::DecentSampler,
            kontra_ui::app::Format::DecentSampler,
        ),
        (
            kontra_library::Format::Hydrogen,
            kontra_ui::app::Format::Hydrogen,
        ),
        (
            kontra_library::Format::Samples,
            kontra_ui::app::Format::Samples,
        ),
        (
            kontra_library::Format::Kontakt,
            kontra_ui::app::Format::Kontakt,
        ),
        (kontra_library::Format::Uvi, kontra_ui::app::Format::Uvi),
        (
            kontra_library::Format::Toontrack,
            kontra_ui::app::Format::Toontrack,
        ),
        (kontra_library::Format::Ample, kontra_ui::app::Format::Ample),
    ];
    let mut browser = kontra_host::browser::Browser::open(None, None);
    browser.catalog.libraries = all_pairs
        .iter()
        .enumerate()
        .map(|(i, &(fmt, _))| kontra_library::Library {
            id: format!("id-{i}"),
            dir: dir.join(format!("Lib{i}")),
            name: format!("Lib{i}"),
            format: fmt,
            presets: vec![dir.join(format!("Lib{i}/Patch{i}.sfz"))],
            ..kontra_library::Library::default()
        })
        .collect();
    let ui_libs = crate::editor::libraries(&browser);
    assert_eq!(ui_libs.len(), all_pairs.len());
    for (ui_lib, &(_, expected_fmt)) in ui_libs.iter().zip(&all_pairs) {
        assert_eq!(ui_lib.format, expected_fmt);
        assert!(!ui_lib.dir.is_empty());
        assert_eq!(ui_lib.preset_paths.len(), 1);
    }

    let _ = std::fs::remove_dir_all(&dir);
}
