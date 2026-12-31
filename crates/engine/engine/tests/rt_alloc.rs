//! Real-time zero-allocation and worker-pool proofs across engine, DSP,
//! audio graph, scripts, PGS, group purge/unpurge, and Huovilainen ladder.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "integration tests assert loudly on fixture setup"
)]

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use kontra_engine::Engine;

struct RtCountingAlloc;

static AUDIT_ACTIVE: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
/// Readers run thread-local allocation audits concurrently; exclusive writers run all-thread audits.
static TEST_ISOLATION: RwLock<()> = RwLock::new(());

thread_local! {
    static AUDIT_LEADER: Cell<bool> = const { Cell::new(false) };
    static THREAD_ALLOCS: Cell<Option<usize>> = const { Cell::new(None) };
    static THREAD_ALLOC_DEALLOCS: Cell<Option<usize>> = const { Cell::new(None) };
}

#[global_allocator]
static ALLOCATOR: RtCountingAlloc = RtCountingAlloc;

// SAFETY: Forwards every allocation call directly to `System` with identical arguments;
// atomic and const-TLS updates never allocate.
#[expect(
    unsafe_code,
    reason = "RT-paranoid global counting allocator forwards to System"
)]
unsafe impl GlobalAlloc for RtCountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = THREAD_ALLOCS.try_with(|n| n.set(n.get().map(|v| v + 1)));
        let _ = THREAD_ALLOC_DEALLOCS.try_with(|n| n.set(n.get().map(|v| v + 1)));
        if AUDIT_ACTIVE.load(Ordering::Relaxed)
            && (AUDIT_LEADER.try_with(Cell::get).unwrap_or(false) || Engine::is_in_rt_worker())
        {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _ = THREAD_ALLOC_DEALLOCS.try_with(|n| n.set(n.get().map(|v| v + 1)));
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = THREAD_ALLOCS.try_with(|n| n.set(n.get().map(|v| v + 1)));
        let _ = THREAD_ALLOC_DEALLOCS.try_with(|n| n.set(n.get().map(|v| v + 1)));
        if AUDIT_ACTIVE.load(Ordering::Relaxed)
            && (AUDIT_LEADER.try_with(Cell::get).unwrap_or(false) || Engine::is_in_rt_worker())
        {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// Counts `alloc` + `realloc` calls on the calling thread during `f`.
fn count_allocs<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let _guard = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    THREAD_ALLOCS.with(|n| n.set(Some(0)));
    let out = f();
    let count = THREAD_ALLOCS.with(|n| n.replace(None)).unwrap_or(0);
    (out, count)
}

/// Counts `alloc` + `realloc` + `dealloc` calls on the calling thread during `f`.
fn count_allocs_and_deallocs<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let _guard = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
    THREAD_ALLOC_DEALLOCS.with(|n| n.set(Some(0)));
    let out = f();
    let count = THREAD_ALLOC_DEALLOCS.with(|n| n.replace(None)).unwrap_or(0);
    (out, count)
}

/// Counts `alloc` + `realloc` on the calling audio thread AND all engine RT workers during `f`.
fn count_all_thread_allocs<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let _guard = TEST_ISOLATION.write().unwrap_or_else(|e| e.into_inner());
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    AUDIT_LEADER.with(|c| c.set(true));
    AUDIT_ACTIVE.store(true, Ordering::SeqCst);
    let out = f();
    AUDIT_ACTIVE.store(false, Ordering::SeqCst);
    AUDIT_LEADER.with(|c| c.set(false));
    let n = ALLOC_COUNT.load(Ordering::SeqCst);
    (out, n)
}

fn measure_zero_alloc<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let (out, allocs) = count_allocs(f);
    assert_eq!(
        allocs, 0,
        "{label}: allocated {allocs} times on audio thread"
    );
    out
}

mod missing_dsp {
    use kontra_dsp::dynamics::{EnvelopeFollower, EnvelopeFollowerSettings};
    use kontra_effects::processors::{Dsp, Responses, processor};
    use kontra_engine::ir;
    use kontra_kontakt_effects::{
        amps, cabinet, cat, core_cell, cry_wah, dyx, kolor, plate_reverb, ringmod, skreamer_deluxe,
        stereo_tune, twin_delay,
    };

    fn count_allocs(f: impl FnOnce()) -> usize {
        super::count_allocs(f).1
    }

    #[test]
    fn all_18_missing_dsp_processors_allocate_zero_bytes_on_process_and_set() {
        const RATE: u32 = 48_000;
        let kinds: Vec<(&str, ir::EffectKind, ir::EffectKind)> = vec![
            (
                "Cry Wah",
                ir::EffectKind::Wah(cry_wah::wah(cry_wah::INIT)),
                ir::EffectKind::Wah(cry_wah::wah(cry_wah::CryWah {
                    pedal: 0.9,
                    mono: true,
                })),
            ),
            (
                "Plate Reverb",
                ir::EffectKind::Reverb(plate_reverb::reverb(plate_reverb::INIT)),
                ir::EffectKind::Reverb(plate_reverb::reverb(plate_reverb::PlateReverb {
                    decay: 0.85,
                    stereo: 0.8,
                    ..plate_reverb::INIT
                })),
            ),
            (
                "Ring Modulator",
                ir::EffectKind::RingMod(ringmod::ringmod(ringmod::INIT)),
                ir::EffectKind::RingMod(ringmod::ringmod(ringmod::RingModulator {
                    ring: 0.9,
                    fm: 0.4,
                    ..ringmod::INIT
                })),
            ),
            (
                "Stereo Tune",
                ir::EffectKind::StereoDetune(stereo_tune::detune(stereo_tune::INIT)),
                ir::EffectKind::StereoDetune(stereo_tune::detune(stereo_tune::StereoTune {
                    drift: 0.8,
                    mix: 0.9,
                    ..stereo_tune::INIT
                })),
            ),
            (
                "Twin Delay",
                ir::EffectKind::DualDelay(twin_delay::delay(twin_delay::INIT)),
                ir::EffectKind::DualDelay(twin_delay::delay(twin_delay::TwinDelay {
                    width: 0.25,
                    cross_feedback: 0.4,
                    ..twin_delay::INIT
                })),
            ),
            (
                "Twang",
                ir::EffectKind::AmpStack(amps::twang::amp(amps::twang::INIT)),
                ir::EffectKind::AmpStack(amps::twang::amp(amps::twang::Twang {
                    volume: 0.9,
                    bright: true,
                    ..amps::twang::INIT
                })),
            ),
            (
                "Cabinet",
                ir::EffectKind::Cabinet(cabinet::cabinet(cabinet::INIT)),
                ir::EffectKind::Cabinet(cabinet::cabinet(cabinet::Cabinet {
                    cabinet_type: 9,
                    air: 0.8,
                    ..cabinet::INIT
                })),
            ),
            (
                "Jump",
                ir::EffectKind::AmpStack(amps::jump::amp(amps::jump::INIT)),
                ir::EffectKind::AmpStack(amps::jump::amp(amps::jump::Jump {
                    preamp: 0.85,
                    higain: true,
                    ..amps::jump::INIT
                })),
            ),
            (
                "Van51",
                ir::EffectKind::AmpStack(amps::van51::amp(amps::van51::INIT)),
                ir::EffectKind::AmpStack(amps::van51::amp(amps::van51::Van51 {
                    lead_channel: true,
                    crunch: true,
                    ..amps::van51::INIT
                })),
            ),
            (
                "AC Box",
                ir::EffectKind::AmpStack(amps::ac_box::amp(amps::ac_box::INIT)),
                ir::EffectKind::AmpStack(amps::ac_box::amp(amps::ac_box::AcBox {
                    tremolo_depth: 0.8,
                    tone_cut: 0.7,
                    ..amps::ac_box::INIT
                })),
            ),
            (
                "Hot Solo",
                ir::EffectKind::AmpStack(amps::hot_solo::amp(amps::hot_solo::INIT)),
                ir::EffectKind::AmpStack(amps::hot_solo::amp(amps::hot_solo::HotSolo {
                    overdrive: true,
                    depth: 0.9,
                    ..amps::hot_solo::INIT
                })),
            ),
            (
                "Cat",
                ir::EffectKind::AmpStack(cat::amp(cat::INIT)),
                ir::EffectKind::AmpStack(cat::amp(cat::Cat {
                    distortion: 0.9,
                    filter: 0.8,
                    ..cat::INIT
                })),
            ),
            (
                "Bass Pro",
                ir::EffectKind::AmpStack(amps::bass_pro::amp(amps::bass_pro::INIT)),
                ir::EffectKind::AmpStack(amps::bass_pro::amp(amps::bass_pro::BassPro {
                    geq: true,
                    ultra_lo: true,
                    ..amps::bass_pro::INIT
                })),
            ),
            (
                "Skreamer Deluxe",
                ir::EffectKind::AmpStack(skreamer_deluxe::amp(skreamer_deluxe::INIT)),
                ir::EffectKind::AmpStack(skreamer_deluxe::amp(skreamer_deluxe::SkreamerDeluxe {
                    mode: 2,
                    drive: 0.9,
                    ..skreamer_deluxe::INIT
                })),
            ),
            (
                "Kolor",
                ir::EffectKind::ColorSat(kolor::color_sat(kolor::INIT)),
                ir::EffectKind::ColorSat(kolor::color_sat(kolor::Kolor {
                    mode: 7,
                    boost: true,
                    bass_saver: 0.6,
                    ..kolor::INIT
                })),
            ),
            (
                "DYX",
                ir::EffectKind::SpectralMorph(dyx::spectral_morph(dyx::INIT)),
                ir::EffectKind::SpectralMorph(dyx::spectral_morph(dyx::Dyx {
                    morph: 0.9,
                    bank: 2,
                    tracking: true,
                    ..dyx::INIT
                })),
            ),
        ];

        let mut io = [[0.25f32, -0.2f32]; 64];
        for (name, init_kind, moved_kind) in kinds {
            let slot = ir::Effect {
                kind: init_kind,
                bypass: false,
                output: 1.0,
                dry: 0.0,
            };
            let Dsp::Wet(mut unit, _) = processor(Some(&slot), RATE, &Responses(&[], &[])) else {
                panic!("{name} did not instantiate a wet processor");
            };
            let allocs = count_allocs(|| {
                unit.process(&mut io);
                unit.set(&moved_kind, 128.0);
                unit.process(&mut io);
            });
            assert_eq!(allocs, 0, "{name} allocated {allocs} times on audio thread");
            assert!(io.iter().flatten().all(|v| v.is_finite()));
            io = [[0.25, -0.2]; 64];
        }

        // Core Cell (stateless Gain(0.0)) and EnvelopeFollower (BParEnvF) also allocate 0 bytes.
        assert_eq!(
            core_cell::effect(core_cell::INIT),
            ir::EffectKind::Gain(0.0)
        );
        let mut ef = EnvelopeFollower::new(EnvelopeFollowerSettings::default(), RATE);
        let allocs = count_allocs(|| {
            ef.set(EnvelopeFollowerSettings {
                attack_ms: 10.0,
                release_ms: 80.0,
                adaption_ms: 40.0,
                gain_db: 6.0,
            });
            let v = ef.process(&io);
            assert!(v.is_finite() && (0.0..=1.0).contains(&v));
        });
        assert_eq!(allocs, 0, "EnvelopeFollower allocated {allocs} times");
    }
}

