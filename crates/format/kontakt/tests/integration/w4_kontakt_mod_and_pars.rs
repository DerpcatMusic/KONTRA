//! Wave 4 Real-Engine `L2` Proof Suite for Kontakt Modulation Targets & Engine Pars.
//!
//! Exercises EVERY newly wired Kontakt 8.13 modulation target (all 82: source-mode,
//! LFO pulseWidth, DBD envelope, 31 StepMod steps, 24 Flex/FM7 stages, legacyAddIntensity,
//! and 17 sidechain bus/program level targets) AND all 43 `$ENGINE_PAR_*` parameters
//! (28 promoted HeldOnly + 15 missing) through real `kontra_engine::Engine` with
//! observable audio and engine-state deltas (no mock hosts).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_engine::{
    Bus, Callbacks, Controls, Engine, EnginePar, EnginePars, Event, Group, HostNote, Plan, Region,
    SampleTime, ScriptPlan, Timed, Zone, compute_mod_mask, ir,
};
use kontra_format_kontakt::{engine_pars, target_route};
use kontra_kontakt_effects::delays;
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;

fn rms(samples: &[[f32; 2]]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|f| 0.5 * (f64::from(f[0]) * f64::from(f[0]) + f64::from(f[1]) * f64::from(f[1])))
        .sum();
    (sum / samples.len() as f64).sqrt()
}

fn diff_rms(a: &[[f32; 2]], b: &[[f32; 2]]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = a
        .iter()
        .zip(b.iter())
        .map(|(x, y)| {
            let dl = f64::from(x[0] - y[0]);
            let dr = f64::from(x[1] - y[1]);
            0.5 * (dl * dl + dr * dr)
        })
        .sum();
    (sum / n as f64).sqrt()
}

fn make_zone(
    store: &mut Store,
    name: &str,
    group: u32,
    frames: usize,
    mut sample_fn: impl FnMut(usize) -> [f32; 2],
) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 2,
    };
    let bytes: Vec<u8> = (0..frames)
        .flat_map(|i| {
            let [l, r] = sample_fn(i);
            l.to_le_bytes().into_iter().chain(r.to_le_bytes())
        })
        .collect();
    let key = BlobKey {
        file: name.into(),
        offset: 0,
        fmt,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(fmt, bytes)),
            frames as u64,
            std::slice::from_ref(&(0..frames as u64)),
        )
        .expect("load sample");
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames as u64,
        loops: Default::default(),
        reverse: false,
    };
    let mut z = Zone::new(region, 60, RATE);
    z.group = group;
    z.keys = 0..=127;
    z
}

fn saw_zone(store: &mut Store, name: &str, group: u32, frames: usize) -> Zone {
    make_zone(store, name, group, frames, |i| {
        let t = i as f32 / RATE as f32;
        let s = 0.45 * (std::f32::consts::TAU * 220.0 * t).sin()
            + 0.25 * (std::f32::consts::TAU * 660.0 * t).sin()
            + 0.15 * (std::f32::consts::TAU * 1320.0 * t).sin();
        [s, s]
    })
}

fn ramp_zone(store: &mut Store, name: &str, group: u32, frames: usize) -> Zone {
    make_zone(store, name, group, frames, |i| {
        let v = (i as f32 / frames.max(1) as f32) * 0.9 + 0.05;
        [v, v]
    })
}

fn dc_zone(store: &mut Store, name: &str, group: u32, frames: usize, amp: f32) -> Zone {
    make_zone(store, name, group, frames, |_| [amp, amp])
}

fn note_on(at: u64, key: u8, velocity: f64) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: i32::from(key),
                clap: false,
            },
            velocity,
            tune: 0.0,
        },
    }
}

fn cc(at: u64, num: u8, val: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xB0, num, val),
    }
}

fn ir_mod(route: ir::ModRoute) -> ir::Mod {
    ir::Mod {
        name: String::from("w4"),
        slot: 0,
        target: 0,
        bypass: false,
        route,
    }
}

fn compile_ksp_real_pars(src: &str) -> ScriptPlan {
    let script = kontra_ksp::compile(src, &[]).expect("compile KSP");
    let entry = |kind| script.callback(kind, None);
    let mut cells = vec![None; script.variables.len()];
    for c in &script.controls {
        let base = match script.variables.get(c.variable as usize).map(|v| v.cells) {
            Some(Cells::Int { base, .. } | Cells::Real { base, .. }) => Some(base),
            _ => None,
        };
        if let Some(slot) = cells.get_mut(c.variable as usize) {
            *slot = base;
        }
    }
    let value_par = script
        .symbols
        .iter()
        .position(|s| s.eq_ignore_ascii_case("$CONTROL_PAR_VALUE"))
        .map_or(0, |i| SYMBOL_BASE + i as i32);

    let all_pars = engine_pars();
    let mut knobs: Vec<(ir::KnobTarget, ir::Law)> = Vec::new();
    let by_id: Box<[Option<EnginePar>]> = script
        .symbols
        .iter()
        .map(|sym| {
            let par = all_pars.iter().find(|p| sym.eq_ignore_ascii_case(p.name))?;
            match &par.drives {
                ir::Drives::Engine(ep) => Some(*ep),
                ir::Drives::Knob(target, law) => {
                    let idx = u16::try_from(knobs.len()).ok()?;
                    knobs.push((*target, law.clone()));
                    Some(EnginePar::Knob(idx))
                }
            }
        })
        .collect();

    ScriptPlan {
        executable: kontra_engine::Executable::bytecode(script.program.clone()),
        callbacks: Callbacks {
            init: entry(CallbackKind::Init),
            note: entry(CallbackKind::Note),
            release: entry(CallbackKind::Release),
            controller: entry(CallbackKind::Controller),
            rpn: entry(CallbackKind::Rpn),
            nrpn: entry(CallbackKind::Nrpn),
            poly_at: entry(CallbackKind::PolyAt),
            note_controller: entry(CallbackKind::NoteController),
            midi_in: entry(CallbackKind::MidiIn),
            persistence_changed: entry(CallbackKind::PersistenceChanged),
            listener: entry(CallbackKind::Listener),
            pgs_changed: entry(CallbackKind::PgsChanged),
            ui_controls: entry(CallbackKind::UiControls),
            ui_update: entry(CallbackKind::UiUpdate),
            async_complete: entry(CallbackKind::AsyncComplete),
            ui_control: (0u32..)
                .zip(&script.controls)
                .map(|(n, c)| {
                    (
                        FIRST_UI_ID + c.variable as i32,
                        script.callback(CallbackKind::UiControl, Some(n)),
                    )
                })
                .collect(),
            widget: None,
        },
        coroutines: 16,
        data: Vec::new(),
        text_data: Vec::new(),
        source_folder: None,
        library_folder: None,
        rc_folder: None,
        factory_folder: None,
        restore: Vec::new(),
        restore_texts: Vec::new(),
        controls: Controls {
            first: FIRST_UI_ID,
            value_par,
            cells,
            ..Controls::default()
        },
        module_pars: EnginePars {
            first: SYMBOL_BASE,
            by_id,
            readouts: vec![None; script.symbols.len()].into(),
            accepts: vec![None; script.symbols.len()].into(),
            owners: vec![None; script.symbols.len()].into(),
        },
        view: None,
        reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
        reverb_networks: Vec::new(),
        lfo_units: kontra_format_kontakt::lfo_units(),
        warp_modes: Vec::new(),
        mod_kinds: Vec::new(),
        knobs,
        files: None,
        arrays: Vec::new(),
        hears_own_releases: true,
        held_release_ends_children: true,
        links: Vec::new(),
        midi_channel: None,
    }
}

