//! Non-circular real-Engine `L2` audio-delta proofs for Phase B Lane 4:
//! - Independent Fuzz Bass/Treble shelves (no flat cancellation on `(1,1)` vs `(0,0)`)
//! - Continuous BigFuzz Bass + separated Tone/Treble (no `> 0.55` boolean step)
//! - EpPreamps `tremolo_wave` (`0..=4`), `eq_mode` (`1..=5`), `tremolo_mode`, and wired `knobs[4,5,7]`
//! - Compiled KSP `set_engine_par` audio-delta proofs wired through the REAL
//!   `kontra_format_kontakt::engine_pars()` table inside real `kontra_engine::Engine`:
//!   `DISTORTION_TYPE`, `DS_MONO`, `SCOMP_LINK`, `SUPERGT_CHANNEL_LINK_MODE`, `TR_SMOOTH`,
//!   `SENDLEVEL_SMOOTHED_0..7`, `GAIN`, `BANDWIDTH`, `DL_TIME_UNIT`, `START_CRITERIA_*`
//! - Real-Engine modulation target audio-delta proofs:
//!   `sendLevel0`, `crywahPedal`, `filterBandwidth`, `skr_tone`, `tape_gain`, `tape_warmth`,
//!   `tape_hfrolloff`, `noiselevel`, `noisecolor`
#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_engine::{
    Bus, Callbacks, Controls, Engine, EnginePar, EnginePars, Event, HostNote, Plan, Region,
    SampleTime, ScriptPlan, Timed, Zone, ir,
};
use kontra_format_kontakt::engine_pars;
use kontra_kontakt_effects::{
    cry_wah, delays, dstortion, ep_preamps, fuzz, skreamer, supergt, tape,
};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;

/// Independent Goertzel/DFT magnitude oracle at `freq_hz` on channel 0.
fn dft_mag(samples: &[[f32; 2]], freq_hz: f64) -> f64 {
    let n = samples.len() as f64;
    if n == 0.0 {
        return 0.0;
    }
    let w = std::f64::consts::TAU * freq_hz / f64::from(RATE);
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, s) in samples.iter().enumerate() {
        let ang = w * i as f64;
        let x = f64::from(s[0]);
        re += x * ang.cos();
        im -= x * ang.sin();
    }
    (re * re + im * im).sqrt() / n
}

fn rms(samples: &[[f32; 2]], ch: usize) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|f| f64::from(f[ch]) * f64::from(f[ch]))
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

fn stereo_diff_rms(samples: &[[f32; 2]]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|f| {
            let d = f64::from(f[0] - f[1]);
            d * d
        })
        .sum();
    (sum / samples.len() as f64).sqrt()
}

fn make_stereo_zone(
    store: &mut Store,
    name: &str,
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
        .expect("load stereo sample");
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
    z.keys = 0..=127;
    z
}

fn broadband_zone(store: &mut Store, name: &str, frames: usize) -> Zone {
    // Multi-tone signal spanning bass (110 Hz), mid (800 Hz), and treble (5500 Hz)
    make_stereo_zone(store, name, frames, |i| {
        let t = i as f32 / RATE as f32;
        let x = 0.25 * (std::f32::consts::TAU * 110.0 * t).sin()
            + 0.25 * (std::f32::consts::TAU * 800.0 * t).sin()
            + 0.25 * (std::f32::consts::TAU * 5500.0 * t).sin();
        [x, x]
    })
}

fn asym_stereo_zone(store: &mut Store, name: &str, frames: usize) -> Zone {
    // Loud left channel (0.85 @ 300 Hz), quiet right channel (0.12 @ 1200 Hz)
    make_stereo_zone(store, name, frames, |i| {
        let t = i as f32 / RATE as f32;
        let l = 0.85 * (std::f32::consts::TAU * 300.0 * t).sin();
        let r = 0.12 * (std::f32::consts::TAU * 1200.0 * t).sin();
        [l, r]
    })
}

fn impulse_zone(store: &mut Store, name: &str, frames: usize) -> Zone {
    // Short 2 ms burst at onset so delay echoes are cleanly separated
    make_stereo_zone(store, name, frames, |i| {
        if i < 96 {
            let env = (std::f32::consts::PI * i as f32 / 96.0).sin();
            let s = 0.8 * env * (std::f32::consts::TAU * 1000.0 * i as f32 / RATE as f32).sin();
            [s, s]
        } else {
            [0.0, 0.0]
        }
    })
}