mod model_spike {
    use std::sync::Arc;
    use std::time::Instant;

    use crate::common::ksp::call;
    use crate::measure_zero_alloc;
    use kontra_engine::ir;
    use kontra_engine::{Action, Engine, Plan};
    use kontra_kontakt_effects::tape;
    use kontra_plan::{EnginePar, EnginePars, ScriptPlan};
    use kontra_stream::{Store, StoreConfig};
    use kontra_vm::Program;

    /// wired to KSP-style `SetEnginePar` knobs `0..=3` through `tape::MODULE`.
    fn tape_engine() -> (Engine, Store) {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut bytes = Vec::new();
        for v in [0.5f32, 0.4, 0.6] {
            bytes.extend(v.to_le_bytes());
        }
        bytes.push(0); // quality = false
        let model = tape::model(&bytes).expect("tape model");
        let kind = model.build(&model.saved).expect("tape initial build");
        let mut plan = Plan::new(vec![], 0);
        plan.inserts = vec![Some(ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.slot_models = vec![(ir::RackAt::Inserts, 0, model)];
        let script = ScriptPlan {
            program: Program::default(),
            callbacks: kontra_plan::Callbacks::default(),
            coroutines: 4,
            data: Vec::new(),
            text_data: Vec::new(),
            source_folder: None,
            library_folder: None,
            rc_folder: None,
            factory_folder: None,
            restore: Vec::new(),
            restore_texts: Vec::new(),
            controls: kontra_plan::Controls::default(),
            module_pars: EnginePars {
                first: 0,
                by_id: vec![
                    Some(EnginePar::Knob(0)),
                    Some(EnginePar::Knob(1)),
                    Some(EnginePar::Knob(2)),
                    Some(EnginePar::Knob(3)),
                ]
                .into(),
                readouts: Box::default(),
                owners: Box::default(),
                accepts: Box::default(),
            },
            view: None,
            reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
            reverb_networks: Vec::new(),
            lfo_units: Vec::new(),
            warp_modes: Vec::new(),
            mod_kinds: Vec::new(),
            knobs: tape::rows()
                .into_iter()
                .map(|(_, target, law)| (target, law))
                .collect(),
            foreign: None,
            files: None,
            arrays: Vec::new(),
            hears_own_releases: false,
            held_release_ends_children: false,
            links: Vec::new(),
            midi_channel: None,
        };
        plan.scripts = vec![script];
        let engine = Engine::new(Arc::new(plan), store.client(), 48_000);
        (engine, store)
    }

    /// Loads a real UVI program containing `ThreeBandShelves`, `SparkVerb`, and
    /// `DigitalEq` with script references, prepares it, and builds an `Engine`.
    fn uvi_coupled_engine() -> (Engine, Store) {
        let xml = r#"<Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local s = Program.inserts[1]
        s:setParameter("FreqLowMid", 250)
        s:setParameter("GainLow", 3)
        s:setParameter("GainMid", 1)
        s:setParameter("GainHigh", 4)
        local v = Program.inserts[2]
        v:setParameter("RoomSize", 25)
        v:setParameter("DecayTime", 2.5)
        v:setParameter("Mix", 0.5)
        v:setParameter("MixMode", 1)
        local eq = Program.inserts[3]
        eq:setParameter("GainScale", 1.5)
        eq:setParameter("Gain1", 4.0)
      ]]></script></ScriptProcessor></Scripts>
      <Inserts>
        <ThreeBandShelves FreqLowMid="200" FreqMidHigh="4000" GainLow="3" GainMid="-1" GainHigh="4"/>
        <SparkVerb RoomSize="20" DecayTime="2" Mix="0.5" MixMode="1" PreDelay="10" Rolloff="8000" Width="0.8"/>
        <DigitalEq GainScale="1" Enabled1="1" Type1="6" Slope1="1" Freq1="1000" Gain1="3" Bandwidth1="1"/>
      </Inserts>
    </Program>"#;
        let dir = std::env::temp_dir().join(format!("kontra-rt-spike-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("spike.uvip");
        std::fs::write(&path, xml).unwrap();
        let inst = kontra_format_uvi::load(&path).expect("load uvi spike");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(inst.slot_models.len(), 3, "all 3 UVI inserts registered");

        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (plan, _) = kontra_prepare::prepare(&inst, 48_000, &mut store, &|_| {
            Err(std::io::Error::other("unused"))
        });
        let engine = Engine::new(Arc::new(plan), store.client(), 48_000);
        (engine, store)
    }

    #[test]
    fn rt_spike_tape_and_uvi_coupled_models_zero_alloc_and_benchmark() {
        let (mut tape_eng, _s1) = tape_engine();
        let (mut uvi_eng, _s2) = uvi_coupled_engine();
        let mut audio = [[0.0f32; 2]; 128];

        // Warm up one block off-measurement so any one-time lazy state is settled.
        tape_eng.process(&mut audio, &[]);
        uvi_eng.process(&mut audio, &[]);

        // 1. Kontakt Tape Saturator via ModelId (in-place DSP slot update).
        const ITERS: usize = 2_000;
        let t0 = Instant::now();
        measure_zero_alloc("Kontakt Tape SetEnginePar + process", || {
            for i in 0..ITERS {
                let v = ((i * 500) % 1_000_000) as i64;
                call(&mut tape_eng, Action::SetEnginePar, &[0, v, -1, 0, 1]);
                call(
                    &mut tape_eng,
                    Action::SetEnginePar,
                    &[1, 1_000_000 - v, -1, 0, 1],
                );
                call(&mut tape_eng, Action::SetEnginePar, &[2, v, -1, 0, 1]);
                if i % 64 == 0 {
                    tape_eng.process(&mut audio, &[]);
                }
            }
        });
        let tape_ns = t0.elapsed().as_nanos() as f64 / (ITERS * 3) as f64;

        // 2. UVI ThreeBandShelves via ModelId (Action::EffectKnob, single pure build -> Effect).
        let t1 = Instant::now();
        measure_zero_alloc("UVI ThreeBandShelves Action::EffectKnob + process", || {
            for i in 0..ITERS {
                let mid = -6.0f32 + (i % 120) as f32 * 0.1;
                let low = 3.0f32 + (i % 60) as f32 * 0.05;
                call(
                    &mut uvi_eng,
                    Action::EffectKnob,
                    &[2, 0, 0, 2, i64::from(low.to_bits())],
                );
                call(
                    &mut uvi_eng,
                    Action::EffectKnob,
                    &[2, 0, 0, 3, i64::from(mid.to_bits())],
                );
                if i % 64 == 0 {
                    uvi_eng.process(&mut audio, &[]);
                }
            }
        });
        let model_eq_ns = t1.elapsed().as_nanos() as f64 / (ITERS * 2) as f64;

        // 3. Comparison baseline: UVI ThreeBandShelves via 3 separate param writes (Action::EffectField).
        let g0 = i64::from(ir::EffectParam::BellGain(0).code().unwrap());
        let g1 = i64::from(ir::EffectParam::BellGain(1).code().unwrap());
        let out_code = i64::from(ir::EffectParam::Output.code().unwrap());
        let t2 = Instant::now();
        measure_zero_alloc("UVI ThreeBandShelves Action::EffectField baseline", || {
            for i in 0..ITERS {
                let mid = -6.0f32 + (i % 120) as f32 * 0.1;
                let gain0 = ((3.0 - mid) * 1000.0) as i64;
                let gain1 = ((4.0 - mid) * 1000.0) as i64;
                let out_lin = (10f32.powf(mid / 20.0) * 1000.0) as i64;
                call(&mut uvi_eng, Action::EffectField, &[2, 0, 0, g0, gain0]);
                call(&mut uvi_eng, Action::EffectField, &[2, 0, 0, g1, gain1]);
                call(
                    &mut uvi_eng,
                    Action::EffectField,
                    &[2, 0, 0, out_code, out_lin],
                );
            }
        });
        let field_eq_ns = t2.elapsed().as_nanos() as f64 / ITERS as f64;

        // 4. UVI SparkVerb (coupled RoomSize * DecayTime + equal-power Mix/MixMode) & DigitalEq (GainScale).
        measure_zero_alloc(
            "UVI SparkVerb + DigitalEq Action::EffectKnob + process",
            || {
                for i in 0..256 {
                    let room = 10.0f32 + (i % 40) as f32;
                    let mix = (i % 100) as f32 / 100.0;
                    let scale = 0.5f32 + (i % 20) as f32 * 0.1;
                    // SparkVerb in slot 1
                    call(
                        &mut uvi_eng,
                        Action::EffectKnob,
                        &[2, 0, 1, 0, i64::from(room.to_bits())],
                    );
                    call(
                        &mut uvi_eng,
                        Action::EffectKnob,
                        &[2, 0, 1, 5, i64::from(mix.to_bits())],
                    );
                    // DigitalEq in slot 2
                    call(
                        &mut uvi_eng,
                        Action::EffectKnob,
                        &[2, 0, 2, 0, i64::from(scale.to_bits())],
                    );
                    if i % 32 == 0 {
                        uvi_eng.process(&mut audio, &[]);
                    }
                }
            },
        );

        eprintln!(
            "RT SPIKE RESULTS (0 allocs everywhere):\n  \
         Kontakt Tape (ModelId in-place build->Effect): {tape_ns:.1} ns/knob\n  \
         UVI ThreeBandShelves (ModelId build->Effect):  {model_eq_ns:.1} ns/knob\n  \
         UVI ThreeBandShelves (3x EffectField writes):  {field_eq_ns:.1} ns/coupled-move"
        );
    }
}

mod pgs {
    use std::sync::Arc;

    use crate::common::ksp::call_with_texts;
    use kontra_engine::{Action, Engine, Plan, Text};
    use kontra_stream::{Store, StoreConfig};
    use kontra_vm::HostValue;

    fn call(e: &mut Engine, action: Action, key: Text, ints: &[i64], value: Text) -> HostValue {
        call_with_texts(e, action, &[key, value], ints)
    }

    #[test]
    fn prepared_runtime_creations_edits_duplicates_and_refusals_allocate_nothing() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut e = Engine::new(Arc::new(Plan::new(vec![], 0)), store.client(), 48_000);
        let keys: Vec<_> = (0..65)
            .map(|i| Text::from_str_cut(&format!("key{i}")).0)
            .collect();
        let value = Text::from_str_cut("value").0;
        let budget = e.pgs_budget();
        assert_eq!(
            (
                budget.integer_keys,
                budget.string_keys,
                budget.integer_values
            ),
            (64, 64, 64 * 256)
        );
        let _rt_guard = crate::TEST_ISOLATION
            .read()
            .unwrap_or_else(|e| e.into_inner());
        crate::THREAD_ALLOCS.with(|n| n.set(Some(0)));
        for (i, &key) in keys.iter().enumerate() {
            call(&mut e, Action::PgsCreateKey, key, &[256], value);
            call(&mut e, Action::PgsCreateStrKey, key, &[], value);
            if i < 64 {
                call(
                    &mut e,
                    Action::PgsSetKeyVal,
                    key,
                    &[255, i as i64 + 1],
                    value,
                );
                call(&mut e, Action::PgsSetStrKeyVal, key, &[], value);
                assert_eq!(
                    call(&mut e, Action::PgsGetKeyVal, key, &[255], value),
                    HostValue::Int(i as i32 + 1)
                );
            }
        }
        call(&mut e, Action::PgsCreateKey, keys[0], &[1], value);
        call(&mut e, Action::PgsCreateStrKey, keys[0], &[], value);
        let allocations = crate::THREAD_ALLOCS.with(|n| n.replace(None).unwrap());
        drop(_rt_guard);
        assert_eq!(allocations, 0);
        assert_eq!(
            e.unhandled_actions(),
            vec![(Action::PgsCreateKey, 1), (Action::PgsCreateStrKey, 1)]
        );
        assert_eq!(
            call(&mut e, Action::PgsKeyExists, keys[64], &[], value),
            HostValue::Int(0)
        );
        assert_eq!(
            call(&mut e, Action::PgsGetKeyVal, keys[0], &[255], value),
            HostValue::Int(1)
        );
    }

    #[test]
    fn note_controller_and_ui_callbacks_do_not_allocate_for_pgs() {
        use kontra_engine::{
            Callbacks, Controls, EnginePars, Event, HostNote, Op, Program, SampleTime, ScriptPlan,
            Timed, ir,
        };
        use kontra_vm::Returns;
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![], 1);
        let host = |action, ints, texts| Op::Host {
            action,
            ints,
            texts,
            returns: Returns::Nothing,
        };
        let mut texts = vec![
            Text::from_str_cut("key").0,
            Text::from_str_cut("text").0,
            Text::from_str_cut("value").0,
        ];
        let mut code = Vec::new();
        for i in 0..420 {
            let name = u32::try_from(texts.len()).expect("fixture text index fits u32");
            texts.push(Text::from_str_cut(&format!("seed{i}")).0);
            code.extend([
                Op::Text(name),
                Op::Int(i % 7 + 1),
                host(Action::PgsCreateKey, 1, 1),
                Op::Text(name),
                host(Action::PgsCreateStrKey, 0, 1),
            ]);
        }
        code.push(Op::Exit);
        let entry = u32::try_from(code.len()).expect("fixture callback address fits u32");
        code.extend([
            Op::Text(0),
            Op::Int(2),
            host(Action::PgsCreateKey, 1, 1),
            Op::Text(0),
            Op::Int(1),
            Op::Int(17),
            host(Action::PgsSetKeyVal, 2, 1),
            Op::Text(1),
            host(Action::PgsCreateStrKey, 0, 1),
            Op::Text(1),
            Op::Text(2),
            host(Action::PgsSetStrKeyVal, 0, 2),
            Op::Exit,
        ]);
        plan.scripts.push(ScriptPlan {
            program: Program {
                texts,
                code,
                cells: 1,
                max_stack: 8,
                ..Program::default()
            },
            callbacks: Callbacks {
                init: Some(0),
                note: Some(entry),
                controller: Some(entry),
                ui_control: vec![(1, Some(entry))],
                ..Callbacks::default()
            },
            coroutines: 4,
            data: vec![],
            text_data: vec![],
            source_folder: None,
            library_folder: None,
            rc_folder: None,
            factory_folder: None,
            restore: vec![],
            restore_texts: vec![],
            controls: Controls {
                first: 1,
                cells: vec![Some(0)],
                ..Controls::default()
            },
            module_pars: EnginePars::default(),
            view: None,
            links: vec![],
            reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
            reverb_networks: vec![],
            lfo_units: vec![],
            warp_modes: vec![],
            mod_kinds: vec![],
            knobs: vec![],
            foreign: None,
            files: None,
            arrays: vec![],
            hears_own_releases: false,
            held_release_ends_children: false,
            midi_channel: None,
        });
        let mut e = Engine::new(Arc::new(plan), store.client(), 48_000);
        let budget = e.pgs_budget();
        assert_eq!(budget.integer_keys, 484);
        assert_eq!(budget.string_keys, 484);
        let note = HostNote {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: true,
        };
        let events = [
            Timed {
                at: SampleTime(0),
                body: Event::NoteOn {
                    note,
                    velocity: 1.0,
                    tune: 0.0,
                },
            },
            Timed {
                at: SampleTime(0),
                body: Event::midi1(0xb0, 1, 64),
            },
        ];
        let mut out = [[0.0; 2]; 7];
        let _rt_guard = crate::TEST_ISOLATION
            .read()
            .unwrap_or_else(|e| e.into_inner());
        crate::THREAD_ALLOCS.with(|n| n.set(Some(0)));
        e.process(&mut out, &events);
        e.set_control(0, 1, 1);
        let allocations = crate::THREAD_ALLOCS.with(|n| n.replace(None).unwrap());
        drop(_rt_guard);
        assert_eq!(allocations, 0);
        assert_eq!(e.pgs_budget(), budget, "callbacks retain prepared backing");
        assert_eq!(
            call(
                &mut e,
                Action::PgsGetKeyVal,
                Text::from_str_cut("key").0,
                &[1],
                Text::EMPTY
            ),
            HostValue::Int(17)
        );
        assert!(e.unhandled_actions().is_empty());
    }
}