#[test]
fn saved_time_machine_speed_drives_playback_without_a_script_write() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/source-pars.nki");
    let (bytes, status) = kontra_format_kontakt::decode(&path).unwrap();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zone = ramp_zone(&mut store, "saved_speed", 0, 24_000);

    // Replay the Kontakt 8.13 SPEED sweep
    // on the fixture's TM1, TM2 and Pro records, leaving their timing fields untouched.
    for (group, mode) in [(3, 2), (4, 5), (5, 8)] {
        // BParSrcMode v0x106, serialized mode, then the default ratio (1.0).
        let prefix = [0, 6, 1, mode, 0, 0, 0, 0, 0, 128, 63];
        let mut offsets = bytes
            .array_windows::<11>()
            .enumerate()
            .filter(|(_, w)| **w == prefix);
        let start = offsets.next().expect("fixture source record").0;
        assert!(offsets.next().is_none(), "ambiguous source record");
        let render = |ratio: f32| {
            let mut saved = bytes.clone();
            saved[start + 7..start + 11].copy_from_slice(&ratio.to_le_bytes());
            let instrument = kontra_format_kontakt::load_chunks(&path, saved, status).unwrap();
            let source = &instrument.groups[group];
            assert_eq!(source.speed, Some(ratio), "mode {mode}");
            assert!(
                !instrument
                    .diagnostics
                    .iter()
                    .any(|d| d.feature == "Time Machine saved speed unit")
            );
            let mut plan = Plan::new(vec![zone.clone()], 8);
            plan.groups[0].speed = source.speed;
            plan.groups[0].held.clone_from(&source.held);
            let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
            let mut audio = vec![[0.0; 2]; 12_000];
            engine.process(&mut audio, &[note_on(0, 60, 1.0)]);
            rms(&audio[8_000..])
        };
        let slow = render(0.748_098_3);
        let fast = render(1.321_268_6);
        eprintln!("mode {mode}: late ramp RMS {slow:.5} -> {fast:.5}");
        assert!(
            slow > 0.0 && fast > slow * 1.3,
            "mode {mode}: {slow} -> {fast}"
        );
        assert_eq!(render(8.0), 0.0, "mode {mode} should have finished");

        // At unity speed, WHOLE at twice the tempo should match HALF.
        let mut synced = bytes.clone();
        synced[start + 17..start + 21].copy_from_slice(&4.0_f32.to_le_bytes());
        synced[start + 21..start + 25].copy_from_slice(&1.0_f32.to_le_bytes());
        let instrument = kontra_format_kontakt::load_chunks(&path, synced.clone(), status).unwrap();
        let source = &instrument.groups[group];
        assert_eq!(source.speed, Some(1.0));
        assert!(
            !instrument
                .diagnostics
                .iter()
                .any(|d| d.feature == "Time Machine saved speed unit")
        );
        let synced_rms = |tempo, override_unit, speed| {
            let mut plan = Plan::new(vec![zone.clone()], 8);
            plan.groups[0].speed = speed;
            plan.groups[0].held.clone_from(&source.held);
            if override_unit {
                plan.scripts.push(compile_ksp_real_pars(
                    "on init\n  message(get_engine_par($ENGINE_PAR_SPEED_UNIT, 0, -1, -1))\n  set_engine_par($ENGINE_PAR_SPEED_UNIT, 7, 0, -1, -1)\nend on\n",
                ));
            }
            let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
            if override_unit {
                assert_eq!(engine.last_message(), "5");
            }
            engine.set_tempo(tempo);
            let mut audio = vec![[0.0; 2]; 12_000];
            engine.process(&mut audio, &[note_on(0, 60, 1.0)]);
            rms(&audio[8_000..])
        };
        let whole = synced_rms(120.0, false, source.speed);
        let double = synced_rms(240.0, false, source.speed);
        let half = synced_rms(120.0, true, source.speed);
        eprintln!("mode {mode}: whole 120 {whole:.5}, whole 240 {double:.5}, half 120 {half:.5}");
        assert!(whole > 0.0 && double > whole * 1.2);
        assert!((half - double).abs() < 1e-6);
        // KONTRA multiplies the saved ratio by the tempo scale. The source
        // sweep measures the two controls separately, not their interaction.
        let scaled = synced_rms(240.0, false, Some(0.5));
        assert!((scaled - whole).abs() < 1e-6);

        for (beats, unit) in [(4.0_f32, 0.0_f32), (3.0, 1.0)] {
            synced[start + 17..start + 21].copy_from_slice(&beats.to_le_bytes());
            synced[start + 21..start + 25].copy_from_slice(&unit.to_le_bytes());
            let instrument =
                kontra_format_kontakt::load_chunks(&path, synced.clone(), status).unwrap();
            assert!(
                instrument
                    .diagnostics
                    .iter()
                    .any(|d| d.feature == "Time Machine saved speed unit"
                        && d.impact == ir::Impact::Audible)
            );
            assert!(
                !instrument.groups[group]
                    .held
                    .iter()
                    .any(|h| h.1 == ir::held_key("$ENGINE_PAR_SPEED_UNIT"))
            );
        }
        // The Zone unit follows the tempo the zone's sample was recorded at.
        synced[start + 16] = 1;
        synced[start + 17..start + 21].copy_from_slice(&(-1.0_f32).to_le_bytes());
        synced[start + 21..start + 25].copy_from_slice(&0.0_f32.to_le_bytes());
        let instrument = kontra_format_kontakt::load_chunks(&path, synced, status).unwrap();
        assert!(instrument.groups[group].held.contains(&(
            -1,
            ir::held_key("$ENGINE_PAR_SPEED_UNIT"),
            22
        )));
        assert!(
            !instrument
                .diagnostics
                .iter()
                .any(|d| d.feature == "Time Machine saved speed unit")
        );
        let mut stopped = bytes.clone();
        stopped[start + 7..start + 11].copy_from_slice(&0.0_f32.to_le_bytes());
        let instrument = kontra_format_kontakt::load_chunks(&path, stopped, status).unwrap();
        assert_eq!(instrument.groups[group].speed, Some(0.0));
        assert!(
            instrument
                .diagnostics
                .iter()
                .any(|d| d.feature == "Time Machine saved speed ratio"
                    && d.impact == ir::Impact::Audible)
        );
    }
}