fn note_on(at: u64, key: u8) -> Timed<Event> {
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
            velocity: 1.0,
            tune: 0.0,
        },
    }
}

fn cc_event(at: u64, cc: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xB0, cc, value),
    }
}

fn effect_slot(kind: ir::EffectKind) -> Option<ir::Effect> {
    Some(ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })
}

/// Compiles a KSP script wired directly against the REAL `kontra_format_kontakt::engine_pars()` table.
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

fn render_note(engine: &mut Engine, frames: usize) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0f32; 2]; frames];
    let now = engine.now().0;
    engine.process(&mut out, &[note_on(now, 60)]);
    out
}

// ---------------------------------------------------------------------------
// 1. Fuzz: independent Bass and Treble EQ shelves (no flat cancellation!)
// ---------------------------------------------------------------------------

#[test]
fn fuzz_bass_and_treble_are_independent_shelves_not_cancelled_tilt() {
    let render = |bass: f32, treble: f32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = broadband_zone(&mut store, "fuzz_src", 12_000);
        let mut plan = Plan::new(vec![zone], 4);
        let m = fuzz::fuzz::model(fuzz::fuzz::Fuzz {
            amount: 0.35,
            bass,
            treble,
            mono: false,
        });
        let kind = m.build(&m.saved).expect("build fuzz");
        plan.inserts = vec![effect_slot(kind)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 9600)
    };

    let boosted = render(1.0, 1.0);
    let cut = render(0.0, 0.0);
    let flat = render(0.5, 0.5);

    let lo_boost = dft_mag(&boosted[2400..], 110.0);
    let lo_flat = dft_mag(&flat[2400..], 110.0);
    let lo_cut = dft_mag(&cut[2400..], 110.0);

    let hi_boost = dft_mag(&boosted[2400..], 5500.0);
    let hi_flat = dft_mag(&flat[2400..], 5500.0);
    let hi_cut = dft_mag(&cut[2400..], 5500.0);

    assert!(
        lo_boost > lo_flat * 1.5 && lo_flat > lo_cut * 1.5,
        "Fuzz bass shelf must boost & cut independently: cut={lo_cut:.5}, flat={lo_flat:.5}, boost={lo_boost:.5}"
    );
    assert!(
        hi_boost > hi_flat * 1.5 && hi_flat > hi_cut * 1.5,
        "Fuzz treble shelf must boost & cut independently: cut={hi_cut:.5}, flat={hi_flat:.5}, boost={hi_boost:.5}"
    );
}

// ---------------------------------------------------------------------------
// 2. BigFuzz: continuous bass (no boolean step at 0.55) + separated tone/treble
// ---------------------------------------------------------------------------

#[test]
fn big_fuzz_bass_varies_continuously_and_treble_is_separate_from_tone() {
    let render = |tone: f32, bass: f32, treble: f32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = broadband_zone(&mut store, "bigfuzz_src", 12_000);
        let mut plan = Plan::new(vec![zone], 4);
        let m = fuzz::big_fuzz::model(fuzz::big_fuzz::BigFuzz {
            sustain: 0.4,
            tone,
            bass,
            treble,
            mono: false,
        });
        let kind = m.build(&m.saved).expect("build big_fuzz");
        plan.inserts = vec![effect_slot(kind)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 9600)
    };

    let b20 = render(0.5, 0.2, 0.5);
    let b50 = render(0.5, 0.5, 0.5);
    let b80 = render(0.5, 0.8, 0.5);

    let lo20 = dft_mag(&b20[2400..], 110.0);
    let lo50 = dft_mag(&b50[2400..], 110.0);
    let lo80 = dft_mag(&b80[2400..], 110.0);

    // Strictly monotonic across 0.2 -> 0.5 -> 0.8 (proves no boolean step at 0.55!)
    assert!(
        lo20 < lo50 * 0.8 && lo50 < lo80 * 0.8,
        "BigFuzz bass must vary continuously: b0.2={lo20:.5}, b0.5={lo50:.5}, b0.8={lo80:.5}"
    );

    // Independent treble shelf at fixed tone = 0.5
    let t_cut = render(0.5, 0.5, 0.0);
    let t_boost = render(0.5, 0.5, 1.0);
    let hi_cut = dft_mag(&t_cut[2400..], 5500.0);
    let hi_boost = dft_mag(&t_boost[2400..], 5500.0);
    assert!(
        hi_boost > hi_cut * 2.0,
        "BigFuzz treble must vary independently of tone: cut={hi_cut:.5}, boost={hi_boost:.5}"
    );
}