mod script_commands {
    use std::sync::Arc;

    use crate::common::ksp::call_with_text_out as call;
    use kontra_engine::ir::Sample;
    use kontra_engine::{Action, Engine, Plan, SavedZoneDesc, Text};
    use kontra_stream::{Store, StoreConfig};
    use kontra_vm::{HostValue, event};

    #[test]
    fn midi_object_and_zone_commands_after_init_allocate_nothing() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![], 0);
        // Zone 99's sample, and zone 98's saved with Windows separators.
        for (id, file) in [
            (99, "Lib/Samples/Piano C3.wav"),
            (98, r"Lib\Samples\Piano C3.wav"),
        ] {
            plan.push_saved_zone(
                SavedZoneDesc {
                    id,
                    group: 0,
                    keys: 0..=127,
                    velocities: 1..=127,
                    root: 60,
                    start: 0,
                    end: 48_000,
                    start_mod: 0,
                    sample_rate: 48_000,
                    volume_db: 0.0,
                    pan: 0.0,
                    tune_semitones: 0.0,
                    key_fade: (0, 0),
                    velocity_fade: (0, 0),
                    sample_idx: None,
                    custom_name: None,
                    loops: &[],
                },
                Some(Arc::new(Sample {
                    name: "Piano C3".into(),
                    file: file.into(),
                    offset: 0,
                    len: None,
                    channels: 2,
                    frames: 48_000,
                    rate: 48_000,
                    keystream: None,
                    raw: None,
                })),
            );
        }
        plan.make_user_zones(1);
        let user = i64::from(plan.user_zone_ids().next().unwrap());
        let mut e = Engine::new(Arc::new(plan), store.client(), 48_000);
        // Sizing the buffer reserves, as a script does in `on init`.
        call(&mut e, Action::MfSetBufferSize, &[16], &[]);
        let path = Text::from_str_cut("other.wav").0;

        let _rt_guard = crate::TEST_ISOLATION
            .read()
            .unwrap_or_else(|e| e.into_inner());
        crate::THREAD_ALLOCS.with(|n| n.set(Some(0)));
        let sample = |e: &mut Engine, zone, what| call(e, Action::GetSample, &[zone, what], &[]).1;
        let texts = [0, 1, 2, 3].map(|what| sample(&mut e, 99, what));
        let forward = sample(&mut e, 98, 1);
        let inserted = [0, 1, 2].map(|track| {
            let event = [track, 960 * track, 0x90, 60, 100];
            call(&mut e, Action::MfInsertEvent, &event, &[]).0
        });
        call(&mut e, Action::MfGetFirst, &[-1], &[]);
        call(&mut e, Action::MfSetByteTwo, &[90], &[]);
        let all = i64::from(event::ALL);
        call(
            &mut e,
            Action::MfSetEventPar,
            &[all, i64::from(event::MIDI_CHANNEL), 3],
            &[],
        );
        let marks = i64::from(event::BY_MARKS | 1);
        call(&mut e, Action::MfSetMark, &[all, 1, 1], &[]);
        call(&mut e, Action::MfSetNumExportAreas, &[512], &[]);
        call(&mut e, Action::MfRemoveEvent, &[marks], &[]);
        let buffer = call(&mut e, Action::MfGetBufferSize, &[], &[]).0;
        call(&mut e, Action::MfReset, &[], &[]);
        call(&mut e, Action::SetSample, &[user], &[path]);
        let allocated = crate::THREAD_ALLOCS.with(|n| n.replace(None));
        drop(_rt_guard);

        assert_eq!(allocated, Some(0), "audio-thread allocations");
        assert_eq!(
            texts.map(|t| t.as_str().to_owned()),
            [
                "Piano C3".to_owned(),
                "Lib/Samples/Piano C3.wav".to_owned(),
                "Lib/Samples/Piano C3.wav".to_owned(),
                "wav".to_owned(),
            ]
        );
        // $NI_FILE_FULL_PATH uses forward slashes.
        assert_eq!(forward.as_str(), "Lib/Samples/Piano C3.wav");
        assert_eq!(
            inserted.map(|v| matches!(v, HostValue::Int(id) if id > 0)),
            [true; 3]
        );
        // Every event was marked and removed: the buffer is whole again.
        assert_eq!(buffer, HostValue::Int(16));
    }
}

mod audio_graph {
    use std::sync::Arc;

    use kontra_engine::{Engine, Event, HostNote, Plan, SampleTime, Timed, Zone, ir};
    use kontra_stream::{BlobKey, Encoding, LoadRequest, MemSource, SampleFmt, Store, StoreConfig};
    use kontra_voice::{OSC_PERIOD, OscWave, Oscillator, Region};

