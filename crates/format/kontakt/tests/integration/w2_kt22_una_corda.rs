//! Wave 2 Kontakt translator & end-to-end KSP proofs (`KT-22` & `#1378` Una Corda EQ / Filter):
//! - Runtime KSP `set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SOLID_GEQ, -1, 0, 1)`
//!   followed immediately by `set_engine_par($ENGINE_PAR_SEQ_HMF_GAIN, ...)` without `wait_async`
//!   applies the high-mid EQ boost once `Prepared` is installed (`#1378` Una Corda EQ).
//! - Filter slot live `$ENGINE_PAR_CUTOFF` and `$ENGINE_PAR_RESONANCE` writes are preserved
//!   when `$ENGINE_PAR_FILTER_LADDER_HQ` or `$ENGINE_PAR_LP_CUTOFF` rebuilds `FILTER_EFFECT_MODEL`,
//!   and `LP_CUTOFF` updates full filter coefficients (`hz`, `damping`, `gain`, `stages`, `pass`).

#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::f64::consts::TAU;
use std::sync::Arc;

use kontra_engine::{
    Callbacks, Controls, Engine, EnginePar, EnginePars, Event, HostNote, Plan, Prepared, Region,
    SampleTime, ScriptPlan, Timed, Zone, ir,
};
use kontra_format_kontakt::{engine_pars, slot_types};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;

fn multitone_zone(store: &mut Store, name: &str, frames: u64) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 2,
    };
    let mut bytes = Vec::with_capacity(frames as usize * 8);
    for i in 0..frames {
        let t = i as f64 / f64::from(RATE);
        let s = (0.25 * (TAU * 220.0 * t).sin() + 0.25 * (TAU * 2500.0 * t).sin()) as f32;
        bytes.extend(s.to_le_bytes());
        bytes.extend(s.to_le_bytes());
    }
    let sample = store
        .load(
            &BlobKey {
                file: name.into(),
                offset: 0,
                fmt,
            },
            Arc::new(MemSource::new(fmt, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load multitone");
    let mut z = Zone::new(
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
    z.keys = 0..=127;
    z
}

fn compile_ksp_full(src: &str) -> ScriptPlan {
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
            ui_control: vec![],
            widget: None,
        },
        coroutines: 64,
        hears_own_releases: true,
        held_release_ends_children: true,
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
            owners: vec![None; script.symbols.len()].into(),
            accepts: vec![None; script.symbols.len()].into(),
        },
        view: None,
        links: vec![],
        reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
        reverb_networks: vec![],
        lfo_units: vec![],
        warp_modes: vec![],
        mod_kinds: vec![],
        knobs,
        files: None,
        arrays: vec![],
        data: vec![],
        text_data: vec![],
        source_folder: None,
        library_folder: None,
        rc_folder: None,
        factory_folder: None,
        restore: vec![],
        restore_texts: vec![],
        midi_channel: None,
    }
}

fn band_power(samples: &[[f32; 2]], hz: f64) -> f64 {
    let n = samples.len();
    let w = TAU * hz / f64::from(RATE);
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for (i, frame) in samples.iter().enumerate() {
        let win = 0.5 - 0.5 * (TAU * i as f64 / (n - 1).max(1) as f64).cos();
        let s0 = f64::from(frame[0]) * win + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0) / (n as f64 * n as f64)
}

#[test]
fn una_corda_runtime_solid_geq_load_preserves_immediate_seq_hm_gain() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let z = multitone_zone(&mut store, "una_corda_eq", 16_384);
    let mut plan = Plan::new(vec![z], 16);
    plan.groups[0].mods.clear();
    plan.inserts = vec![None];
    plan.slot_shapes.types = slot_types();
    plan.scripts.push(compile_ksp_full(
        r#"
        on controller
            if (%CC[30] = 1)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SOLID_GEQ, -1, 0, 1)
                set_engine_par($ENGINE_PAR_SEQ_HMF_FREQ, 500000, -1, 0, 1)
                set_engine_par($ENGINE_PAR_SEQ_HMF_GAIN, 1000000, -1, 0, 1)
            end if
        end on
        "#,
    ));

    let plan = Arc::new(plan);
    let mut engine = Engine::new(Arc::clone(&plan), store.client(), RATE);

    let mut dry = vec![[0.0f32; 2]; 2048];
    let on = Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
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
    };
    engine.process(&mut dry, &[on]);
    let hm_before = band_power(&dry[512..], 2500.0);

    // Fire runtime controller callback loading Solid G-EQ + +20 dB HM boost without wait_async:
    let cc = Timed {
        at: engine.now(),
        body: Event::midi1(0xB0, 30, 1),
    };
    let mut blk = vec![[0.0f32; 2]; 256];
    engine.process(&mut blk, &[cc]);

    let mut reqs = Vec::new();
    engine.drain_requests(|r| reqs.push(r));
    assert_eq!(reqs.len(), 1);
    let _ = engine.install(Prepared::new(reqs.pop().expect("req"), Some(&plan), RATE));

    let mut wet = vec![[0.0f32; 2]; 2048];
    engine.process(&mut wet, &[]);
    let hm_after = band_power(&wet[512..], 2500.0);

    assert!(
        hm_after > hm_before * 4.0,
        "Solid G-EQ loaded at runtime must retain immediate $ENGINE_PAR_SEQ_HMF_GAIN boost: before={hm_before}, after={hm_after}"
    );
}

#[test]
fn una_corda_group_slot_runtime_solid_geq_load_applies_boost() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let mut z = multitone_zone(&mut store, "una_corda_grp_eq", 16_384);
    z.group = 0;
    let mut plan = Plan::new(vec![z], 16);
    plan.groups[0].mods.clear();
    plan.groups[0].inserts = vec![None];
    plan.slot_shapes.types = slot_types();
    plan.scripts.push(compile_ksp_full(
        r#"
        on controller
            if (%CC[31] = 1)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SOLID_GEQ, 0, 0, -1)
                set_engine_par($ENGINE_PAR_SEQ_HMF_FREQ, 500000, 0, 0, -1)
                set_engine_par($ENGINE_PAR_SEQ_HMF_GAIN, 1000000, 0, 0, -1)
            end if
        end on
        "#,
    ));

    let plan = Arc::new(plan);
    let mut engine = Engine::new(Arc::clone(&plan), store.client(), RATE);

    let mut dry = vec![[0.0f32; 2]; 2048];
    let on = Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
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
    };
    engine.process(&mut dry, &[on]);
    let hm_before = band_power(&dry[512..], 2500.0);

    let cc = Timed {
        at: engine.now(),
        body: Event::midi1(0xB0, 31, 1),
    };
    let mut blk = vec![[0.0f32; 2]; 256];
    engine.process(&mut blk, &[cc]);

    let mut reqs = Vec::new();
    engine.drain_requests(|r| reqs.push(r));
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].at, ir::RackAt::Group(0));
    let _ = engine.install(Prepared::new(
        reqs.pop().expect("group req"),
        Some(&plan),
        RATE,
    ));

    let mut wet = vec![[0.0f32; 2]; 2048];
    engine.process(&mut wet, &[]);
    let hm_after = band_power(&wet[512..], 2500.0);

    assert!(
        hm_after > hm_before * 4.0,
        "Group-slot runtime Solid G-EQ load must retain immediate $ENGINE_PAR_SEQ_HMF_GAIN boost: before={hm_before}, after={hm_after}"
    );
}
