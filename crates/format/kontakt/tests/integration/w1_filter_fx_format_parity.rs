//! Wave 1 DSP, Filter, FX Sync, `slot_types()`, and Format parity proofs.
#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;

use kontra_engine::{
    Callbacks, Controls, Engine, EnginePar, EnginePars, Event, HostNote, Plan, Region, SampleTime,
    ScriptPlan, Timed, Zone, ir,
};
use kontra_format_kontakt::{engine_pars, slot_types};
use kontra_kontakt_effects::{delays, flair};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;

fn broadband_zone(store: &mut Store, name: &str, frames: u64) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 2,
    };
    let mut bytes = Vec::with_capacity(frames as usize * 8);
    for i in 0..frames {
        let t = i as f32 / RATE as f32;
        let s = 0.25 * (std::f32::consts::TAU * 180.0 * t).sin()
            + 0.25 * (std::f32::consts::TAU * 900.0 * t).sin()
            + 0.25 * (std::f32::consts::TAU * 4200.0 * t).sin();
        bytes.extend(s.to_le_bytes());
        bytes.extend(s.to_le_bytes());
    }
    let key = BlobKey {
        file: name.into(),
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
        .expect("load broadband");
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    };
    let mut z = Zone::new(region, 60, RATE);
    z.keys = 0..=127;
    z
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

fn render_note(engine: &mut Engine, frames: usize) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0f32; 2]; frames];
    let ev = Timed {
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
    engine.process(&mut out, &[ev]);
    out
}

fn diff_rms(a: &[[f32; 2]], b: &[[f32; 2]]) -> f64 {
    let sum: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(x[0] - y[0]).powi(2))
        .sum();
    (sum / a.len().max(1) as f64).sqrt()
}

#[test]
fn dual_skf_and_monark_new_engine_pars_audibly_shape_audio_through_engine() {
    // 1. Dual SKF: $ENGINE_PAR_HP_RESONANCE, $ENGINE_PAR_LP_RESONANCE, $ENGINE_PAR_FILTER_FM
    let render_skf = |hp_res: i32, lp_res: i32, fm: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = broadband_zone(&mut store, "skf_audio", 12_000);
        let mut plan = Plan::new(vec![zone], 4);
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Band,
                hz: 3000.0,
                stages: 2,
                ladder: Some(ir::Ladder::DualSkf {
                    hp_hz: 300.0,
                    hp_res: 0.1,
                    lp_res: 0.1,
                    drive: 0.2,
                    parallel: false,
                }),
                damping: [1.5, 1.5, 2.0],
                gain: 1.0,
                octaves: 8.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let ksp = format!(
            "on init\n  set_engine_par($ENGINE_PAR_HP_RESONANCE, {hp_res}, -1, 0, 1)\n  set_engine_par($ENGINE_PAR_LP_RESONANCE, {lp_res}, -1, 0, 1)\n  set_engine_par($ENGINE_PAR_FILTER_FM, {fm}, -1, 0, 1)\nend on"
        );
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 8_000)
    };
    let skf_base = render_skf(50_000, 50_000, 100_000);
    let skf_hp = render_skf(900_000, 50_000, 100_000);
    let skf_lp = render_skf(50_000, 900_000, 100_000);
    let skf_res_low_fm = render_skf(700_000, 700_000, 50_000);
    let skf_res_hi_fm = render_skf(700_000, 700_000, 950_000);
    assert!(diff_rms(&skf_base[2000..], &skf_hp[2000..]) > 0.01);
    assert!(diff_rms(&skf_base[2000..], &skf_lp[2000..]) > 0.01);
    assert!(diff_rms(&skf_res_low_fm[2000..], &skf_res_hi_fm[2000..]) > 0.01);

    // 2. Monark: $ENGINE_PAR_FILTER_FM, $ENGINE_PAR_FILTER_FEEDBACK_TYPE, $ENGINE_PAR_FILTER_FEEDBACK
    let render_monark = |fm: i32, fb_type: &str, fb: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let zone = broadband_zone(&mut store, "monark_audio", 12_000);
        let mut plan = Plan::new(vec![zone], 4);
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 1100.0,
                stages: 2,
                ladder: Some(ir::Ladder::Monark {
                    mode: ir::MonarkMode::Lp4,
                    fm: 0.0,
                    feedback_type: 0.0,
                    feedback: 0.0,
                }),
                damping: [2.0, 1.0, 2.0],
                gain: 1.5,
                octaves: 9.0,
                q_octaves: 0.0,
                band_2v1: false,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let ksp = format!(
            "on init\n  set_engine_par($ENGINE_PAR_FILTER_FM, {fm}, -1, 0, 1)\n  set_engine_par($ENGINE_PAR_FILTER_FEEDBACK_TYPE, {fb_type}, -1, 0, 1)\n  set_engine_par($ENGINE_PAR_FILTER_FEEDBACK, {fb}, -1, 0, 1)\nend on"
        );
        plan.scripts = vec![compile_ksp_real_pars(&ksp)];
        let mut eng = Engine::new(Arc::new(plan), store.client(), RATE);
        render_note(&mut eng, 8_000)
    };
    let m_clean = render_monark(0, "$NI_FILTER_FEEDBACK_TYPE_OFF", 0);
    let m_fm = render_monark(850_000, "$NI_FILTER_FEEDBACK_TYPE_OFF", 0);
    let m_fba = render_monark(0, "$NI_FILTER_FEEDBACK_TYPE_A", 850_000);
    let m_fbb = render_monark(0, "$NI_FILTER_FEEDBACK_TYPE_B", 850_000);
    assert!(diff_rms(&m_clean[2000..], &m_fm[2000..]) > 0.01);
    assert!(diff_rms(&m_clean[2000..], &m_fba[2000..]) > 0.01);
    assert!(diff_rms(&m_clean[2000..], &m_fbb[2000..]) > 0.01);
    assert!(diff_rms(&m_fba[2000..], &m_fbb[2000..]) > 0.005);
}