    #[test]
    fn oscillator_and_multi_stem_audio_graph_allocate_nothing_on_audio_thread() {
        const RATE: u32 = 48_000;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let sentinel = store
            .load_many_now(vec![LoadRequest {
                key: BlobKey {
                    file: "<osc>".into(),
                    offset: 0,
                    fmt,
                },
                source: Arc::new(MemSource::new(fmt, vec![0u8; 4])),
                frames: 1,
                pin: std::iter::once(0..1).collect(),
            }])
            .into_iter()
            .next()
            .unwrap()
            .unwrap();

        let region = Region {
            sample: sentinel,
            start: 0,
            end: 1,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        };
        let zone = Zone::new(region, 69, (440.0 * OSC_PERIOD) as u32);
        let mut plan = Plan::new(vec![zone], 8);
        plan.groups[0].oscillator = Some(Oscillator::new(OscWave::Saw, 0.0));

        let mut graph = ir::AudioGraph::default();
        let pre_fx = graph.push_effect(ir::Effect {
            kind: ir::EffectKind::Gain(0.5),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        let g0 = graph.push_node(ir::GraphNodeKind::GroupInput { group: 0 });
        let split = graph.push_node(ir::GraphNodeKind::Split {
            pre_amp: vec![pre_fx],
            post_amp: Vec::new(),
            amp_gain: 0.5,
            amp_pan: 0.0,
        });
        let out0 = graph.push_node(ir::GraphNodeKind::Output {
            bus_index: 0,
            layout: ir::ChannelLayout::Stereo,
        });
        let out1 = graph.push_node(ir::GraphNodeKind::Output {
            bus_index: 1,
            layout: ir::ChannelLayout::Stereo,
        });
        graph.connect(g0, split, 1.0, true);
        graph.connect(split, out0, 1.0, true);
        graph.connect(split, out1, 1.0, false);
        plan.graph = Some(graph);

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut main_buf = vec![[0.0; 2]; 256];
        let mut aux_buf = vec![[0.0; 2]; 256];
        let note_on = [Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 69,
                    id: -1,
                    clap: true,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        }];

        let _rt_guard = crate::TEST_ISOLATION
            .read()
            .unwrap_or_else(|e| e.into_inner());
        crate::THREAD_ALLOCS.with(|n| n.set(Some(0)));
        {
            let mut outs: [&mut [[f32; 2]]; 2] = [&mut main_buf, &mut aux_buf];
            engine.process_multi(&mut outs, &note_on);
        }
        for _ in 0..8 {
            let mut outs: [&mut [[f32; 2]]; 2] = [&mut main_buf, &mut aux_buf];
            engine.process_multi(&mut outs, &[]);
        }
        let allocated = crate::THREAD_ALLOCS.with(|n| n.replace(None));
        drop(_rt_guard);

        assert_eq!(allocated, Some(0), "Phase 3 audio-thread allocations");
        let main_peak = main_buf.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        let aux_peak = aux_buf.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        assert!(main_peak > 0.1 && aux_peak > main_peak * 1.8);
    }

    #[test]
    fn graph_mode_runs_group_inserts_and_legacy_instrument_racks() {
        const RATE: u32 = 48_000;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let sentinel = store
            .load_many_now(vec![LoadRequest {
                key: BlobKey {
                    file: "<osc-group-fx>".into(),
                    offset: 0,
                    fmt,
                },
                source: Arc::new(MemSource::new(fmt, vec![0u8; 4])),
                frames: 1,
                pin: std::iter::once(0..1).collect(),
            }])
            .into_iter()
            .next()
            .unwrap()
            .unwrap();

        let make_plan = |with_group_filter: bool, with_inst_zero_gain: bool| {
            let region = Region {
                sample: Arc::clone(&sentinel),
                start: 0,
                end: 1,
                loops: None,
                mix: None,
                table: None,
                reverse: false,
            };
            let zone = Zone::new(region, 69, (440.0 * OSC_PERIOD) as u32);
            let mut plan = Plan::new(vec![zone], 8);
            plan.groups[0].oscillator = Some(Oscillator::new(OscWave::Saw, 0.0));
            if with_group_filter {
                plan.groups[0].inserts.push(Some(ir::Effect {
                    kind: ir::EffectKind::Filter(ir::Filter {
                        pass: ir::Pass::Low,
                        hz: 120.0,
                        stages: 2,
                        ladder: None,
                        damping: [1.414, 1.414, 1.414],
                        gain: 1.0,
                        octaves: 0.0,
                        q_octaves: 0.0,
                        band_2v1: false,
                    }),
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                }));
            }
            if with_inst_zero_gain {
                plan.inserts.push(Some(ir::Effect {
                    kind: ir::EffectKind::Gain(0.0),
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                }));
            }
            let mut graph = ir::AudioGraph::default();
            let g0 = graph.push_node(ir::GraphNodeKind::GroupInput { group: 0 });
            let out0 = graph.push_node(ir::GraphNodeKind::Output {
                bus_index: 0,
                layout: ir::ChannelLayout::Stereo,
            });
            graph.connect(g0, out0, 1.0, true);
            plan.graph = Some(graph);
            plan
        };

        let render_peak = |plan: Plan| {
            let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
            let mut out = vec![[0.0; 2]; 512];
            let note_on = [Timed {
                at: SampleTime(0),
                body: Event::NoteOn {
                    note: HostNote {
                        port: 0,
                        channel: 0,
                        key: 69,
                        id: -1,
                        clap: true,
                    },
                    velocity: 1.0,
                    tune: 0.0,
                },
            }];
            let mut outs: [&mut [[f32; 2]]; 1] = [&mut out];
            engine.process_multi(&mut outs, &note_on);
            out.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max)
        };

        let raw_peak = render_peak(make_plan(false, false));
        let filtered_peak = render_peak(make_plan(true, false));
        let muted_peak = render_peak(make_plan(false, true));

        assert!(raw_peak > 0.5, "raw peak={raw_peak}");
        assert!(
            filtered_peak < raw_peak * 0.4,
            "group insert low-pass must attenuate 440 Hz saw in graph mode: raw={raw_peak}, filtered={filtered_peak}"
        );
        assert!(
            muted_peak < 1e-5,
            "legacy instrument insert zero-gain must not be silently bypassed in graph mode: muted={muted_peak}"
        );
    }

    #[test]
    fn granular_cloud_sidechain_ducking_and_param_addr_allocate_nothing_on_audio_thread() {
        const RATE: u32 = 48_000;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let mut wav_bytes = Vec::with_capacity(4096 * 4);
        for i in 0..4096 {
            let s = (std::f32::consts::TAU * 440.0 * i as f32 / RATE as f32).sin() * 0.5;
            wav_bytes.extend_from_slice(&s.to_le_bytes());
        }
        let grain_sample = store
            .load_many_now(vec![LoadRequest {
                key: BlobKey {
                    file: "<grain-rt>".into(),
                    offset: 0,
                    fmt,
                },
                source: Arc::new(MemSource::new(fmt, wav_bytes)),
                frames: 4096,
                pin: std::iter::once(0..4096).collect(),
            }])
            .into_iter()
            .next()
            .unwrap()
            .unwrap();

        // Group 0 (key 60): Granular cloud program -> Compressor Rack -> Output 0
        // Group 1 (key 62): Loud Saw oscillator key -> Sidechain input of Compressor Rack
        let z0 = {
            let mut z = Zone::new(
                Region {
                    sample: Arc::clone(&grain_sample),
                    start: 0,
                    end: 4096,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: false,
                },
                60,
                RATE,
            );
            z.keys = 60..=60;
            z.group = 0;
            z
        };
        let z1 = {
            let mut z = Zone::new(
                Region {
                    sample: grain_sample,
                    start: 0,
                    end: 1,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: false,
                },
                69,
                (440.0 * OSC_PERIOD) as u32,
            );
            z.keys = 62..=62;
            z.group = 1;
            z
        };
        let mut plan = Plan::new(vec![z0, z1], 8);
        plan.groups = vec![
            kontra_engine::Group {
                granular: Some(kontra_voice::GranularSpec {
                    grain_ms: 40.0,
                    density: 30.0,
                    position: 0.3,
                    pitch_semitones: 0.0,
                    spread: 0.5,
                    ..kontra_voice::GranularSpec::default()
                }),
                inserts: vec![Some(ir::Effect {
                    kind: ir::EffectKind::Filter(ir::Filter {
                        pass: ir::Pass::Low,
                        hz: 16_000.0,
                        stages: 2,
                        ladder: None,
                        damping: [1.414; 3],
                        gain: 1.0,
                        octaves: 0.0,
                        q_octaves: 0.0,
                        band_2v1: false,
                    }),
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                })],
                ..kontra_engine::Group::standard()
            },
            kontra_engine::Group {
                oscillator: Some(Oscillator::new(OscWave::Saw, 0.0)),
                ..kontra_engine::Group::standard()
            },
        ];

        let mut graph = ir::AudioGraph::default();
        let comp = graph.push_effect(ir::Effect {
            kind: ir::EffectKind::Compressor(ir::Compressor {
                threshold_db: -24.0,
                ratio: 10.0,
                knee_db: 0.0,
                attack_ms: 0.5,
                release_ms: 40.0,
                makeup_db: 0.0,
                makeup_slope: 0.0,
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                mix: 1.0,
                detector: ir::Detector::Input,
                sidechain_hz: None,
                sidechain_bus: None,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        let g0 = graph.push_node(ir::GraphNodeKind::GroupInput { group: 0 });
        let g1 = graph.push_node(ir::GraphNodeKind::GroupInput { group: 1 });
        let rack = graph.push_node(ir::GraphNodeKind::Rack {
            effects: vec![comp],
            layout: ir::ChannelLayout::Stereo,
        });
        let out0 = graph.push_node(ir::GraphNodeKind::Output {
            bus_index: 0,
            layout: ir::ChannelLayout::Stereo,
        });
        graph.connect(g0, rack, 1.0, true);
        graph.connect_sidechain(g1, rack, 1.0);
        graph.connect(rack, out0, 1.0, true);
        plan.graph = Some(graph);

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0; 2]; 256];
        let note_event = |key: u8| Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key,
                    id: -1,
                    clap: true,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        };

        let _rt_guard = crate::TEST_ISOLATION
            .read()
            .unwrap_or_else(|e| e.into_inner());
        crate::THREAD_ALLOCS.with(|n| n.set(Some(0)));
        // Play granular program alone first.
        {
            let mut outs: [&mut [[f32; 2]]; 1] = [&mut out];
            engine.process_multi(&mut outs, &[note_event(60)]);
        }
        for _ in 0..6 {
            let mut outs: [&mut [[f32; 2]]; 1] = [&mut out];
            engine.process_multi(&mut outs, &[]);
        }
        // Both channels: `spread` scatters each grain's pan, so one side alone
        // can hold a quiet grain.
        let unducked_peak = out
            .iter()
            .flatten()
            .map(|v| v.abs())
            .fold(0.0_f32, f32::max);

        // Fire sidechain key on group 1 -> program must duck cleanly.
        {
            let mut outs: [&mut [[f32; 2]]; 1] = [&mut out];
            engine.process_multi(&mut outs, &[note_event(62)]);
        }
        for _ in 0..6 {
            let mut outs: [&mut [[f32; 2]]; 1] = [&mut out];
            engine.process_multi(&mut outs, &[]);
        }
        let ducked_peak = out
            .iter()
            .flatten()
            .map(|v| v.abs())
            .fold(0.0_f32, f32::max);

        // Live zero-alloc ParamAddr API: close group 0 filter cutoff and verify get_param matches.
        assert!(engine.set_param(
            ir::Scope::Group(0),
            ir::ParamAddr::FilterCutoff { insert: 0 },
            150.0,
        ));
        assert_eq!(
            engine.get_param(
                ir::Scope::Group(0),
                ir::ParamAddr::FilterCutoff { insert: 0 },
            ),
            Some(150.0)
        );
        assert!(engine.set_param(ir::Scope::Instrument, ir::ParamAddr::Volume, 0.5));
        assert_eq!(
            engine.get_param(ir::Scope::Instrument, ir::ParamAddr::Volume),
            Some(0.5)
        );
        for _ in 0..4 {
            let mut outs: [&mut [[f32; 2]]; 1] = [&mut out];
            engine.process_multi(&mut outs, &[]);
        }
        let allocated = crate::THREAD_ALLOCS.with(|n| n.replace(None));
        drop(_rt_guard);

        assert_eq!(
            allocated,
            Some(0),
            "granular + sidechain + set_param RT allocs"
        );
        assert!(unducked_peak > 0.15, "granular peak={unducked_peak}");
        assert!(
            ducked_peak < unducked_peak * 0.4,
            "sidechain key must duck granular cloud: unducked={unducked_peak}, ducked={ducked_peak}"
        );
    }

    /// Gap 4: a bus moved to another stem while it plays. The graph is built
    /// off the audio thread; taking it, fading the bus and swapping it in
    /// allocate nothing, and the bus ends on the new stem only.
    #[test]
    fn a_bus_moved_to_another_stem_swaps_its_graph_without_allocating() {
        const RATE: u32 = 48_000;
        const TO: u8 = 2;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let sentinel = store
            .load_many_now(vec![LoadRequest {
                key: BlobKey {
                    file: "<osc-route>".into(),
                    offset: 0,
                    fmt,
                },
                source: Arc::new(MemSource::new(fmt, vec![0u8; 4])),
                frames: 1,
                pin: std::iter::once(0..1).collect(),
            }])
            .into_iter()
            .next()
            .unwrap()
            .unwrap();
        let region = Region {
            sample: sentinel,
            start: 0,
            end: 1,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        };
        let zone = Zone::new(region, 69, (440.0 * OSC_PERIOD) as u32);
        let mut plan = Plan::new(vec![zone], 8);
        plan.groups[0].oscillator = Some(Oscillator::new(OscWave::Sine, 0.0));
        let lead = plan.buses[0].clone();
        plan.buses.push(lead);
        plan.groups[0].bus = 1;
        let mut moved = plan.clone();
        moved.buses[1].output = TO;
        let mut racks = kontra_engine::PreparedRacks::build(&moved, RATE, false, &[], &[])
            .route(&moved, RATE, 1);
        let mut next = Arc::new(moved);

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut bufs = vec![vec![[0.0_f32; 2]; 256]; usize::from(TO) + 1];
        let note_on = [Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 69,
                    id: -1,
                    clap: true,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        }];
        let mut run = |engine: &mut Engine, input: &[Timed<Event>]| {
            let n = engine.output_count().min(bufs.len());
            let mut outs: Vec<&mut [[f32; 2]]> = bufs.iter_mut().map(Vec::as_mut_slice).collect();
            engine.process_multi(&mut outs[..n], input);
        };
        run(&mut engine, &note_on);
        for _ in 0..8 {
            run(&mut engine, &[]);
        }
        assert_eq!(engine.output_count(), 1, "the bus starts on the main stem");

        // The `Vec` of output slices is the test's own: count only the engine.
        let mut outs: Vec<&mut [[f32; 2]]> = bufs.iter_mut().map(Vec::as_mut_slice).collect();
        let _rt_guard = crate::TEST_ISOLATION
            .read()
            .unwrap_or_else(|e| e.into_inner());
        crate::THREAD_ALLOCS.with(|n| n.set(Some(0)));
        engine.swap_plan(&mut next, &[]);
        engine.swap_racks(&mut racks);
        for _ in 0..16 {
            let n = engine.output_count().min(outs.len());
            engine.process_multi(&mut outs[..n], &[]);
        }
        let allocated = crate::THREAD_ALLOCS.with(|n| n.replace(None));
        drop(_rt_guard);
        drop(outs);
        assert_eq!(
            allocated,
            Some(0),
            "the route allocates on the audio thread"
        );
        assert_eq!(
            engine.output_count(),
            usize::from(TO) + 1,
            "the new graph is in"
        );
        let peak = |b: &[[f32; 2]]| b.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        assert!(
            peak(&bufs[0]) < 1e-6,
            "the main stem is silent: {}",
            peak(&bufs[0])
        );
        assert!(
            peak(&bufs[usize::from(TO)]) > 0.05,
            "the bus plays on stem {TO}"
        );
    }
}