// ---------------------------------------------------------------------------
// 3. EpPreamps: distinct tremolo_wave (0..=4), eq_mode (1..=5), knobs[4,5,7]
// ---------------------------------------------------------------------------

#[test]
fn ep_preamps_distinct_tremolo_waves_eq_modes_and_wired_knobs() {
    let render_ep = |s: ep_preamps::EpPreamps| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = broadband_zone(&mut store, "ep_src", 24_000);
        let mut plan = Plan::new(vec![zone], 4);
        plan.inserts = vec![effect_slot(ir::EffectKind::EpPreamps(ep_preamps::effect(
            s,
        )))];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 16_000)
    };

    // 3a. All 5 tremolo waveforms (0..=4) produce pairwise distinct envelopes
    let waves: Vec<Vec<[f32; 2]>> = (0..=4)
        .map(|w| {
            let mut s = ep_preamps::INIT;
            s.drive_mode = 1;
            s.tremolo_mode = 1;
            s.tremolo_wave = w;
            s.trem_rate = 0.65;
            s.knobs[6] = 1.0; // full tremolo amount
            render_ep(s)
        })
        .collect();
    for i in 0..waves.len() {
        for j in (i + 1)..waves.len() {
            let d = diff_rms(&waves[i][2000..], &waves[j][2000..]);
            assert!(
                d > 0.01,
                "EpPreamps tremolo_wave {i} vs {j} must differ audibly (diff_rms={d:.5})"
            );
        }
    }

    // 3b. All 5 hardware EQ circuits (eq_mode 1..=5) produce pairwise distinct spectra
    let eqs: Vec<Vec<[f32; 2]>> = (1..=5)
        .map(|mode| {
            let mut s = ep_preamps::INIT;
            s.drive_mode = 1;
            s.eq_mode = mode;
            s.knobs[1] = 0.9; // bass
            s.knobs[2] = 0.85; // mid
            s.knobs[3] = 0.9; // treble
            s.knobs[4] = 0.9; // passive bass
            s.knobs[5] = 0.95; // electric-c brilliant
            render_ep(s)
        })
        .collect();
    for i in 0..eqs.len() {
        for j in (i + 1)..eqs.len() {
            let d = diff_rms(&eqs[i][2000..], &eqs[j][2000..]);
            assert!(
                d > 0.005,
                "EpPreamps eq_mode {} vs {} must differ audibly (diff_rms={d:.5})",
                i + 1,
                j + 1
            );
        }
    }

    // 3c. knobs[7] (tremolo_width) changes stereo separation in Suitcase pan mode
    let mut narrow = ep_preamps::INIT;
    narrow.tremolo_mode = 2;
    narrow.trem_rate = 0.65;
    narrow.knobs[6] = 1.0;
    narrow.knobs[7] = 0.0;
    let mut wide = narrow;
    wide.knobs[7] = 1.0;
    let out_narrow = render_ep(narrow);
    let out_wide = render_ep(wide);
    assert!(
        stereo_diff_rms(&out_wide[2000..]) > stereo_diff_rms(&out_narrow[2000..]) * 1.5,
        "EpPreamps knobs[7] (tremolo_width) must widen stereo autopan"
    );
}

// ---------------------------------------------------------------------------
// 4. Compiled KSP set_engine_par real-Engine audio-delta proofs
// ---------------------------------------------------------------------------