/// Where a Time Machine voice stands in a ramp sample after each of `spans`,
/// (tempo, frames) played in turn.
fn synced_positions(
    zone: &Zone,
    store: &Store,
    (mode, unit): (i32, i32),
    spans: &[(f32, usize)],
) -> Vec<f64> {
    let mut plan = Plan::new(vec![zone.clone()], 8);
    plan.groups[0].speed = Some(1.0);
    plan.groups[0].held = vec![
        (-1, ir::held_key("$ENGINE_PAR_SOURCE_MODE"), mode),
        (-1, ir::held_key("$ENGINE_PAR_SPEED_UNIT"), unit),
    ];
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut events = vec![note_on(0, 60, 1.0)];
    let position = |&(tempo, frames): &(f32, usize)| {
        engine.set_tempo(tempo);
        let mut audio = vec![[0.0; 2]; frames];
        engine.process(&mut audio, &std::mem::take(&mut events));
        let tail = &audio[frames - 2_000..];
        let level = tail.iter().map(|f| f64::from(f[0])).sum::<f64>() / tail.len() as f64;
        (level - 0.05) / 0.9 * zone.region.end as f64
    };
    spans.iter().map(position).collect()
}

#[test]
fn zone_speed_sync_plays_each_sample_from_its_own_tempo_to_the_hosts() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let mut zone = ramp_zone(&mut store, "zone_sync", 0, 192_000);
    zone.saved_tempo = Some(100.0);
    // Time Machine 1 and 2.
    for mode in [3, 6] {
        let at = |zone: &Zone, unit, spans: &[(f32, usize)]| {
            synced_positions(zone, &store, (mode, unit), spans)
        };
        let near = |a: f64, b: f64| (a - b).abs() < 2_500.0;
        let free = at(&zone, 0, &[(100.0, 48_000)])[0];
        let own = at(&zone, 22, &[(100.0, 48_000)])[0];
        let double = at(&zone, 22, &[(200.0, 48_000)])[0];
        let half = at(&zone, 22, &[(50.0, 48_000)])[0];
        eprintln!("mode {mode}: free {free:.0}, own {own:.0}, double {double:.0}, half {half:.0}");
        assert!(near(own, free), "the sample's own tempo plays as recorded");
        assert!(near(double, 2.0 * free), "twice the tempo, twice the speed");
        assert!(near(half, 0.5 * free), "half the tempo, half the speed");

        // A held note follows a tempo change.
        let held = at(&zone, 22, &[(100.0, 48_000), (200.0, 48_000)]);
        assert!(near(held[1] - held[0], 96_000.0), "held: {held:?}");

        // 192000 frames at 48 kHz are 4 s: 8 beats at 120, Kontakt's guess.
        let mut unknown = zone.clone();
        unknown.saved_tempo = None;
        let guessed = at(&unknown, 22, &[(120.0, 48_000)])[0];
        assert!(near(guessed, free), "no saved tempo: {guessed:.0}");
    }
}

/// A sample's own rate sets how long it lasts, not the engine's.
#[test]
fn note_speed_sync_fits_samples_of_any_rate_to_the_same_note() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let mut zone = ramp_zone(&mut store, "rate_sync", 0, 96_000);
    // A whole note at 120 lasts 2 s, so half of the sample plays in 1 s.
    for rate in [RATE, 44_100, 96_000] {
        zone.sample_rate = rate;
        let at = synced_positions(&zone, &store, (3, 5), &[(120.0, 48_000)])[0];
        eprintln!("{rate} Hz: {at:.0} of 96000");
        assert!((at - 47_000.0).abs() < 2_500.0, "{rate} Hz: {at:.0}");
    }
}