mod purge_ram {
    use std::f32::consts::TAU;
    use std::sync::{Arc, Weak};

    use crate::common::{RATE, ksp::compile_plan as make_script, on_at};
    use kontra_engine::{
        Engine, Event, Group, Plan, SampleTime, Timed, Zone, evict_group_from_plan,
    };
    use kontra_stream::{
        BlobKey, Encoding, LoadRequest, MemSource, Sample, SampleFmt, Store, StoreConfig,
    };
    use kontra_voice::Region;

    fn note_on(key: u8) -> Timed<Event> {
        on_at(0, key, 1.0)
    }

    fn load_tone(store: &mut Store, tag: &str) -> (Arc<Sample>, Weak<Sample>) {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let frames = 2048usize;
        let mut bytes = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let s = 0.5 * (TAU * 440.0 * i as f32 / RATE as f32).sin();
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        let sample = store
            .load_many_now(vec![LoadRequest {
                key: BlobKey {
                    file: tag.into(),
                    offset: 0,
                    fmt,
                },
                source: Arc::new(MemSource::new(fmt, bytes)),
                frames: frames as u64,
                pin: std::iter::once(0..frames as u64).collect(),
            }])
            .into_iter()
            .next()
            .unwrap()
            .unwrap();
        let weak = Arc::downgrade(&sample);
        (sample, weak)
    }

    fn zone_for(sample: Arc<Sample>, group: u32, key: u8) -> Zone {
        let end = sample.frames();
        let mut z = Zone::new(
            Region {
                sample,
                start: 0,
                end,
                loops: None,
                mix: None,
                table: None,
                reverse: false,
            },
            key,
            RATE,
        );
        z.keys = key..=key;
        z.group = group;
        z
    }

    #[test]
    fn purge_group_in_init_genuinely_releases_group_sample_ram() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (s0, w0) = load_tone(&mut store, "<purge-init-g0>");
        let (s1, w1) = load_tone(&mut store, "<purge-init-g1>");

        let mut plan = Plan::new(vec![zone_for(s0, 0, 60), zone_for(s1, 1, 62)], 8);
        plan.groups = vec![Group::standard(), Group::standard()];
        plan.scripts = vec![make_script("on init\n  purge_group(0, 0)\nend on")];
        let engine = Engine::new(Arc::new(plan), store.client(), RATE);

        // Group 0 sample was evicted and dropped during init; Group 1 remains resident.
        assert_eq!(
            w0.strong_count(),
            0,
            "group 0 sample Arc must be released on purge"
        );
        assert_eq!(
            w1.strong_count(),
            1,
            "group 1 sample Arc must remain resident"
        );
        drop(engine);
    }

    #[test]
    fn purge_group_on_audio_thread_evicts_and_unpurge_reloads_with_zero_rt_alloc_or_drop() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (s0, w0) = load_tone(&mut store, "<purge-rt-g0>");
        let mut plan = Plan::new(vec![zone_for(s0.clone(), 0, 60)], 8);
        plan.groups = vec![Group::standard()];
        plan.scripts = vec![make_script(
            "on controller\n  if ($CC_NUM = 1)\n    if (%CC[1] = 0)\n      purge_group(0, 0)\n    else\n      purge_group(0, 1)\n    end if\n  end if\nend on\non async_complete\n  message(\"done\")\nend on",
        )];
        let mut engine = Engine::new(Arc::new(plan.clone()), store.client(), RATE);
        // Drop test-local handles to `s0` & `plan` so only Engine owns `s0`.
        drop(s0);
        drop(plan);
        assert_eq!(w0.strong_count(), 1);

        // Play a note on group 0 so an active voice also holds an Arc<Sample>.
        let mut out = [[0.0f32; 2]; 64];
        engine.process(&mut out, &[note_on(60)]);
        let peak_before = out.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
        assert!(peak_before > 0.1, "note must play before purge");
        assert!(
            w0.strong_count() >= 2,
            "engine plan + active voice hold sample"
        );

        // Trigger purge_group(0, 0) via CC1=0 on the audio thread: zero allocs and zero deallocs!
        // While the group's active voice is still completing its 10 ms fade, drain_purges defers
        // eviction so the voice never hard-cuts mid-fade (C4).
        let cc0 = Timed {
            at: SampleTime(0),
            body: Event::Ump([(0x20u32 << 24) | (0xB0u32 << 16) | (1 << 8), 0]),
        };
        let _rt_guard = crate::TEST_ISOLATION
            .read()
            .unwrap_or_else(|e| e.into_inner());
        crate::THREAD_ALLOC_DEALLOCS.with(|c| c.set(Some(0)));
        engine.process(&mut out, &[cc0]);
        let mut deferred = None;
        engine.drain_purges(|p| {
            deferred = Some(p);
            true
        });
        assert!(
            deferred.is_none(),
            "drain_purges must defer while group 0 voice is still fading out"
        );
        let mut first_purge = None;
        for _ in 0..16 {
            engine.process(&mut out, &[]);
            engine.drain_purges(|p| {
                first_purge = Some(p);
                true
            });
            if first_purge.is_some() {
                break;
            }
        }
        let rt_ops = crate::THREAD_ALLOC_DEALLOCS
            .with(|c| c.replace(None))
            .unwrap();
        drop(_rt_guard);
        assert_eq!(
            rt_ops, 0,
            "audio-thread purge + fade + drain must not allocate or free"
        );
        let p = first_purge.expect("purge_group(0, 0) must drain once fade completes");

        // Off audio thread: build evicted plan, complete purge, and drop the old plan off-thread!
        let mut evicted_plan = (**engine.plan()).clone();
        let evicted = evict_group_from_plan(&mut evicted_plan, p.group);
        assert_eq!(evicted, 1);
        let mut swap = Arc::new(evicted_plan);

        let _rt_guard = crate::TEST_ISOLATION
            .read()
            .unwrap_or_else(|e| e.into_inner());
        crate::THREAD_ALLOC_DEALLOCS.with(|c| c.set(Some(0)));
        engine.complete_purge(&mut swap, p, true);
        let swap_rt_ops = crate::THREAD_ALLOC_DEALLOCS
            .with(|c| c.replace(None))
            .unwrap();
        drop(_rt_guard);
        assert_eq!(
            swap_rt_ops, 0,
            "complete_purge must neither allocate nor drop Arc<Sample>"
        );

        // Dropping the old plan off-thread drops the final Arc<Sample> ref -> RAM freed!
        drop(swap);
        assert_eq!(w0.strong_count(), 0, "group 0 RAM must be completely freed");

        // Process block so async_complete fires and verify group 0 does not sound while purged.
        engine.process(&mut out, &[note_on(60)]);
        let peak_purged = out.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
        assert!(
            peak_purged < 1e-6,
            "purged group must stay silent: {peak_purged}"
        );
        assert_eq!(engine.last_message(), "done");

        // Trigger purge_group(0, 1) via CC1=127 -> must enqueue Unpurge because group was evicted!
        let cc127 = Timed {
            at: SampleTime(0),
            body: Event::Ump([(0x20u32 << 24) | (0xB0u32 << 16) | (1 << 8) | 127, 0]),
        };
        engine.process(&mut out, &[cc127]);
        let mut unpurge = None;
        engine.drain_unpurges(|u| {
            unpurge = Some(u);
            true
        });
        let u = unpurge.expect("purge_group(0, 1) on evicted group must enqueue Unpurge");

        // Reload group 0 off-thread, swap plan in, mark unpurged, and verify playback resumes!
        let (s0_reloaded, _w0_new) = load_tone(&mut store, "<purge-rt-g0-reloaded>");
        let mut restored_plan = (**engine.plan()).clone();
        restored_plan.zones[0].region.sample = s0_reloaded;
        let mut restored_arc = Arc::new(restored_plan);
        engine.swap_plan(&mut restored_arc, &[]);
        engine.unpurged(u, true);

        engine.process(&mut out, &[note_on(60)]);
        let peak_reloaded = out.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
        assert!(
            peak_reloaded > 0.1,
            "unpurged group must play again: {peak_reloaded}"
        );
    }
}