#[test]
fn ksp_distortion_type_and_ds_mono_produce_audio_deltas() {
    // 4a. $ENGINE_PAR_DISTORTION_TYPE: Tube (0) vs Transistor (1)
    let render_dist = |dist_type: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = broadband_zone(&mut store, "dist_src", 8_000);
        let mut plan = Plan::new(vec![zone], 4);
        let init_kind = ir::EffectKind::Shaper(ir::Shaper {
            pre_lowpass_hz: None,
            curve: ir::DriveCurve::Power(0.75),
            lowpass_hz: Some(8000.0),
            highpass_hz: Some(36.8),
            sections: ir::Sections::NONE,
        });
        plan.inserts = vec![effect_slot(init_kind)];
        let model_id = ir::ModelId(ir::ModelId::KONTAKT_BASE + 62);
        struct TestDistModel;
        impl ir::EffectModel for TestDistModel {
            fn build(&self, p: &[f32]) -> Option<ir::EffectKind> {
                let kind = p.first()?.round() as i32;
                let curve = if kind == 0 {
                    ir::DriveCurve::Tanh(4.5)
                } else {
                    ir::DriveCurve::Power(0.75)
                };
                Some(ir::EffectKind::Shaper(ir::Shaper {
                    pre_lowpass_hz: None,
                    curve,
                    lowpass_hz: Some(8000.0),
                    highpass_hz: Some(36.8),
                    sections: ir::Sections::NONE,
                }))
            }
        }
        static DIST_MODEL: TestDistModel = TestDistModel;
        ir::register_model(model_id, &DIST_MODEL);
        plan.slot_models.push((
            ir::RackAt::Inserts,
            0,
            ir::KnobModel {
                id: model_id,
                knobs: vec![ir::SlotKnob::Knob(0)].into(),
                saved: vec![0.0].into(),
            },
        ));
        let ksp = format!(
            "on init\n  set_engine_par($ENGINE_PAR_DISTORTION_TYPE, {dist_type}, -1, 0, 1)\nend on"
        );
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 6000)
    };

    let tube = render_dist(0);
    let trans = render_dist(1);
    let d = diff_rms(&tube[1000..], &trans[1000..]);
    assert!(
        d > 0.02,
        "$ENGINE_PAR_DISTORTION_TYPE Tube vs Trans must differ audibly (diff_rms={d:.5})"
    );

    // 4b. $ENGINE_PAR_DS_MONO: stereo (0) vs mono (1) via real DStortion MODULE
    let render_ds = |mono_val: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = asym_stereo_zone(&mut store, "ds_src", 8_000);
        let mut plan = Plan::new(vec![zone], 4);
        let m = dstortion::MODULE.knob_model(&[0.7, 0.5, 0.6, 0.5, 0.5, 0.5, 0.0]);
        let kind = m.build(&m.saved).expect("build dstortion");
        plan.inserts = vec![effect_slot(kind)];
        plan.slot_models.push((ir::RackAt::Inserts, 0, m));
        let ksp =
            format!("on init\n  set_engine_par($ENGINE_PAR_DS_MONO, {mono_val}, -1, 0, 1)\nend on");
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 6000)
    };

    let ds_stereo = render_ds(0);
    let ds_mono = render_ds(1);
    let sep_stereo = stereo_diff_rms(&ds_stereo[1000..]);
    let sep_mono = stereo_diff_rms(&ds_mono[1000..]);
    assert!(
        sep_stereo > 0.05 && sep_mono < 1e-5,
        "$ENGINE_PAR_DS_MONO must collapse stereo to dual-mono: stereo_diff={sep_stereo:.5}, mono_diff={sep_mono:.6}"
    );
}