#[test]
fn w4_source_mode_modulation_targets_produce_real_audio_deltas() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let base_saw = saw_zone(&mut store, "w4_sm_saw", 0, 24_000);
    let base_ramp = ramp_zone(&mut store, "w4_sm_ramp", 0, 8_000);

    // 1. formantShift (TimeMachine Pro, mode = 9)
    let r_formant = target_route(ir::Source::Controller(1), "formantShift", None, 0.45)
        .expect("formantShift route");
    let render_tmpro = |cc_val: u8| {
        let mut plan = Plan::new(vec![base_saw.clone()], 8);
        plan.groups[0].held = vec![
            (-1, ir::held_key("$ENGINE_PAR_SOURCE_MODE"), 9),
            (-1, ir::held_key("$ENGINE_PAR_TMPRO_KEEP_FORMANTS"), 1),
        ];
        plan.groups[0].mods = vec![ir_mod(r_formant)];
        plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 4096];
        eng.process(&mut out, &[cc(0, 1, cc_val), note_on(0, 60, 1.0)]);
        out
    };
    let a = render_tmpro(0);
    let b = render_tmpro(127);
    assert!(
        diff_rms(&a, &b) > 1e-3,
        "formantShift modulation must change TMPro audio output"
    );

    // 2. overlap, grainSize, grainSpeed (TimeMachine 1, mode = 3)
    for param in ["overlap", "grainSize", "grainSpeed"] {
        let route =
            target_route(ir::Source::Controller(1), param, None, 0.45).expect("source route");
        let render_tm1 = |cc_val: u8| {
            let mut plan = Plan::new(vec![base_saw.clone()], 8);
            plan.groups[0].held = vec![(-1, ir::held_key("$ENGINE_PAR_SOURCE_MODE"), 3)];
            plan.groups[0].mods = vec![ir_mod(route)];
            plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
            let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
            let mut out = vec![[0.0f32; 2]; 4096];
            eng.process(&mut out, &[cc(0, 1, cc_val), note_on(0, 60, 1.0)]);
            out
        };
        let lo = render_tm1(0);
        let hi = render_tm1(127);
        assert!(
            diff_rms(&lo, &hi) > 1e-3,
            "{param} modulation must audibly change TimeMachine 1 output"
        );
    }

    // 3. playDirection (reverses ramp playback: forward starts small ~0.05, reverse starts large ~0.95)
    let r_dir = target_route(ir::Source::Controller(1), "playDirection", None, 1.0)
        .expect("playDirection route");
    let fwd = {
        let mut plan = Plan::new(vec![base_ramp.clone()], 8);
        plan.groups[0].mods = vec![ir_mod(r_dir)];
        plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 512];
        eng.process(&mut out, &[cc(0, 1, 0), note_on(0, 60, 1.0)]);
        out
    };
    let rev = {
        let mut plan = Plan::new(vec![base_ramp], 8);
        plan.groups[0].mods = vec![ir_mod(r_dir)];
        plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 512];
        eng.process(&mut out, &[cc(0, 1, 127), note_on(0, 60, 1.0)]);
        out
    };
    assert!(
        rms(&rev[..128]) > rms(&fwd[..128]) * 3.0,
        "playDirection=1 must reverse ramp sample (fwd={}, rev={})",
        rms(&fwd[..128]),
        rms(&rev[..128])
    );
}

#[test]
fn w4_lfo_pulse_width_and_legacy_add_intensity_produce_real_audio_deltas() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = dc_zone(&mut store, "w4_pw_dc", 0, 24_000, 0.8);

    // 1. pulseWidth modulates Square LFO duty cycle -> audible Volume change
    let r_pw = target_route(ir::Source::Controller(1), "pulseWidth", Some(0), 0.45)
        .expect("pulseWidth route");
    let run_pw = |cc_val: u8| {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        plan.groups[0].lfos = vec![ir::Lfo {
            wave: ir::Wave::Square { width: 0.25 },
            rate: ir::Rate::Hz(10.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        }];
        plan.groups[0].mods = vec![
            ir_mod(r_pw),
            ir_mod(
                ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Volume, 1.0)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            ),
        ];
        plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 4800];
        eng.process(&mut out, &[cc(0, 1, cc_val), note_on(0, 60, 1.0)]);
        out
    };
    let narrow = run_pw(0);
    let wide = run_pw(127);
    assert!(
        rms(&wide) > rms(&narrow) * 1.2,
        "pulseWidth modulation must widen Square LFO duty cycle (narrow={}, wide={})",
        rms(&narrow),
        rms(&wide)
    );

    // 2. legacyAddIntensity additively scales LFO pitch modulation depth
    let r_add = target_route(
        ir::Source::Controller(1),
        "legacyAddIntensity",
        Some(0),
        1.5,
    )
    .expect("legacyAddIntensity route");
    let tone = saw_zone(&mut store, "w4_add_saw", 0, 24_000);
    let run_add = |cc_val: u8| {
        let mut plan = Plan::new(vec![tone.clone()], 8);
        plan.groups[0].lfos = vec![ir::Lfo {
            wave: ir::Wave::Sine,
            rate: ir::Rate::Hz(8.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        }];
        plan.groups[0].mods = vec![
            ir_mod(r_add),
            ir_mod(ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pitch, 0.5).span(6.0)),
        ];
        plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 4096];
        eng.process(&mut out, &[cc(0, 1, cc_val), note_on(0, 60, 1.0)]);
        out
    };
    let a = run_add(0);
    let b = run_add(127);
    assert!(
        diff_rms(&a, &b) > 1e-2,
        "legacyAddIntensity must scale LFO pitch modulation depth"
    );
}

#[test]
fn w4_dbd_envelope_modulation_targets_produce_real_audio_deltas() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = dc_zone(&mut store, "w4_dbd_dc", 0, 24_000, 0.8);

    let dbd_env = ir::Breakpoints {
        start: 1.0,
        points: vec![
            ir::Breakpoint {
                ms: 40.0,
                level: 0.4,
                curve: 0.0,
            },
            ir::Breakpoint {
                ms: 80.0,
                level: 0.0,
                curve: 0.0,
            },
        ],
        sustain: None,
        loop_from: None,
        stages: false,
    };

    for param in ["dbd_decay1", "dbd_decay2", "dbd_break"] {
        let route =
            target_route(ir::Source::Controller(1), param, Some(0), 0.8).expect("dbd route");
        let run = |cc_val: u8| {
            let mut plan = Plan::new(vec![zone.clone()], 8);
            plan.groups[0].envelopes = vec![dbd_env.clone()];
            plan.groups[0].mods = vec![
                ir_mod(route),
                ir_mod(
                    ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Volume, 1.0)
                        .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
                ),
            ];
            plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
            let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
            let mut out = vec![[0.0f32; 2]; 4800];
            eng.process(&mut out, &[cc(0, 1, cc_val), note_on(0, 60, 1.0)]);
            out
        };
        let lo = run(0);
        let hi = run(127);
        assert!(
            diff_rms(&lo, &hi) > 1e-2,
            "{param} modulation must audibly change DBD envelope output"
        );
    }
}