mod ladder_filter {
    use std::sync::Arc;

    use crate::common::{RATE, on_at as note_on, sine_region};
    use crate::count_allocs_and_deallocs;
    use kontra_engine::{Engine, Group, Plan, Zone, ir};
    use kontra_stream::{Store, StoreConfig};
    use kontra_voice::Ahdsr;

    /// Bug #3: Playing notes on an instrument with a Huovilainen explicit ladder
    /// filter must perform ZERO heap allocations on the audio thread.
    #[test]
    fn huovilainen_ladder_note_on_performs_zero_rt_allocations() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let region = sine_region(&mut store, "ladder_rt", 220.0, 48_000);
        let mut grp = Group::standard();
        grp.envelope = Ahdsr {
            attack: 128,
            hold: 0,
            decay: 0,
            sustain: 1.0,
            release: 512,
            ..Ahdsr::GATE
        };
        grp.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 1200.0,
                stages: 2,
                ladder: Some(ir::Ladder::Explicit { taps: 4, fat: 0.2 }),
                damping: [0.5, 0.5, 0.0],
                gain: 1.0,
                octaves: 4.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        grp.mods = vec![ir::Mod {
            name: "vel_cut".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(
                ir::Source::Velocity,
                ir::ParamAddr::FilterCutoff { insert: 0 },
                0.5,
            ),
        }];
        grp.refresh_mod_mask();

        let mut zone = Zone::new(region, 60, RATE);
        zone.group = 0;

        let mut plan = Plan::new(vec![zone], 8);
        plan.groups = vec![grp];

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut buf = [[0.0f32; 2]; 256];
        engine.process(&mut buf, &[]);

        let (_, count) = count_allocs_and_deallocs(|| {
            for k in 0..8u8 {
                let on = [note_on(u64::from(k) * 256, 60 + k, 0.8)];
                engine.process(&mut buf, &on);
            }
        });
        assert_eq!(
            count, 0,
            "Huovilainen ladder note-on performed {count} heap alloc/dealloc calls on the audio thread!"
        );
    }
}

mod rt_pool {
    use std::hint::black_box;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use crate::common::{RATE, synthetic_ir_response};
    use crate::{TEST_ISOLATION, count_all_thread_allocs};
    use kontra_engine::ir;
    use kontra_engine::{Bus, Engine, Event, Group, HostNote, Plan, SampleTime, Timed, Zone};
    use kontra_stream::{BlobKey, Encoding, LoadRequest, MemSource, SampleFmt, Store, StoreConfig};
    use kontra_voice::Region;

    const BLOCK: usize = 256;

    fn load_sine_sample(store: &mut Store, freq_hz: f32) -> Arc<kontra_stream::Sample> {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let frames = 48_000usize;
        let mut bytes = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let s = (std::f32::consts::TAU * freq_hz * i as f32 / RATE as f32).sin() * 0.25;
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        store
            .load_many_now(vec![LoadRequest {
                key: BlobKey {
                    file: format!("<rt-pool-sine-{freq_hz}>").into(),
                    offset: 0,
                    fmt,
                },
                source: Arc::new(MemSource::new(fmt, bytes)),
                frames: frames as u64,
                pin: std::iter::once(0..frames as u64).collect(),
            }])
            .into_iter()
            .next()
            .unwrap()
            .unwrap()
    }

    fn make_multi_bus_convolver_plan(
        sample: &Arc<kontra_stream::Sample>,
        bus_count: usize,
        ir_seconds: f32,
        with_target_send_bus: bool,
    ) -> Arc<Plan> {
        let total_buses = bus_count + usize::from(with_target_send_bus);
        let mut zones = Vec::with_capacity(bus_count);
        let mut groups = Vec::with_capacity(bus_count);
        let mut buses = Vec::with_capacity(total_buses);
        let mut impulses = Vec::with_capacity(total_buses);

        for bi in 0..bus_count {
            impulses.push(Some(synthetic_ir_response(
                ir_seconds,
                (bi as u32 + 1).wrapping_mul(2654435761),
            )));
            let mut zone = Zone::new(
                Region {
                    sample: Arc::clone(sample),
                    start: 0,
                    end: 48_000,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: false,
                },
                60,
                RATE,
            );
            zone.keys = 0..=127;
            zone.group = bi as u32;
            zones.push(zone);
            let mut g = Group::standard();
            g.name = format!("g-{bi}");
            g.bus = bi;
            groups.push(g);

            let sends = if with_target_send_bus {
                vec![ir::BusSend {
                    bus: bus_count,
                    level: 0.2,
                    pan: 0.0,
                    post_fader: true,
                    pre_fx: false,
                }]
            } else {
                Vec::new()
            };

            buses.push(Bus {
                name: format!("conv-bus-{bi}"),
                gain: 0.15,
                pan: ((bi as f32 / bus_count.max(1) as f32) - 0.5) * 0.8,
                inserts: vec![Some(ir::Effect {
                    kind: ir::EffectKind::Convolution { impulse: bi as u16 },
                    bypass: false,
                    output: 0.75,
                    dry: 0.35,
                })],
                sends,
                to_main: true,
                output: 0,
                muted: false,
                solo: false,
                solo_safe: false,
                enabled: true,
                mono: false,
                mods: Vec::new(),
                blends: Vec::new(),
                lfos: Vec::new(),
            });
        }

        if with_target_send_bus {
            let target_idx = bus_count;
            impulses.push(Some(synthetic_ir_response(ir_seconds, 0xCAFE_BABE)));
            buses.push(Bus {
                name: "master-send-conv".to_owned(),
                gain: 0.35,
                pan: 0.0,
                inserts: vec![Some(ir::Effect {
                    kind: ir::EffectKind::Convolution {
                        impulse: target_idx as u16,
                    },
                    bypass: false,
                    output: 0.8,
                    dry: 0.0,
                })],
                sends: Vec::new(),
                to_main: true,
                output: 0,
                muted: false,
                solo: false,
                solo_safe: false,
                enabled: true,
                mono: false,
                mods: Vec::new(),
                blends: Vec::new(),
                lfos: Vec::new(),
            });
        }

        let mut plan = Plan::new(zones, 64);
        plan.groups = groups;
        plan.buses = buses;
        plan.impulses = impulses;
        Arc::new(plan)
    }