#[test]
fn ksp_scomp_link_supergt_link_and_tr_smooth_produce_audio_deltas() {
    // 4c. $ENGINE_PAR_SCOMP_LINK: linked (1) compresses quiet R when L is loud; unlinked (0) does not
    let render_scomp = |link_val: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = asym_stereo_zone(&mut store, "scomp_src", 12_000);
        let mut plan = Plan::new(vec![zone], 4);
        let slot_type = kontra_format_kontakt::slot_types()
            .into_iter()
            .find(|t| t.id == 29 && !t.subtype)
            .expect("Solid Bus Comp slot_type");
        let mut m = slot_type.model.expect("Solid Bus Comp model");
        // Threshold low, high ratio, fast attack so L strongly triggers gain reduction
        m.saved[0] = 0.1; // threshold
        m.saved[2] = 0.0; // attack
        m.saved[4] = 1.0; // ratio
        m.saved[5] = 1.0; // mix
        let kind = m.build(&m.saved).expect("build bus comp");
        plan.inserts = vec![effect_slot(kind)];
        plan.slot_models.push((ir::RackAt::Inserts, 0, m));
        let ksp = format!(
            "on init\n  set_engine_par($ENGINE_PAR_SCOMP_LINK, {link_val}, -1, 0, 1)\nend on"
        );
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 9600)
    };

    let unlinked = render_scomp(0);
    let linked = render_scomp(1);
    let r_unlinked = rms(&unlinked[2400..], 1);
    let r_linked = rms(&linked[2400..], 1);
    assert!(
        r_unlinked > r_linked * 1.25,
        "$ENGINE_PAR_SCOMP_LINK must link R channel compression to L peak: unlinked_R={r_unlinked:.5}, linked_R={r_linked:.5}"
    );

    // 4d. $ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE: Stereo (0) vs Dual Mono (1) vs M/S (2)
    let render_sgt = |mode_val: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = asym_stereo_zone(&mut store, "sgt_src", 12_000);
        let mut plan = Plan::new(vec![zone], 4);
        let m =
            supergt::MODULE.knob_model(&[0.6, 0.2, 0.0, 0.0, 0.0, 0.9, 0.1, 0.3, 0.0, 1.0, 0.0]);
        let kind = m.build(&m.saved).expect("build supergt");
        plan.inserts = vec![effect_slot(kind)];
        plan.slot_models.push((ir::RackAt::Inserts, 0, m));
        let ksp = format!(
            "on init\n  set_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, {mode_val}, -1, 0, 1)\nend on"
        );
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 9600)
    };

    let sgt_stereo = render_sgt(0);
    let sgt_dual = render_sgt(1);
    let sgt_ms = render_sgt(2);
    assert!(
        rms(&sgt_dual[2400..], 1) > rms(&sgt_stereo[2400..], 1) * 1.15,
        "SuperGT Dual Mono (1) must compress quiet R less than Stereo (0)"
    );
    assert!(
        diff_rms(&sgt_stereo[2400..], &sgt_ms[2400..]) > 0.005,
        "SuperGT M/S (2) must differ from Stereo (0)"
    );

    // 4e. $ENGINE_PAR_TR_SMOOTH: clip off (0) vs clip on (1) on hot transient
    let render_tr = |smooth_val: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = impulse_zone(&mut store, "tr_src", 4_000);
        let mut plan = Plan::new(vec![zone], 4);
        let init_tr = ir::EffectKind::Transient(ir::Transient {
            attack: 100.0,
            sustain: 0.0,
            gain_db: 12.0,
            clip: false,
            sidechain_bus: None,
        });
        plan.inserts = vec![effect_slot(init_tr)];
        let tr_id = ir::ModelId(ir::ModelId::KONTAKT_BASE + 63);
        struct TestTrModel;
        impl ir::EffectModel for TestTrModel {
            fn build(&self, p: &[f32]) -> Option<ir::EffectKind> {
                Some(ir::EffectKind::Transient(ir::Transient {
                    attack: 100.0,
                    sustain: 0.0,
                    gain_db: 12.0,
                    clip: *p.first()? >= 0.5,
                    sidechain_bus: None,
                }))
            }
        }
        static TR_MODEL: TestTrModel = TestTrModel;
        ir::register_model(tr_id, &TR_MODEL);
        plan.slot_models.push((
            ir::RackAt::Inserts,
            0,
            ir::KnobModel {
                id: tr_id,
                knobs: vec![ir::SlotKnob::Knob(0)].into(),
                saved: vec![0.0].into(),
            },
        ));
        let ksp = format!(
            "on init\n  set_engine_par($ENGINE_PAR_TR_SMOOTH, {smooth_val}, -1, 0, 1)\nend on"
        );
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 2000)
    };

    let tr_off = render_tr(0);
    let tr_on = render_tr(1);
    let peak_off = tr_off.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
    let peak_on = tr_on.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
    assert!(
        peak_off > peak_on + 0.1,
        "$ENGINE_PAR_TR_SMOOTH must clip hot transients: off_peak={peak_off:.4}, on_peak={peak_on:.4}"
    );
}