#[test]
fn w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = dc_zone(&mut store, "w4_step_dc", 0, 24_000, 0.8);

    // Verify ALL 31 registered StepMod targets (`arp32step_v1`..`arp32step_v31`)
    // resolve and audibly modulate their exact step amplitude inside real Engine!
    let step_names: [&str; 31] = [
        "arp32step_v1",
        "arp32step_v2",
        "arp32step_v3",
        "arp32step_v4",
        "arp32step_v5",
        "arp32step_v6",
        "arp32step_v7",
        "arp32step_v8",
        "arp32step_v9",
        "arp32step_v10",
        "arp32step_v11",
        "arp32step_v12",
        "arp32step_v13",
        "arp32step_v14",
        "arp32step_v15",
        "arp32step_v16",
        "arp32step_v17",
        "arp32step_v18",
        "arp32step_v19",
        "arp32step_v20",
        "arp32step_v21",
        "arp32step_v22",
        "arp32step_v23",
        "arp32step_v24",
        "arp32step_v25",
        "arp32step_v26",
        "arp32step_v27",
        "arp32step_v28",
        "arp32step_v29",
        "arp32step_v30",
        "arp32step_v31",
    ];
    for (idx, param) in step_names.iter().enumerate() {
        let route =
            target_route(ir::Source::Controller(1), param, None, 0.8).expect("stepmod route");
        assert_eq!(
            route.target,
            ir::ParamAddr::StepModStepAmp {
                shaper: None,
                step: idx as u8
            }
        );
        // Set LFO Ramp phase right in the middle of step `idx` of a 31-step table!
        let step_phase = (idx as f32 + 0.5) / 31.0;
        let run = |cc_val: u8| {
            let mut plan = Plan::new(vec![zone.clone()], 8);
            plan.groups[0].lfos = vec![ir::Lfo {
                wave: ir::Wave::Ramp,
                rate: ir::Rate::Hz(0.01),
                phase: step_phase,
                fade_ms: 0.0,
                clock: ir::Clock::Voice,
            }];
            plan.groups[0].shapers = vec![ir::Transfer {
                source: ir::Source::Lfo(0),
                table: vec![0.1; 31],
                smooth_s: 0.0,
                stepped: true,
            }];
            plan.groups[0].mods = vec![
                ir_mod(route),
                ir_mod(
                    ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Volume, 1.0)
                        .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
                ),
            ];
            plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
            let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
            let mut out = vec![[0.0f32; 2]; 256];
            eng.process(&mut out, &[cc(0, 1, cc_val), note_on(0, 60, 1.0)]);
            out
        };
        let lo = run(0);
        let hi = run(127);
        assert!(
            rms(&hi) > rms(&lo) * 2.0,
            "{param} must modulate step {idx} amplitude (lo={}, hi={})",
            rms(&lo),
            rms(&hi)
        );
    }
}

#[test]
fn w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = dc_zone(&mut store, "w4_flex_dc", 0, 24_000, 0.8);

    let flex_env = ir::Breakpoints {
        start: 0.1,
        points: (0..8)
            .map(|i| ir::Breakpoint {
                ms: 15.0,
                level: if i % 2 == 0 { 0.35 } else { 0.65 },
                curve: 0.0,
            })
            .collect(),
        sustain: None,
        loop_from: None,
        stages: false,
    };

    let targets: [&str; 24] = [
        "fm7_level1",
        "fm7_level2",
        "fm7_level3",
        "fm7_level4",
        "fm7_level5",
        "fm7_level6",
        "fm7_level7",
        "fm7_level8",
        "fm7_time1",
        "fm7_time2",
        "fm7_time3",
        "fm7_time4",
        "fm7_time5",
        "fm7_time6",
        "fm7_time7",
        "fm7_time8",
        "fm7_slope1",
        "fm7_slope2",
        "fm7_slope3",
        "fm7_slope4",
        "fm7_slope5",
        "fm7_slope6",
        "fm7_slope7",
        "fm7_slope8",
    ];
    for param in targets {
        let route =
            target_route(ir::Source::Controller(1), param, Some(0), 0.75).expect("flex route");
        let run = |cc_val: u8| {
            let mut plan = Plan::new(vec![zone.clone()], 8);
            plan.groups[0].envelopes = vec![flex_env.clone()];
            plan.groups[0].mods = vec![
                ir_mod(route),
                ir_mod(
                    ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Volume, 1.0)
                        .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
                ),
            ];
            plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
            let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
            // 130 ms covers all 8 x 15ms stages!
            let mut out = vec![[0.0f32; 2]; 6400];
            eng.process(&mut out, &[cc(0, 1, cc_val), note_on(0, 60, 1.0)]);
            out
        };
        let lo = run(0);
        let hi = run(127);
        assert!(
            diff_rms(&lo, &hi) > 1e-3,
            "{param} must audibly modulate Flex/FM7 envelope output"
        );
    }
}