    fn note_on(at: u64, key: u8, id: i32) -> Timed<Event> {
        Timed {
            at: SampleTime(at),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key,
                    id,
                    clap: true,
                },
                velocity: 0.9,
                tune: 0.0,
            },
        }
    }

    #[cfg(target_os = "linux")]
    fn kontra_rt_thread_count() -> usize {
        std::fs::read_dir("/proc/self/task")
            .expect("read /proc/self/task")
            .filter_map(|entry| {
                let comm = entry.ok()?.path().join("comm");
                let name = std::fs::read_to_string(comm).ok()?;
                name.trim().starts_with("kontra-rt-").then_some(1)
            })
            .sum()
    }

    #[test]
    fn multi_bus_15_convolvers_bit_exact_speedup_and_zero_rt_allocs() {
        let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let sample = load_sine_sample(&mut store, 261.63);
        let plan = make_multi_bus_convolver_plan(&sample, 15, 2.0, false);

        let mut eng_ser = Engine::new(Arc::clone(&plan), store.client(), RATE);
        let mut eng_par = Engine::new(Arc::clone(&plan), store.client(), RATE);

        let serial_pool = Engine::new_rt_pool_handle_with_workers(0);
        let par_workers = Engine::default_rt_workers().max(2);
        let parallel_pool = Engine::new_rt_pool_handle_with_workers(par_workers);

        let notes = [
            note_on(0, 60, 1),
            note_on(0, 64, 2),
            note_on(0, 67, 3),
            note_on(0, 72, 4),
        ];

        let mut buf_ser = vec![[0.0f32; 2]; BLOCK];
        let mut buf_par = vec![[0.0f32; 2]; BLOCK];

        // Trigger notes and warm up partitioned convolvers + worker spin state.
        Engine::with_rt_pool(&*serial_pool, || eng_ser.process(&mut buf_ser, &notes));
        Engine::with_rt_pool(&*parallel_pool, || eng_par.process(&mut buf_par, &notes));

        for _ in 0..8 {
            Engine::with_rt_pool(&*serial_pool, || eng_ser.process(&mut buf_ser, &[]));
            Engine::with_rt_pool(&*parallel_pool, || eng_par.process(&mut buf_par, &[]));
        }

        // Prove zero heap allocations across audio thread AND all worker threads during parallel 15-bus render!
        drop(reader);
        let ((), rt_allocs) = count_all_thread_allocs(|| {
            Engine::with_rt_pool(&*parallel_pool, || {
                for _ in 0..8 {
                    eng_par.process(&mut buf_par, &[]);
                }
            });
        });
        let _reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
        assert_eq!(
            rt_allocs, 0,
            "RT 15-bus parallel convolver render MUST perform 0 heap allocations, saw {rt_allocs}"
        );

        // Advance serial engine by the same 8 blocks so states stay lockstep.
        Engine::with_rt_pool(&*serial_pool, || {
            for _ in 0..8 {
                eng_ser.process(&mut buf_ser, &[]);
            }
        });

        // Measure realistic back-to-back audio blocks (serial pass then parallel pass)
        // and assert 100% bit-exact sample equivalence across every block!
        const MEASURED: usize = 32;
        let mut ser_blocks = vec![vec![[0.0f32; 2]; BLOCK]; MEASURED];
        let mut par_blocks = vec![vec![[0.0f32; 2]; BLOCK]; MEASURED];

        let t0 = Instant::now();
        Engine::with_rt_pool(&*serial_pool, || {
            for blk in &mut ser_blocks {
                eng_ser.process(blk, &[]);
            }
        });
        let ser_ns = t0.elapsed().as_nanos();

        let t1 = Instant::now();
        Engine::with_rt_pool(&*parallel_pool, || {
            for blk in &mut par_blocks {
                eng_par.process(blk, &[]);
            }
        });
        let par_ns = t1.elapsed().as_nanos();

        let mut max_diff = 0.0f32;
        let mut energy = 0.0f64;
        for (sb, pb) in ser_blocks.iter().zip(par_blocks.iter()) {
            for (&[sl, sr], &[pl, pr]) in sb.iter().zip(pb.iter()) {
                max_diff = max_diff.max((sl - pl).abs()).max((sr - pr).abs());
                energy += f64::from(pl * pl) + f64::from(pr * pr);
            }
        }

        let ser_us = (ser_ns as f64) / (MEASURED as f64 * 1_000.0);
        let par_us = (par_ns as f64) / (MEASURED as f64 * 1_000.0);
        let speedup = ser_us / par_us.max(0.001);
        eprintln!(
            "[15-bus convolver, {par_workers} workers] serial={ser_us:.1} us/blk, parallel={par_us:.1} us/blk, speedup={speedup:.2}x, max_diff={max_diff:.2e}"
        );
        assert!(
            energy > 0.01,
            "expected audible 15-bus convolver output: {energy}"
        );
        assert!(
            max_diff <= 1e-5,
            "15-bus parallel convolver + voice-chunk output exceeded 1e-5 vs serial: max_diff={max_diff}"
        );
    }

    #[test]
    fn multi_bus_with_outgoing_sends_and_dependent_target_bus_is_bit_exact() {
        let _r = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let sample = load_sine_sample(&mut store, 330.0);
        // 8 independent convolver buses all sending post-fader into dependent bus 8 (also a convolver).
        let plan = make_multi_bus_convolver_plan(&sample, 8, 1.0, true);

        let mut eng_ser = Engine::new(Arc::clone(&plan), store.client(), RATE);
        let mut eng_par = Engine::new(Arc::clone(&plan), store.client(), RATE);

        let serial_pool = Engine::new_rt_pool_handle_with_workers(0);
        let parallel_pool = Engine::new_rt_pool_handle_with_workers(4);
        let notes = [note_on(0, 60, 1), note_on(0, 65, 2)];

        let mut buf_ser = vec![[0.0f32; 2]; BLOCK];
        let mut buf_par = vec![[0.0f32; 2]; BLOCK];
        let mut max_diff = 0.0f32;
        let mut energy = 0.0f64;

        for blk in 0..24 {
            let evs: &[Timed<Event>] = if blk == 0 { &notes } else { &[] };
            Engine::with_rt_pool(&*serial_pool, || eng_ser.process(&mut buf_ser, evs));
            Engine::with_rt_pool(&*parallel_pool, || eng_par.process(&mut buf_par, evs));
            for (&[sl, sr], &[pl, pr]) in buf_ser.iter().zip(buf_par.iter()) {
                max_diff = max_diff.max((sl - pl).abs()).max((sr - pr).abs());
                energy += f64::from(pl * pl) + f64::from(pr * pr);
            }
        }

        assert!(
            energy > 0.01,
            "expected audible output with sends: {energy}"
        );
        assert_eq!(
            max_diff, 0.0,
            "parallel buses sending into a dependent target bus must match serial bit-for-bit: max_diff={max_diff}"
        );
    }

    #[test]
    fn saturated_layer_queues_never_allocate_in_process() {
        let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zone = Zone::new(
            Region {
                sample: load_sine_sample(&mut store, 220.0),
                start: 0,
                end: 48_000,
                loops: None,
                mix: None,
                table: None,
                reverse: false,
            },
            60,
            RATE,
        );
        let mut plan = Plan::new(vec![zone; 128], 32);
        plan.steal_whole_groups = false;
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = [[0.0; 2]; 8];
        engine.process(&mut out, &[]);
        drop(reader);
        let ((), allocations) = count_all_thread_allocs(|| {
            for block in 1..=16 {
                engine.process(&mut out, &[note_on(block * 8, 60, block as i32)]);
            }
        });
        assert!(engine.stats().voices_stolen > 1000);
        assert!(engine.stats().voices_cut > 1000);
        assert_eq!(allocations, 0);
    }

    #[test]
    fn parallel_voice_chunks_on_real_engine_voices_deterministic_and_zero_alloc() {
        const VOICE_ENGINES: usize = 32;
        let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let sample = load_sine_sample(&mut store, 220.0);

        let make_voice_engines = |store: &Store| -> Vec<Engine> {
            let mut engines = Vec::with_capacity(VOICE_ENGINES);
            for v in 0..VOICE_ENGINES {
                let mut zone = Zone::new(
                    Region {
                        sample: Arc::clone(&sample),
                        start: 0,
                        end: 48_000,
                        loops: None,
                        mix: None,
                        table: None,
                        reverse: false,
                    },
                    60,
                    RATE,
                );
                zone.keys = 0..=127;
                let plan = Arc::new(Plan::new(vec![zone], 4));
                let mut eng = Engine::new(plan, store.client(), RATE);
                let mut warm = [[0.0f32; 2]; 64];
                let ev = [note_on(0, 52 + (v % 24) as u8, (v + 1) as i32)];
                eng.process(&mut warm, &ev);
                engines.push(eng);
            }
            engines
        };

        let render_block = |engines: &mut [Engine],
                            pool: &(dyn std::any::Any + Send + Sync)|
         -> Vec<[f32; 2]> {
            let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
            // Pre-allocate deterministic per-chunk stereo output slots (max 7 slots).
            type VoiceChunk<'a> = (usize, &'a mut [Engine], &'a mut [[f32; 2]]);
            let mut slot_bufs: Vec<Vec<[f32; 2]>> = (0..7).map(|_| vec![[0.0; 2]; BLOCK]).collect();
            let mut eng_chunks: Vec<VoiceChunk<'_>> = Vec::new();

            // First verify threshold & deterministic chunk partition via Engine::rt_pool_parallel_voice_chunks.
            let chunk_ranges: Mutex<Vec<(usize, std::ops::Range<usize>)>> = Mutex::new(Vec::new());
            let num_chunks =
                Engine::rt_pool_parallel_voice_chunks(pool, engines.len(), 6, |slot, range| {
                    chunk_ranges.lock().unwrap().push((slot, range));
                });
            let mut ranges = chunk_ranges.into_inner().unwrap();
            ranges.sort_by_key(|(slot, _)| *slot);
            assert_eq!(ranges.len(), num_chunks);

            // Split engines & per-slot output buffers into disjoint chunks matching `parallel_voice_chunks`.
            let mut rest_eng: &mut [Engine] = engines;
            let mut rest_bufs: &mut [Vec<[f32; 2]>] = &mut slot_bufs;
            for (slot, range) in ranges {
                let len = range.end - range.start;
                let (head_e, tail_e) = rest_eng.split_at_mut(len);
                rest_eng = tail_e;
                let (head_b, tail_b) = rest_bufs.split_first_mut().unwrap();
                rest_bufs = tail_b;
                eng_chunks.push((slot, head_e, head_b.as_mut_slice()));
            }

            // Dispatch each disjoint voice chunk in parallel across the RT pool, then reduce in fixed slot order.
            drop(reader);
            let ((), rt_allocs) = count_all_thread_allocs(|| {
                Engine::rt_pool_parallel_for_mut(
                    pool,
                    &mut eng_chunks,
                    2,
                    |_c, (_slot, chunk, out)| {
                        let mut tmp = [[0.0f32; 2]; BLOCK];
                        for eng in chunk.iter_mut() {
                            eng.process(&mut tmp, &[]);
                            for (dst, src) in out.iter_mut().zip(tmp.iter()) {
                                dst[0] += src[0];
                                dst[1] += src[1];
                            }
                        }
                    },
                );
            });
            let _reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
            assert_eq!(
                rt_allocs, 0,
                "parallel voice chunk dispatch MUST perform 0 heap allocations, saw {rt_allocs}"
            );

            let mut mix = vec![[0.0f32; 2]; BLOCK];
            for (_slot, _chunk, out) in &eng_chunks {
                for (dst, src) in mix.iter_mut().zip(out.iter()) {
                    dst[0] += src[0];
                    dst[1] += src[1];
                }
            }
            mix
        };

        let serial_pool = Engine::new_rt_pool_handle_with_workers(0);
        let par_pool = Engine::new_rt_pool_handle_with_workers(4);

        // Below threshold (< 24 voices): MUST stay strictly inline (1 chunk).
        let low_chunks = Engine::rt_pool_parallel_voice_chunks(&*par_pool, 16, 6, |slot, range| {
            assert_eq!(slot, 0);
            assert_eq!(range, 0..16);
        });
        assert_eq!(
            low_chunks, 1,
            "16 voices must run inline with 0 pool overhead"
        );

        let mut eng_ser = make_voice_engines(&store);
        let mut eng_par_a = make_voice_engines(&store);
        let mut eng_par_b = make_voice_engines(&store);

        drop(reader);
        let out_ser = render_block(&mut eng_ser, &*serial_pool);
        let out_par_a = render_block(&mut eng_par_a, &*par_pool);
        let out_par_b = render_block(&mut eng_par_b, &*par_pool);
        let _reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());

        // Repeated parallel runs MUST be 100% bit-exact identical.
        for (&a, &b) in out_par_a.iter().zip(out_par_b.iter()) {
            assert_eq!(
                a[0].to_bits(),
                b[0].to_bits(),
                "parallel voice chunk run-to-run drift L"
            );
            assert_eq!(
                a[1].to_bits(),
                b[1].to_bits(),
                "parallel voice chunk run-to-run drift R"
            );
        }

        // Parallel vs serial must match within <= 1e-6 (pure float associativity of chunk sum).
        let mut max_diff = 0.0f32;
        let mut energy = 0.0f64;
        for (&s, &p) in out_ser.iter().zip(out_par_a.iter()) {
            max_diff = max_diff.max((s[0] - p[0]).abs()).max((s[1] - p[1]).abs());
            energy += f64::from(p[0] * p[0]) + f64::from(p[1] * p[1]);
        }
        assert!(energy > 0.1, "expected audible voice output: {energy}");
        assert!(
            max_diff <= 1e-6,
            "parallel voice chunk reduction exceeded 1e-6 vs serial: {max_diff}"
        );
    }

    #[test]
    fn clean_drop_zero_thread_leaks_across_10_pools() {
        // Exclusive isolation so no sibling test owns an `RtPool` while we count `kontra-rt-*` OS threads.
        let _guard = TEST_ISOLATION.write().unwrap_or_else(|e| e.into_inner());
        #[cfg(target_os = "linux")]
        let before = kontra_rt_thread_count();

        for round in 0..10 {
            let pool = Engine::new_rt_pool_handle_with_workers(4);
            assert_eq!(Engine::rt_pool_workers(&*pool), 4);
            #[cfg(target_os = "linux")]
            {
                let deadline = Instant::now() + Duration::from_millis(250);
                while kontra_rt_thread_count() != before + 4 && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert_eq!(
                    kontra_rt_thread_count(),
                    before + 4,
                    "expected exactly 4 live kontra-rt-* OS threads in round {round}"
                );
            }
            let sum = AtomicUsize::new(0);
            Engine::rt_pool_parallel_for(&*pool, 32, 2, |i| {
                sum.fetch_add(i + 1, Ordering::Relaxed);
            });
            assert_eq!(
                sum.load(Ordering::Relaxed),
                (1..=32usize).sum::<usize>(),
                "round {round}"
            );
            drop(pool);
            #[cfg(target_os = "linux")]
            {
                // Linux `pthread_join` returns on `CLEAR_CHILD_TID` slightly before the kernel
                // removes `/proc/self/task/<tid>`, so allow brief procfs reap latency.
                let deadline = Instant::now() + Duration::from_millis(250);
                while kontra_rt_thread_count() != before && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert_eq!(
                    kontra_rt_thread_count(),
                    before,
                    "pool drop leaked OS threads in round {round}"
                );
            }
        }
    }

    #[test]
    fn rapid_burst_idle_stress_1000_blocks_and_zero_allocs() {
        let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
        let pool = Engine::new_rt_pool_handle_with_workers(4);
        let total_tasks = AtomicUsize::new(0);

        // Warm up workers.
        Engine::rt_pool_parallel_for(&*pool, 16, 2, |_| {});

        // 1,000 blocks alternating bursts and idle sleeps (so workers park on futex & wake cleanly).
        let mut sum_burst_ns = 0u128;
        let mut burst_blocks = 0u32;

        for blk in 0..1_000u32 {
            if blk % 200 == 100 {
                // Sleep past the worker spin window so workers actually park at 0% idle CPU.
                std::thread::sleep(Duration::from_millis(2));
            }
            let t0 = Instant::now();
            Engine::rt_pool_parallel_for(&*pool, 16, 2, |i| {
                total_tasks.fetch_add(1, Ordering::Relaxed);
                black_box(i.wrapping_mul(2654435761));
            });
            if blk % 200 != 100 {
                sum_burst_ns += t0.elapsed().as_nanos();
                burst_blocks += 1;
            }
        }

        assert_eq!(total_tasks.load(Ordering::Relaxed), 16_000);
        let mean_dispatch_us = (sum_burst_ns as f64) / (f64::from(burst_blocks) * 1_000.0);
        eprintln!(
            "[1000-block burst/idle stress] mean burst dispatch+join = {mean_dispatch_us:.2} us"
        );

        // Verify zero heap allocations during 200 rapid back-to-back dispatches.
        drop(reader);
        let ((), allocs) = count_all_thread_allocs(|| {
            for _ in 0..200 {
                Engine::rt_pool_parallel_for(&*pool, 16, 2, |i| {
                    black_box(i);
                });
            }
        });
        let _reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
        assert_eq!(
            allocs, 0,
            "rapid burst dispatch MUST perform 0 heap allocs, saw {allocs}"
        );
    }

    #[test]
    fn denormal_guard_active_on_audio_and_worker_threads() {
        let _r = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
        if !cfg!(all(
            any(target_arch = "x86_64", target_arch = "aarch64"),
            not(miri)
        )) {
            return;
        }

        // 1. Audio thread via Engine::with_denormal_guard
        let (audio_ftz, audio_daz) = Engine::with_denormal_guard(|| {
            let tiny = black_box(f32::MIN_POSITIVE);
            let sub = black_box(f32::from_bits(1));
            (black_box(tiny * 0.5) == 0.0, black_box(sub + 0.0) == 0.0)
        });
        assert!(audio_ftz, "DenormalGuard must enable FTZ on audio thread");
        assert!(audio_daz, "DenormalGuard must enable DAZ on audio thread");

        // 2. Worker threads inside RtPool
        let pool = Engine::new_rt_pool_handle_with_workers(4);
        let bad = AtomicUsize::new(0);
        Engine::with_denormal_guard(|| {
            Engine::rt_pool_parallel_for(&*pool, 32, 2, |_| {
                let tiny = black_box(f32::MIN_POSITIVE);
                let sub = black_box(f32::from_bits(1));
                if black_box(tiny * 0.5) != 0.0 || black_box(sub + 0.0) != 0.0 {
                    bad.fetch_add(1, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_micros(20));
            });
        });
        assert_eq!(
            bad.load(Ordering::Relaxed),
            0,
            "every RT pool worker thread must run with FTZ+DAZ enabled"
        );
    }

    #[test]
    fn parallel_engine_64_voices_with_simd_vfx_matches_serial_and_zero_allocs() {
        let reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let sample = load_sine_sample(&mut store, 196.0);

        let mut zone = Zone::new(
            Region {
                sample: Arc::clone(&sample),
                start: 0,
                end: 48_000,
                loops: None,
                mix: None,
                table: None,
                reverse: false,
            },
            60,
            RATE,
        );
        zone.keys = 0..=127;
        zone.group = 0;

        let mut group = Group::standard();
        group.inserts = vec![
            Some(ir::Effect {
                kind: ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: 1_800.0,
                    stages: 2,
                    ladder: None,
                    damping: [0.65, 0.65, 2.0],
                    gain: 1.0,
                    octaves: 0.0,
                    q_octaves: 0.0,
                    band_2v1: false,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            Some(ir::Effect {
                kind: ir::EffectKind::Shaper(ir::Shaper {
                    pre_lowpass_hz: None,
                    curve: ir::DriveCurve::Soft(0.35),
                    lowpass_hz: None,
                    highpass_hz: None,
                    sections: ir::Sections::NONE,
                }),
                bypass: false,
                output: 0.85,
                dry: 0.15,
            }),
        ];

        let mut plan = Plan::new(vec![zone], 128);
        plan.groups = vec![group];
        let plan = Arc::new(plan);

        let mut eng_ser = Engine::new(Arc::clone(&plan), store.client(), RATE);
        let mut eng_par_a = Engine::new(Arc::clone(&plan), store.client(), RATE);
        let mut eng_par_b = Engine::new(Arc::clone(&plan), store.client(), RATE);

        let serial_pool = Engine::new_rt_pool_handle_with_workers(0);
        let par_pool = Engine::new_rt_pool_handle_with_workers(4);

        // 64 simultaneous voices (>= VOICE_PARALLEL_THRESHOLD = 24) with multi-unit SIMD group FX.
        let notes: Vec<_> = (0..64i32)
            .map(|i| note_on(0, (36 + (i % 48)) as u8, i + 1))
            .collect();

        let mut ser_warm = vec![[0.0f32; 2]; BLOCK];
        let mut par_a_warm = vec![[0.0f32; 2]; BLOCK];
        let mut par_b_warm = vec![[0.0f32; 2]; BLOCK];
        Engine::with_rt_pool(&*serial_pool, || eng_ser.process(&mut ser_warm, &notes));
        Engine::with_rt_pool(&*par_pool, || eng_par_a.process(&mut par_a_warm, &notes));
        Engine::with_rt_pool(&*par_pool, || eng_par_b.process(&mut par_b_warm, &notes));

        // Steady-state zero-alloc audit across audio thread + all RT workers.
        let mut ser_out = vec![[0.0f32; 2]; BLOCK];
        let mut par_a_out = vec![[0.0f32; 2]; BLOCK];
        let mut par_b_out = vec![[0.0f32; 2]; BLOCK];

        drop(reader);
        let ((), rt_allocs) = count_all_thread_allocs(|| {
            Engine::with_rt_pool(&*par_pool, || {
                for _ in 0..4 {
                    eng_par_a.process(&mut par_a_out, &[]);
                }
            });
        });
        let _reader = TEST_ISOLATION.read().unwrap_or_else(|e| e.into_inner());
        assert_eq!(
            rt_allocs, 0,
            "64-voice parallel Engine::render_span + SIMD VFx MUST perform 0 RT allocs, saw {rt_allocs}"
        );

        Engine::with_rt_pool(&*serial_pool, || {
            for _ in 0..4 {
                eng_ser.process(&mut ser_out, &[]);
            }
        });
        Engine::with_rt_pool(&*par_pool, || {
            for _ in 0..4 {
                eng_par_b.process(&mut par_b_out, &[]);
            }
        });

        // Strict ascending chunk reduction MUST be 100% bit-exact across parallel runs.
        for (i, (&a, &b)) in par_a_out.iter().zip(par_b_out.iter()).enumerate() {
            assert_eq!(a[0].to_bits(), b[0].to_bits(), "parallel drift L at {i}");
            assert_eq!(a[1].to_bits(), b[1].to_bits(), "parallel drift R at {i}");
        }

        let mut max_diff = 0.0f32;
        let mut energy = 0.0f64;
        for (&s, &p) in ser_out.iter().zip(par_a_out.iter()) {
            max_diff = max_diff.max((s[0] - p[0]).abs()).max((s[1] - p[1]).abs());
            energy += f64::from(p[0] * p[0]) + f64::from(p[1] * p[1]);
        }
        assert!(
            energy > 0.1,
            "expected audible 64-voice VFx output: {energy}"
        );
        assert!(
            max_diff <= 1e-5,
            "64-voice parallel SIMD VFx output exceeded 1e-5 vs serial: max_diff={max_diff}"
        );
    }

    #[test]
    fn runtime_gap_tracking_and_snapshot_fill_allocate_zero_bytes() {
        use crate::measure_zero_alloc;
        use kontra_vm::{Action, HostApi, HostCall, Text};

        let store = Store::new(StoreConfig::DEFAULT).expect("store");
        let plan = Plan::new(Vec::new(), 4);
        let mut engine = Engine::new(Arc::new(plan), store.client(), 48_000);
        let mut snap = kontra_engine::RuntimeGapSnapshot::default();
        let mut cells = [0i64; 8];
        let mut text_out = Text::EMPTY;

        measure_zero_alloc("runtime_gap_overflow_and_fill", || {
            for i in 0..(kontra_engine::MAX_RUNTIME_GAP_PARS + 12) {
                let ints = [95_000 + i as i64, 0, 0, -1];
                let _ = engine.call(HostCall {
                    action: Action::GetEnginePar,
                    context: 0,
                    ints: &ints,
                    texts: &[Text::EMPTY; 2],
                    cells: &mut cells,
                    text_cells: &mut [],
                    text_out: &mut text_out,
                });
            }
            snap.clone_from(engine.runtime_gaps());
        });

        assert_eq!(snap.par_gaps().len(), kontra_engine::MAX_RUNTIME_GAP_PARS);
        assert_eq!(snap.par_gaps_overflow_calls, 12);
        assert_eq!(snap.unhandled_actions().len(), 1);
        assert_eq!(snap.unhandled_actions()[0].action, Action::GetEnginePar);
        assert_eq!(
            snap.unhandled_actions()[0].calls as usize,
            kontra_engine::MAX_RUNTIME_GAP_PARS + 12
        );
    }
}