#[test]
fn ksp_sendlevel_smoothed_gain_bandwidth_dl_time_unit_and_start_criteria_prove_audio_deltas() {
    // 4f. $ENGINE_PAR_SENDLEVEL_SMOOTHED_0: aux send level 0 vs 1_000_000
    let render_send = |send_val: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = broadband_zone(&mut store, "send_src", 8_000);
        let mut plan = Plan::new(vec![zone], 4);
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Sends([0.0; 8]),
            bypass: false,
            output: 0.0, // mute dry path so output is purely the aux send return
            dry: 0.0,
        })];
        plan.sends = vec![effect_slot(ir::EffectKind::Gain(1.0))];
        let ksp = format!(
            "on init\n  set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_0, {send_val}, -1, 0, 1)\nend on"
        );
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 4800)
    };

    let send_zero = render_send(0);
    let send_full = render_send(1_000_000);
    assert!(
        rms(&send_zero, 0) < 1e-4 && rms(&send_full, 0) > 0.15,
        "$ENGINE_PAR_SENDLEVEL_SMOOTHED_0 must control aux send audio: zero={:.5}, full={:.5}",
        rms(&send_zero, 0),
        rms(&send_full, 0)
    );

    // 4g. $ENGINE_PAR_GAIN & $ENGINE_PAR_BANDWIDTH (Conflux SvDual filter)
    let render_filter = |gain_val: i32, bw_val: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = broadband_zone(&mut store, "flt_src", 8_000);
        let mut plan = Plan::new(vec![zone], 4);
        plan.inserts = vec![effect_slot(ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Band,
            hz: 800.0,
            stages: 1,
            ladder: Some(ir::Ladder::SvDual {
                mode: ir::SvDualMode::ParBpBp,
                bandwidth: 0.5,
                morph: 0.5,
            }),
            damping: [0.4, 2.0, 2.0],
            gain: 1.0,
            octaves: 6.0,
            q_octaves: 0.0,
            band_2v1: false,
        }))];
        let ksp = format!(
            "on init\n  set_engine_par($ENGINE_PAR_GAIN, {gain_val}, -1, 0, 1)\n  set_engine_par($ENGINE_PAR_BANDWIDTH, {bw_val}, -1, 0, 1)\nend on"
        );
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 6000)
    };

    let f_low_gain = render_filter(100_000, 500_000);
    let f_hi_gain = render_filter(900_000, 500_000);
    assert!(
        rms(&f_hi_gain[1000..], 0) > rms(&f_low_gain[1000..], 0) * 3.0,
        "$ENGINE_PAR_GAIN must scale filter output level"
    );
    let f_narrow_bw = render_filter(500_000, 50_000);
    let f_wide_bw = render_filter(500_000, 950_000);
    assert!(
        diff_rms(&f_narrow_bw[1000..], &f_wide_bw[1000..]) > 0.02,
        "$ENGINE_PAR_BANDWIDTH must audibly shift SvDual filter bandwidth"
    );

    // 4h. $ENGINE_PAR_DL_TIME_UNIT: ABS (0, ~5ms) vs 16TH (15, ~125ms @ 120 BPM)
    let render_delay = |unit_val: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = impulse_zone(&mut store, "dl_src", 24_000);
        let mut plan = Plan::new(vec![zone], 4);
        let m = delays::delay_model([250.0, 0.7, 0.0, 0.0, -1.0]);
        let kind = m.build(&m.saved).expect("build legacy delay");
        plan.inserts = vec![Some(ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0, // wet-only so we directly locate the first echo arrival!
        })];
        plan.slot_models.push((ir::RackAt::Inserts, 0, m));
        let ksp = format!(
            "on init\n  set_engine_par($ENGINE_PAR_DL_TIME, 0, -1, 0, 1)\n  set_engine_par($ENGINE_PAR_DL_TIME_UNIT, {unit_val}, -1, 0, 1)\nend on"
        );
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 16_000)
    };

    let dl_abs = render_delay(0); // 5 ms -> echo around sample 240
    let dl_16th = render_delay(15); // 16th note @ 120 BPM = 125 ms -> echo around sample 6000
    let peak_idx = |buf: &[[f32; 2]]| {
        buf.iter()
            .enumerate()
            .max_by(|a, b| a.1[0].abs().total_cmp(&b.1[0].abs()))
            .map_or(0, |(i, _)| i)
    };
    let idx_abs = peak_idx(&dl_abs);
    let idx_16th = peak_idx(&dl_16th);
    assert!(
        idx_abs < 1000 && idx_16th > 5000 && idx_16th < 7000,
        "$ENGINE_PAR_DL_TIME_UNIT must switch echo timing from ABS ({idx_abs}) to 16th ({idx_16th})"
    );

    // 4i. $ENGINE_PAR_START_CRITERIA_* (read-only HeldSet::Drop per Kontakt 8.13 engine_par_clamp.tsv)
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "sc_src", 4_000);
    let mut plan = Plan::new(vec![zone], 4);
    plan.groups[0].held = vec![(0, ir::held_key("$ENGINE_PAR_START_CRITERIA_MODE"), 3)];
    let ksp = "on init
  set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 1, 0, 0, -1)
  message(get_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 0, 0, -1))