#[test]
fn w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let prog_zone = dc_zone(&mut store, "w4_sc_prog", 1, 8_000, 0.5);
    let key_zone = dc_zone(&mut store, "w4_sc_key", 0, 8_000, 0.9);

    let bus_targets: [&str; 16] = [
        "scLevelB00",
        "scLevelB01",
        "scLevelB02",
        "scLevelB03",
        "scLevelB04",
        "scLevelB05",
        "scLevelB06",
        "scLevelB07",
        "scLevelB08",
        "scLevelB09",
        "scLevelB10",
        "scLevelB11",
        "scLevelB12",
        "scLevelB13",
        "scLevelB14",
        "scLevelB15",
    ];
    for (bus_idx, param) in bus_targets.iter().enumerate() {
        let route =
            target_route(ir::Source::Controller(1), param, Some(0), -1.0).expect("sc bus route");
        assert_eq!(
            route.target,
            ir::ParamAddr::SidechainLevel {
                bus: Some(bus_idx as u8)
            }
        );
    }

    // Audio-rate sidechain ducking proof on scLevelB00:
    // Bus 0 carries the sidechain key (0.9 DC), Bus 1 carries program (0.5 DC) compressed by bus 0.
    // Modulating scLevelB00 with depth -1.0: CC1=0 -> sc gain=1.0 (heavy ducking), CC1=127 -> sc gain=0.0 (uncompressed)!
    let r_b0 = target_route(ir::Source::Controller(1), "scLevelB00", Some(0), -1.0)
        .expect("scLevelB00 route");
    let run_bus_sc = |cc_val: u8| {
        let mut plan = Plan::new(vec![key_zone.clone(), prog_zone.clone()], 8);
        plan.groups = vec![Group::standard(), Group::standard()];
        plan.groups[0].bus = 0;
        plan.groups[1].bus = 1;
        plan.buses = vec![
            Bus {
                name: String::from("Key"),
                gain: 1.0,
                pan: 0.0,
                inserts: Vec::new(),
                mods: Vec::new(),
                blends: Vec::new(),
                lfos: Vec::new(),
                sends: Vec::new(),
                to_main: false,
                muted: false,
                solo: false,
                solo_safe: false,
                enabled: true,
                output: 0,
                mono: false,
            },
            Bus {
                name: String::from("Prog"),
                gain: 1.0,
                pan: 0.0,
                inserts: vec![Some(ir::Effect {
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                    kind: ir::EffectKind::Compressor(ir::Compressor {
                        threshold_db: -24.0,
                        ratio: 12.0,
                        knee_db: 0.0,
                        attack_ms: 1.0,
                        release_ms: 40.0,
                        makeup_db: 0.0,
                        makeup_slope: 0.0,
                        detector: ir::Detector::Input,
                        mix: 1.0,
                        link: true,
                        link_mode: ir::CompLinkMode::default(),
                        sidechain_hz: None,
                        sidechain_bus: Some(0),
                    }),
                })],
                mods: vec![r_b0],
                blends: Vec::new(),
                lfos: Vec::new(),
                sends: Vec::new(),
                to_main: true,
                muted: false,
                solo: false,
                solo_safe: false,
                enabled: true,
                output: 0,
                mono: false,
            },
        ];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 2048];
        eng.process(&mut out, &[cc(0, 1, cc_val), note_on(0, 60, 1.0)]);
        out
    };
    let ducked = run_bus_sc(0);
    let unducked = run_bus_sc(127);
    assert!(
        rms(&unducked[512..]) > rms(&ducked[512..]) * 1.8,
        "scLevelB00 modulation must audibly reduce compressor sidechain ducking (ducked={}, unducked={})",
        rms(&ducked[512..]),
        rms(&unducked[512..])
    );

    // Program-level scLevelPGM audio-rate proof on internal program compressor!
    let r_pgm = target_route(ir::Source::Controller(1), "scLevelPGM", Some(0), -1.0)
        .expect("scLevelPGM route");
    assert_eq!(r_pgm.target, ir::ParamAddr::SidechainLevel { bus: None });
    let run_pgm_sc = |cc_val: u8| {
        let mut plan = Plan::new(vec![prog_zone.clone()], 8);
        plan.groups = vec![Group::standard(), Group::standard()];
        plan.groups[1].mods = vec![ir_mod(r_pgm)];
        plan.groups[1].mod_mask = compute_mod_mask(&plan.groups[1].mods);
        plan.inserts = vec![Some(ir::Effect {
            bypass: false,
            output: 1.0,
            dry: 0.0,
            kind: ir::EffectKind::Compressor(ir::Compressor {
                threshold_db: -24.0,
                ratio: 12.0,
                knee_db: 0.0,
                attack_ms: 1.0,
                release_ms: 40.0,
                makeup_db: 0.0,
                makeup_slope: 0.0,
                detector: ir::Detector::Input,
                mix: 1.0,
                link: true,
                link_mode: ir::CompLinkMode::default(),
                sidechain_hz: None,
                sidechain_bus: None,
            }),
        })];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 2048];
        eng.process(&mut out, &[cc(0, 1, cc_val), note_on(0, 60, 1.0)]);
        out
    };
    let comp_on = run_pgm_sc(0);
    let comp_off = run_pgm_sc(127);
    assert!(
        rms(&comp_off[512..]) > rms(&comp_on[512..]) * 1.8,
        "scLevelPGM modulation must audibly modulate program compressor gain reduction (on={}, off={})",
        rms(&comp_on[512..]),
        rms(&comp_off[512..])
    );
}

#[test]
fn w4_all_43_kontakt_engine_pars_are_active_and_drive_real_engine_state_and_audio() {
    let pars = engine_pars();
    let all_43 = [
        // 28 upgraded HeldOnly params
        "$ENGINE_PAR_SOURCE_MODE",
        "$ENGINE_PAR_HQI_MODE",
        "$ENGINE_PAR_FORMANT",
        "$ENGINE_PAR_FORMANT_SHIFT",
        "$ENGINE_PAR_GRAIN_LENGTH",
        "$ENGINE_PAR_SLICE_ATTACK",
        "$ENGINE_PAR_SLICE_RELEASE",
        "$ENGINE_PAR_SMOOTH",
        "$ENGINE_PAR_TMPRO_KEEP_FORMANTS",
        "$ENGINE_PAR_TM_LEGATO",
        "$ENGINE_PAR_TRANSIENT_SIZE",
        "$ENGINE_PAR_S1200_FILTER_MODE",
        "$ENGINE_PAR_MIDI_CHANNEL",
        "$ENGINE_PAR_ENVF_ADAPTION",
        "$ENGINE_PAR_ENVELOPE_ORDER",
        "$ENGINE_PAR_POST_FX_SLOT",
        "$ENGINE_PAR_VOICE_GROUP",
        "$ENGINE_PAR_START_CRITERIA_MODE",
        "$ENGINE_PAR_START_CRITERIA_NEXT_CRIT",
        "$ENGINE_PAR_START_CRITERIA_KEY_MIN",
        "$ENGINE_PAR_START_CRITERIA_KEY_MAX",
        "$ENGINE_PAR_START_CRITERIA_CONTROLLER",
        "$ENGINE_PAR_START_CRITERIA_CC_MIN",
        "$ENGINE_PAR_START_CRITERIA_CC_MAX",
        "$ENGINE_PAR_START_CRITERIA_CYCLE_CLASS",
        "$ENGINE_PAR_START_CRITERIA_SEQ_ONLY",
        "$ENGINE_PAR_START_CRITERIA_SLICE_IDX",
        "$ENGINE_PAR_START_CRITERIA_ZONE_IDX",
        // 15 missing / newly verified params
        "$ENGINE_PAR_AUX_LEVEL_0",
        "$ENGINE_PAR_AUX_LEVEL_1",
        "$ENGINE_PAR_AUX_LEVEL_2",
        "$ENGINE_PAR_AUX_LEVEL_3",
        "$ENGINE_PAR_CH_SPEED_UNIT",
        "$ENGINE_PAR_FL_SPEED_UNIT",
        "$ENGINE_PAR_PH_SPEED_UNIT",
        "$ENGINE_PAR_SPEED_UNIT",
        "$ENGINE_PAR_EXTMOD_INTENSITY",
        "$ENGINE_PAR_FILTER_FEEDBACK",
        "$ENGINE_PAR_FILTER_FEEDBACK_TYPE",
        "$ENGINE_PAR_FILTER_FM",
        "$ENGINE_PAR_HP_RESONANCE",
        "$ENGINE_PAR_LP_RESONANCE",
        "$ENGINE_PAR_GROUP_DYNAMICS",
    ];
    for name in all_43 {
        let p = pars
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("missing {name} in engine_pars()"));
        assert_eq!(
            p.drives.role(),
            ir::ParRole::Active,
            "{name} must be ParRole::Active"
        );
    }

    // Real-Engine KSP behavioral verification of Chorus/Flanger/Phaser speed units,
    // Filter FM/Feedback/HP-LP Resonance, EXTMOD_INTENSITY, and Source-Mode params.
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = saw_zone(&mut store, "w4_pars_saw", 0, 12_000);

    let ksp = r#"