#[test]
fn flair_and_legacy_mod_fx_sync_units_switch_between_hz_and_beats() {
    // Flair: $ENGINE_PAR_FLAIR_RATE_UNIT = 9 ($NI_SYNC_UNIT_QUARTER) switches to Beats.
    let mut p = flair::INIT;
    let free = flair::flair(p);
    assert!(matches!(
        free,
        ir::EffectKind::CombBank(ir::CombBank {
            rate: ir::Rate::Hz(_),
            ..
        })
    ));
    p[4] = 9.0; // quarter note
    let synced = flair::flair(p);
    assert!(matches!(
        synced,
        ir::EffectKind::CombBank(ir::CombBank { rate: ir::Rate::Beats(b), .. }) if b > 0.0
    ));

    // Legacy Chorus, Flanger, Phaser sync units
    let ch_free = delays::CHORUS.build_kind(&[0.5, 1.0, 0.0, 0.0]).unwrap();
    let ch_sync = delays::CHORUS.build_kind(&[0.5, 2.0, 0.0, 9.0]).unwrap();
    assert!(matches!(ch_free, ir::EffectKind::Delay(d) if matches!(d.rate, ir::Rate::Hz(_))));
    assert!(matches!(ch_sync, ir::EffectKind::Delay(d) if d.rate == ir::Rate::Beats(2.0)));

    let fl_free = delays::FLANGER
        .build_kind(&[0.5, 0.5, 1.0, 0.0, 2.0, 0.0])
        .unwrap();
    let fl_sync = delays::FLANGER
        .build_kind(&[0.5, 0.5, 1.0, 0.0, 2.0, 12.0])
        .unwrap();
    assert!(matches!(fl_free, ir::EffectKind::Delay(d) if matches!(d.rate, ir::Rate::Hz(_))));
    assert!(matches!(fl_sync, ir::EffectKind::Delay(d) if d.rate == ir::Rate::Beats(0.5)));

    let ph_free = delays::PHASER
        .build_kind(&[0.5, 0.5, 1.0, 0.0, 0.0])
        .unwrap();
    let ph_sync = delays::PHASER
        .build_kind(&[0.5, 0.5, 1.0, 0.0, 9.0])
        .unwrap();
    assert!(matches!(ph_free, ir::EffectKind::Phaser(p) if matches!(p.rate, ir::Rate::Hz(_))));
    assert!(matches!(ph_sync, ir::EffectKind::Phaser(p) if p.rate == ir::Rate::Beats(1.0)));

    // Verify all 3 speed-unit engine pars are registered in engine_pars()!
    let pars = engine_pars();
    for name in [
        "$ENGINE_PAR_FLAIR_RATE_UNIT",
        "$ENGINE_PAR_CH_SPEED_UNIT",
        "$ENGINE_PAR_FL_SPEED_UNIT",
        "$ENGINE_PAR_PH_SPEED_UNIT",
    ] {
        assert!(
            pars.iter().any(|p| p.name == name),
            "missing engine_par {name}"
        );
    }
}

#[test]
fn slot_types_contains_all_missing_effects_and_filters_and_upgrades_geq_and_stereo() {
    let types = slot_types();

    // All 13 newly added effect types:
    for fx_id in [3, 4, 6, 8, 14, 15, 16, 17, 20, 21, 27, 30, 45] {
        assert!(
            types
                .iter()
                .any(|t| !t.subtype && t.id == fx_id && t.effect.is_some()),
            "slot_types() missing dynamic effect type {fx_id}"
        );
    }

    // All newly added filter/EQ subtypes: EQ1/2, Formant I/II, and all Legacy filters:
    for sub_id in [22, 23, 90, 91, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 16, 17] {
        assert!(
            types
                .iter()
                .any(|t| t.subtype && t.id == sub_id && t.effect.is_some()),
            "slot_types() missing dynamic filter subtype {sub_id}"
        );
    }

    // Solid G-EQ (28) upgraded to v0x11 (16 knobs including HP/LP).
    let geq = types
        .iter()
        .find(|t| !t.subtype && t.id == 28)
        .expect("Solid G-EQ slot_type");
    let geq_model = geq.model.as_ref().expect("Solid G-EQ model");
    assert_eq!(
        geq_model.knobs.len(),
        16,
        "Solid G-EQ must use v0x11 16-knob model with HP/LP"
    );

    // Stereo Modeller (9) carries KnobModel for $ENGINE_PAR_STEREO_PSEUDO.
    let stereo = types
        .iter()
        .find(|t| !t.subtype && t.id == 9)
        .expect("Stereo Modeller slot_type");
    assert!(
        stereo.model.is_some(),
        "Stereo Modeller slot_type must carry model for STEREO_PSEUDO"
    );
}