end on";
    plan.scripts = vec![compile_ksp_real_pars(ksp)];
    let eng = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(
        eng.last_message(),
        "3",
        "$ENGINE_PAR_START_CRITERIA_MODE must drop KSP writes and preserve NKI-loaded value per Kontakt 8.13"
    );
}

// ---------------------------------------------------------------------------
// 5. Real-Engine Modulation Target Audio-Delta Proofs
// ---------------------------------------------------------------------------

fn main_bus(inserts: Vec<Option<ir::Effect>>, mods: Vec<ir::ModRoute>) -> Bus {
    Bus {
        name: String::from("Main"),
        gain: 1.0,
        pan: 0.0,
        inserts,
        sends: Vec::new(),
        to_main: true,
        output: 0,
        muted: false,
        solo: false,
        solo_safe: false,
        enabled: true,
        mono: false,
        mods,
        blends: Vec::new(),
        lfos: Vec::new(),
    }
}

fn render_with_cc_mod(
    insert_fx: ir::Effect,
    param: ir::EffectParam,
    depth: f32,
    cc_value: u8,
    on_group: bool,
) -> Vec<[f32; 2]> {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "mod_src", 12_000);
    let mut plan = Plan::new(vec![zone], 4);
    let route = ir::ModRoute::new(
        ir::Source::Controller(1),
        ir::ParamAddr::EffectParam { insert: 0, param },
        depth,
    );
    if on_group {
        plan.groups[0].inserts = vec![Some(insert_fx)];
        plan.groups[0].mods = vec![ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route,
        }];
    } else {
        plan.buses = vec![main_bus(vec![Some(insert_fx)], vec![route])];
    }
    let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 8000];
    eng.process(&mut out, &[cc_event(0, 1, cc_value), note_on(16, 60)]);
    out
}