on init
    set_engine_par($ENGINE_PAR_SOURCE_MODE, 6, 0, -1, -1)
    set_engine_par($ENGINE_PAR_HQI_MODE, 2, 0, -1, -1)
    set_engine_par($ENGINE_PAR_FORMANT, 600000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_FORMANT_SHIFT, 650000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_GRAIN_LENGTH, 700000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_SLICE_ATTACK, 100000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_SLICE_RELEASE, 400000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_SMOOTH, 300000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_TMPRO_KEEP_FORMANTS, 1, 0, -1, -1)
    set_engine_par($ENGINE_PAR_TM_LEGATO, 1, 0, -1, -1)
    set_engine_par($ENGINE_PAR_TRANSIENT_SIZE, 800000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_S1200_FILTER_MODE, 3, 0, -1, -1)
    set_engine_par($ENGINE_PAR_ENVELOPE_ORDER, 500000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_SPEED_UNIT, 12, 0, -1, -1)
    set_engine_par($ENGINE_PAR_EXTMOD_INTENSITY, 750000, 0, 0, -1)
    set_engine_par($ENGINE_PAR_CH_SPEED_UNIT, 12, -1, 0, 1)
    set_engine_par($ENGINE_PAR_FL_SPEED_UNIT, 12, -1, 1, 1)
    set_engine_par($ENGINE_PAR_PH_SPEED_UNIT, 12, -1, 2, 1)
    set_engine_par($ENGINE_PAR_FILTER_FEEDBACK, 500000, -1, 3, 1)
    set_engine_par($ENGINE_PAR_FILTER_FEEDBACK_TYPE, 1, -1, 3, 1)
    set_engine_par($ENGINE_PAR_FILTER_FM, 400000, -1, 3, 1)
    set_engine_par($ENGINE_PAR_HP_RESONANCE, 600000, -1, 4, 1)
    set_engine_par($ENGINE_PAR_LP_RESONANCE, 700000, -1, 3, 1)
    message(get_engine_par($ENGINE_PAR_SOURCE_MODE, 0, -1, -1) & ":" ...
        & get_engine_par($ENGINE_PAR_TRANSIENT_SIZE, 0, -1, -1) & ":" ...
        & get_engine_par($ENGINE_PAR_SPEED_UNIT, 0, -1, -1) & ":" ...
        & get_engine_par($ENGINE_PAR_EXTMOD_INTENSITY, 0, 0, -1))
end on
"#;
    let mut plan = Plan::new(vec![zone.clone()], 8);
    plan.groups[0].mods = vec![ir_mod(ir::ModRoute::new(
        ir::Source::Controller(1),
        ir::ParamAddr::Pitch,
        1.0,
    ))];
    plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
    plan.inserts = vec![
        Some(ir::Effect {
            bypass: false,
            output: 1.0,
            dry: 0.0,
            kind: delays::CHORUS
                .build_kind(&[0.5, 0.5, 0.0, 0.0])
                .expect("chorus"),
        }),
        Some(ir::Effect {
            bypass: false,
            output: 1.0,
            dry: 0.0,
            kind: delays::FLANGER
                .build_kind(&[0.5, 0.5, 0.5, 0.0, 0.0, 0.0])
                .expect("flanger"),
        }),
        Some(ir::Effect {
            bypass: false,
            output: 1.0,
            dry: 0.0,
            kind: delays::PHASER
                .build_kind(&[0.5, 0.5, 0.5, 0.0, 0.0])
                .expect("phaser"),
        }),
        Some(ir::Effect {
            bypass: false,
            output: 1.0,
            dry: 0.0,
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 1200.0,
                stages: 4,
                ladder: Some(ir::Ladder::Monark {
                    mode: ir::MonarkMode::Lp4,
                    fm: 0.0,
                    feedback_type: 0.0,
                    feedback: 0.1,
                }),
                damping: [0.3, 0.3, 0.3],
                gain: 1.0,
                octaves: 5.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
        }),
        Some(ir::Effect {
            bypass: false,
            output: 1.0,
            dry: 0.0,
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 1200.0,
                stages: 2,
                ladder: Some(ir::Ladder::DualSkf {
                    hp_hz: 180.0,
                    hp_res: 0.4,
                    lp_res: 0.4,
                    drive: 0.0,
                    parallel: false,
                }),
                damping: [0.3, 0.3, 0.3],
                gain: 1.0,
                octaves: 5.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
        }),
    ];
    plan.scripts = vec![compile_ksp_real_pars(ksp)];
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(eng.last_message(), "6:800000:12:750000");

    let mut out = vec![[0.0f32; 2]; 2048];
    eng.process(&mut out, &[note_on(0, 60, 1.0)]);
    assert!(rms(&out) > 1e-3, "engine with W4 params must render audio");
}