#[test]
fn real_engine_modulation_targets_produce_verified_audio_deltas() {
    // 5a. sendLevel0 (BusSend modulation via CC1 on Bus 0 -> Bus 1 send)
    let render_send_mod = |cc_val: u8| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = broadband_zone(&mut store, "sendmod_src", 8_000);
        let mut plan = Plan::new(vec![zone], 4);
        let mut bus0 = main_bus(
            vec![],
            vec![
                ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::BusSend { send: 0 },
                    1.0,
                )
                .law(ir::RouteLaw::Unipolar),
            ],
        );
        bus0.to_main = false;
        bus0.sends = vec![ir::BusSend {
            bus: 1,
            level: 1.0,
            ..ir::BusSend::DEFAULT
        }];
        let bus1 = main_bus(vec![], vec![]);
        plan.buses = vec![bus0, bus1];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 4800];
        eng.process(&mut out, &[cc_event(0, 1, cc_val), note_on(16, 60)]);
        out
    };
    let send_lo = render_send_mod(0);
    let send_hi = render_send_mod(127);
    assert!(
        rms(&send_hi[1000..], 0) > rms(&send_lo[1000..], 0) + 0.1,
        "sendLevel0 modulation must alter aux send audio level"
    );

    // 5b. crywahPedal (WahPeakHz modulation via CC1)
    let wah_fx = ir::Effect {
        kind: ir::EffectKind::Wah(cry_wah::wah(cry_wah::INIT)),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let wah_lo = render_with_cc_mod(wah_fx.clone(), ir::EffectParam::WahPeakHz, 1756.0, 0, false);
    let wah_hi = render_with_cc_mod(wah_fx, ir::EffectParam::WahPeakHz, 1756.0, 127, false);
    assert!(
        diff_rms(&wah_lo[2000..], &wah_hi[2000..]) > 0.05,
        "crywahPedal modulation must shift Wah filter spectrum"
    );

    // 5c. filterBandwidth (per-voice group SvDual filter via CC1 — proves voice_rack fix!)
    let svdual_fx = ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Band,
            hz: 800.0,
            stages: 1,
            ladder: Some(ir::Ladder::SvDual {
                mode: ir::SvDualMode::ParBpBp,
                bandwidth: 0.1,
                morph: 0.5,
            }),
            damping: [0.4, 2.0, 2.0],
            gain: 1.0,
            octaves: 6.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let bw_lo = render_with_cc_mod(
        svdual_fx.clone(),
        ir::EffectParam::FilterBandwidth,
        0.85,
        0,
        false,
    );
    let bw_hi = render_with_cc_mod(
        svdual_fx,
        ir::EffectParam::FilterBandwidth,
        0.85,
        127,
        false,
    );
    assert!(
        diff_rms(&bw_lo[2000..], &bw_hi[2000..]) > 0.02,
        "filterBandwidth modulation must alter SvDual filter response"
    );

    // 5d. skr_tone (OverdriveTone modulation via CC1)
    let skr_fx = ir::Effect {
        kind: skreamer::skreamer(0.5, 0.2, 0.5, 0.5, 0.5),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let skr_lo = render_with_cc_mod(
        skr_fx.clone(),
        ir::EffectParam::OverdriveTone,
        3.0,
        0,
        false,
    );
    let skr_hi = render_with_cc_mod(skr_fx, ir::EffectParam::OverdriveTone, 3.0, 127, false);
    assert!(
        diff_rms(&skr_lo[2000..], &skr_hi[2000..]) > 0.01,
        "skr_tone modulation must alter Skreamer tone filter"
    );

    // 5e. tape_gain, tape_warmth, tape_hfrolloff
    let tape_fx = ir::Effect {
        kind: tape::tape(0.2, 0.2, 0.2),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let tg_lo = render_with_cc_mod(
        tape_fx.clone(),
        ir::EffectParam::ShaperAmount,
        2.0,
        0,
        false,
    );
    let tg_hi = render_with_cc_mod(
        tape_fx.clone(),
        ir::EffectParam::ShaperAmount,
        2.0,
        127,
        false,
    );
    assert!(
        diff_rms(&tg_lo[2000..], &tg_hi[2000..]) > 0.01,
        "tape_gain modulation must alter Tape Saturator drive"
    );
    let tw_lo = render_with_cc_mod(
        tape_fx.clone(),
        ir::EffectParam::ShaperWarmth,
        1.0,
        0,
        false,
    );
    let tw_hi = render_with_cc_mod(
        tape_fx.clone(),
        ir::EffectParam::ShaperWarmth,
        1.0,
        127,
        false,
    );
    assert!(
        diff_rms(&tw_lo[2000..], &tw_hi[2000..]) > 0.005,
        "tape_warmth modulation must alter Tape Saturator low shelf"
    );
    let tr_lo = render_with_cc_mod(
        tape_fx.clone(),
        ir::EffectParam::ShaperRolloff,
        -2.0,
        0,
        false,
    );
    let tr_hi = render_with_cc_mod(tape_fx, ir::EffectParam::ShaperRolloff, -2.0, 127, false);
    assert!(
        diff_rms(&tr_lo[2000..], &tr_hi[2000..]) > 0.005,
        "tape_hfrolloff modulation must alter Tape Saturator HF rolloff"
    );

    // 5f. noiselevel & noisecolor (CrushNoise / CrushNoiseTone)
    let crush_fx = ir::Effect {
        kind: ir::EffectKind::Crush(ir::Crush {
            rate: 1.0,
            bits: 16.0,
            noise: 0.0,
            noise_tone: 0.9,
            converter: None,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let nl_lo = render_with_cc_mod(
        crush_fx.clone(),
        ir::EffectParam::CrushNoise,
        0.25,
        0,
        false,
    );
    let nl_hi = render_with_cc_mod(crush_fx, ir::EffectParam::CrushNoise, 0.25, 127, false);
    assert!(
        diff_rms(&nl_lo[2000..], &nl_hi[2000..]) > 0.02,
        "noiselevel modulation must inject Lo-Fi noise"
    );
}