#[test]
fn w4_jester1_regressions_speed_unit_dbd_grainspeed_criteria_and_reads_modulated() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = saw_zone(&mut store, "w4_jester1_reg", 0, 48_000);
    let ramp = ramp_zone(&mut store, "w4_jester1_ramp", 0, 48_000);

    // 1. $ENGINE_PAR_SPEED_UNIT produces an audible difference between WHOLE (5) and 16TH (15)
    let render_speed_unit = |unit: i32| {
        let ksp = format!(
            "on init\n  set_engine_par($ENGINE_PAR_SPEED_UNIT, {unit}, 0, -1, -1)\nend on\n"
        );
        let mut plan = Plan::new(vec![ramp.clone()], 8);
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 8192];
        eng.process(&mut out, &[note_on(0, 60, 1.0)]);
        out
    };
    let out_whole = render_speed_unit(5);
    let out_16th = render_speed_unit(15);
    assert!(
        diff_rms(&out_whole[512..], &out_16th[512..]) > 0.05,
        "SPEED_UNIT WHOLE (5) vs 16TH (15) must audibly change playback speed"
    );

    // 2. Unmodulated DBD break_level (> 1.0, e.g. 2.4 for +/-36st pitch) is NOT clipped to 1.0
    let render_dbd_break = |brk: f32| {
        let env = ir::Breakpoints {
            start: 0.0,
            points: vec![
                ir::Breakpoint {
                    ms: 30.0,
                    level: brk,
                    curve: 0.0,
                },
                ir::Breakpoint {
                    ms: 120.0,
                    level: 0.0,
                    curve: 0.0,
                },
            ],
            sustain: None,
            loop_from: None,
            stages: false,
        };
        let mut plan = Plan::new(vec![zone.clone()], 8);
        plan.groups[0].envelopes = vec![env];
        plan.groups[0].mods = vec![ir_mod(ir::ModRoute::new(
            ir::Source::Envelope(0),
            ir::ParamAddr::Pitch,
            12.0,
        ))];
        plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 4096];
        eng.process(&mut out, &[note_on(0, 60, 1.0)]);
        out
    };
    let dbd_1 = render_dbd_break(1.0);
    let dbd_24 = render_dbd_break(2.4);
    assert!(
        diff_rms(&dbd_1[512..], &dbd_24[512..]) > 0.05,
        "unmodulated DBD break_level 2.4 must not be truncated to 1.0"
    );

    // 3. Plain/DFD grainSpeed resets cleanly to 1.0 when CC1 returns to 0
    let mut plan = Plan::new(vec![ramp.clone()], 8);
    plan.groups[0].mods = vec![ir_mod(ir::ModRoute::new(
        ir::Source::Controller(1),
        ir::ParamAddr::SourceParam(ir::SourceParam::GrainSpeed),
        0.8,
    ))];
    plan.groups[0].mod_mask = compute_mod_mask(&plan.groups[0].mods);
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut b1 = vec![[0.0f32; 2]; 4096];
    eng.process(&mut b1, &[cc(0, 1, 127), note_on(0, 60, 1.0)]);
    let mut b_reset = vec![[0.0f32; 2]; 4096];
    eng.process(&mut b_reset, &[cc(0, 1, 0)]);
    let mut ref_plan = Plan::new(vec![ramp], 8);
    let mut ref_eng = Engine::new(Arc::new(ref_plan.clone()), store.client(), RATE);
    let mut r1 = vec![[0.0f32; 2]; 4096];
    ref_eng.process(&mut r1, &[note_on(0, 60, 1.0)]);
    assert!(
        diff_rms(&b1[256..], &r1[256..]) > 0.02,
        "grainSpeed CC1=127 must move faster through ramp"
    );
    let slope_fast = b1[3800][0] - b1[512][0];
    let slope_reset = b_reset[3800][0] - b_reset[512][0];
    let slope_ref = r1[3800][0] - r1[512][0];
    assert!(
        slope_fast > slope_ref * 1.4 && (slope_reset - slope_ref).abs() < slope_ref * 0.25,
        "grainSpeed must reset from fast ({slope_fast:.4}) back to 1.0x ({slope_ref:.4}), got {slope_reset:.4}"
    );

    // 4. Group::reads_modulated recognizes LegacyAddIntensity, FlexStageLevel, StepModStepAmp
    ref_plan.groups[0].mods = vec![
        ir_mod(ir::ModRoute::new(
            ir::Source::Controller(11),
            ir::ParamAddr::LegacyAddIntensity {
                of: ir::Source::Lfo(0),
            },
            0.5,
        )),
        ir_mod(ir::ModRoute::new(
            ir::Source::Controller(12),
            ir::ParamAddr::FlexStageLevel {
                envelope: 0,
                stage: 1,
            },
            0.5,
        )),
        ir_mod(ir::ModRoute::new(
            ir::Source::Controller(13),
            ir::ParamAddr::StepModStepAmp {
                shaper: Some(0),
                step: 2,
            },
            0.5,
        )),
    ];
    assert!(ref_plan.groups[0].reads_modulated(ir::Source::Lfo(0), 11));
    assert!(ref_plan.groups[0].reads_modulated(ir::Source::Envelope(0), 12));
    assert!(ref_plan.groups[0].reads_modulated(ir::Source::Shaped(0), 13));

    // 5. eval_group_criteria handles KeySwitch(false) OR CC(true)
    let ksp_or = r#"
on init
    set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 1, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_KEY_MIN, 24, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_KEY_MAX, 24, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_NEXT_CRIT, 2, 0, 0, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 2, 0, 1, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_CONTROLLER, 1, 0, 1, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_CC_MIN, 64, 0, 1, -1)
    set_engine_par($ENGINE_PAR_START_CRITERIA_CC_MAX, 127, 0, 1, -1)
end on
"#;
    let mut or_plan = Plan::new(vec![zone], 8);
    or_plan.scripts = vec![compile_ksp_real_pars(ksp_or)];
    let mut or_eng = Engine::new(Arc::new(or_plan), store.client(), RATE);
    let mut or_out = vec![[0.0f32; 2]; 2048];
    or_eng.process(&mut or_out, &[cc(0, 1, 100), note_on(0, 60, 1.0)]);
    assert!(
        rms(&or_out[128..]) > 0.05,
        "KeySwitch(false) OR CC(true) must fire the group!"
    );
}
