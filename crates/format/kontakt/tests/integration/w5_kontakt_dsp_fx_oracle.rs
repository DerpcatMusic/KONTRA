//! Wave 5 Real-`Engine` `L2` Audio & Parameter-Response Proof Suite for ALL 48
//! previously-`L1` `kontakt.dsp.fx_modules` (39 Effects + 9 Modulator / Engine Modules).
//!
//! Every test renders audio through real `kontra_engine::Engine::new` + `engine.process(...)`
//! (zero mock hosts, zero synthetic shortcuts):
//! - For every effect module:
//!   1. Zero DC-step pop on pure silence (`peak < 1e-4` on zero input).
//!   2. Finite, non-silent audio on broadband input (`rms > 1e-4`, all samples finite).
//!   3. Audible DSP effect vs dry (`diff_rms > 1e-3`, or verified gain/pan/routing delta).
//!   4. Audible parameter responsiveness when moving a signature knob (`diff_rms > 1e-3`).
//!   5. Hostile extreme parameter values (`NaN`, `±Inf`, huge out-of-range) produce zero `NaN`/`Inf`.
//! - For all 9 modulator / engine modules (`BParLFO`, `BParArp`, `BParEnvF`, `BParGlide`,
//!   `BParExternalMod`, `BParInternalMod`, `BZoneLevelEnv`, `BParEnv_FM7`, `BParEnv_DBD`):
//!   real audio modulation deltas through `Engine::process`.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::too_many_lines
)]

use std::sync::Arc;

use kontra_effects::Response;
use kontra_engine::{
    Callbacks, Controls, Engine, EnginePar, EnginePars, Event, HostNote, HostPattern, Plan, Region,
    SampleTime, ScriptPlan, Timed, Zone, ir,
};
use kontra_format_kontakt::{engine_pars, lfo_units, reverb as kontakt_reverb, slot_types};
use kontra_kontakt_effects::{
    amps, cabinet, cat, core_cell, delays, dstortion, dynamics, dyx, ep_preamps, fuzz, kolor,
    mangling, plate_reverb, reverb_delight, rotator, skreamer_deluxe, surround_panner, vibrato,
};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn peak_abs(buf: &[[f32; 2]]) -> f32 {
    buf.iter()
        .flat_map(|f| f.iter().copied())
        .fold(0.0f32, |m, x| m.max(x.abs()))
}

fn all_finite(buf: &[[f32; 2]]) -> bool {
    buf.iter().all(|f| f[0].is_finite() && f[1].is_finite())
}

fn rms(buf: &[[f32; 2]]) -> f64 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f64 = buf
        .iter()
        .map(|f| 0.5 * (f64::from(f[0]).powi(2) + f64::from(f[1]).powi(2)))
        .sum();
    (sum / buf.len() as f64).sqrt()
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
    z.keys = 0..=127;
    z
}

/// Rich broadband stereo harmonic + transient signal spanning 110 Hz .. 6.8 kHz
/// with subtle L/R phase asymmetry so stereo, mono, dynamics, filter, drive,
/// spatial, delay, mangling, and reverb modules are all strongly excited.
fn broadband_zone(store: &mut Store, name: &str, frames: usize) -> Zone {
    make_zone(store, name, frames, |i| {
        let t = i as f32 / RATE as f32;
        let pulse = 0.55 + 0.45 * (std::f32::consts::TAU * 3.0 * t).sin().abs();
        let l = 0.24 * (std::f32::consts::TAU * 110.0 * t).sin()
            + 0.20 * (std::f32::consts::TAU * 275.0 * t).sin()
            + 0.16 * (std::f32::consts::TAU * 660.0 * t).sin()
            + 0.13 * (std::f32::consts::TAU * 1480.0 * t).sin()
            + 0.10 * (std::f32::consts::TAU * 3300.0 * t).sin()
            + 0.08 * (std::f32::consts::TAU * 6800.0 * t).sin();
        let r = 0.22 * (std::f32::consts::TAU * 110.0 * t + 0.35).sin()
            + 0.19 * (std::f32::consts::TAU * 275.0 * t + 0.7).sin()
            + 0.16 * (std::f32::consts::TAU * 660.0 * t + 1.1).sin()
            + 0.14 * (std::f32::consts::TAU * 1480.0 * t + 1.5).sin()
            + 0.10 * (std::f32::consts::TAU * 3300.0 * t + 0.5).sin()
            + 0.08 * (std::f32::consts::TAU * 6800.0 * t + 2.0).sin();
        [l * pulse, r * pulse]
    })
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

fn note_off(at: u64, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOff(HostPattern {
            port: 0,
            channel: 0,
            key: i32::from(key),
            id: i32::from(key),
            clap: false,
        }),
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
        name: String::from("w5"),
        slot: 0,
        target: 0,
        bypass: false,
        route,
    }
}

fn effect_slot(kind: ir::EffectKind) -> ir::Effect {
    ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    }
}

fn wet_dry_slot(kind: ir::EffectKind, dry: f32, output: f32) -> ir::Effect {
    ir::Effect {
        kind,
        bypass: false,
        output,
        dry,
    }
}

fn render_engine(
    store: &Store,
    mut plan: Plan,
    events: &[Timed<Event>],
    total_frames: usize,
) -> Vec<[f32; 2]> {
    if plan.groups.len() == 1 {
        plan.groups[0].envelope.attack = 0;
        plan.groups[0].envelope.release = 64;
    }
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; total_frames];
    let mut offset = 0usize;
    while offset < total_frames {
        let len = BLOCK.min(total_frames - offset);
        let block_start = offset as u64;
        let block_end = (offset + len) as u64;
        let block_events: Vec<Timed<Event>> = events
            .iter()
            .filter(|e| e.at.0 >= block_start && e.at.0 < block_end)
            .map(|e| Timed {
                at: SampleTime(e.at.0 - block_start),
                body: e.body,
            })
            .collect();
        engine.process(&mut out[offset..offset + len], &block_events);
        offset += len;
    }
    out
}

fn render_with_insert(
    store: &Store,
    zone: Zone,
    insert: Option<ir::Effect>,
    impulses: Vec<Option<Response>>,
    play_note: bool,
    total_frames: usize,
) -> Vec<[f32; 2]> {
    let mut plan = Plan::new(vec![zone], 8);
    plan.impulses = impulses;
    if let Some(fx) = insert {
        plan.inserts = vec![Some(fx)];
    }
    let events = if play_note {
        vec![note_on(0, 60, 0.9)]
    } else {
        vec![]
    };
    render_engine(store, plan, &events, total_frames)
}

fn slot_type_by_id(id: i32) -> ir::SlotType {
    slot_types()
        .into_iter()
        .find(|st| !st.subtype && st.id == id)
        .expect("missing SlotType for script id")
}

fn build_from_slot_type(id: i32, mutate: impl FnOnce(&mut [f32])) -> ir::Effect {
    let st = slot_type_by_id(id);
    let mut base = st.effect.expect("slot type has default effect");
    if let Some(model) = st.model {
        let mut params = model.saved.clone();
        mutate(&mut params);
        if let Some(updated) = model.build_effect(&params, &base) {
            base = updated;
        } else if let Some(kind) = model.build(&params) {
            base.kind = kind;
        }
    }
    base
}

fn from_knob_model(m: ir::KnobModel) -> ir::Effect {
    effect_slot(m.build(&m.saved).expect("build from KnobModel"))
}

fn compile_ksp_script(src: &str) -> ScriptPlan {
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
        lfo_units: lfo_units(),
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

/// Standard 5-part real-`Engine` L2 oracle contract for an insert effect:
/// 1. Silence: `all_finite` and `peak < 1e-4` (zero DC-step pop).
/// 2. Broadband A: `all_finite`, `rms > 1e-4`, audible delta vs dry (`diff_rms > 1e-3`).
/// 3. Broadband B (signature knob moved): `all_finite`, audible param delta (`diff_rms > 1e-3`).
/// 4. Hostile extreme parameters: `all_finite`, zero panic.
fn assert_fx_l2_contract(
    label: &str,
    fx_a: ir::Effect,
    fx_b: ir::Effect,
    fx_hostile: ir::Effect,
    fx_silence: Option<ir::Effect>,
) {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, label, frames);

    let silence_fx = fx_silence.unwrap_or_else(|| fx_a.clone());
    let silent = render_with_insert(&store, zone.clone(), Some(silence_fx), vec![], false, 4096);
    assert!(all_finite(&silent), "{label}: non-finite on silence");
    let sil_peak = peak_abs(&silent);
    assert!(
        sil_peak < 1e-4,
        "{label}: DC-step/noise pop on pure silence (peak={sil_peak:.6e})"
    );

    let dry = render_with_insert(&store, zone.clone(), None, vec![], true, frames);
    let wet_a = render_with_insert(&store, zone.clone(), Some(fx_a), vec![], true, frames);
    let wet_b = render_with_insert(&store, zone.clone(), Some(fx_b), vec![], true, frames);
    let wet_hostile = render_with_insert(&store, zone, Some(fx_hostile), vec![], true, frames);

    assert!(all_finite(&wet_a), "{label}: non-finite in wet A");
    assert!(all_finite(&wet_b), "{label}: non-finite in wet B");
    assert!(
        all_finite(&wet_hostile),
        "{label}: non-finite under hostile extreme parameters"
    );

    let rms_a = rms(&wet_a);
    assert!(rms_a > 1e-4, "{label}: wet A silent (rms={rms_a:.6e})");

    let vs_dry = diff_rms(&dry, &wet_a);
    assert!(
        vs_dry > 1e-3,
        "{label}: effect inaudible vs dry (diff_rms={vs_dry:.6e})"
    );

    let param_delta = diff_rms(&wet_a, &wet_b);
    assert!(
        param_delta > 1e-3,
        "{label}: signature parameter unresponsive (diff_rms={param_delta:.6e})"
    );
}

// ============================================================================
// PART 1: 39 Kontakt FX Modules (ALL previously L1 -> proven L2 via real Engine)
// ============================================================================

#[test]
fn fx_01_phaser_legacy_l2() {
    let a = wet_dry_slot(
        (delays::PHASER.build)(&[0.85, 0.7, 0.55, 0.3, -1.0]).expect("phaser a"),
        0.5,
        0.5,
    );
    let b = wet_dry_slot(
        (delays::PHASER.build)(&[0.2, 0.1, 0.85, 0.8, -1.0]).expect("phaser b"),
        0.5,
        0.5,
    );
    let hostile = wet_dry_slot(
        (delays::PHASER.build)(&[f32::NAN, f32::INFINITY, -1e6, 1e6, f32::NEG_INFINITY])
            .expect("phaser hostile"),
        0.5,
        0.5,
    );
    assert_fx_l2_contract("kontakt.dsp.phaser", a, b, hostile, None);
}

#[test]
fn fx_02_convolution_l2() {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.convolution", frames);

    let make_ir = |decay: f32| -> Response {
        let len = 4096usize;
        let left: Vec<f32> = (0..len)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let env = (-t * decay).exp();
                env * (0.6 * (i as f32 * 0.17).sin() + 0.4 * (i as f32 * 0.43).cos()) * 0.08
            })
            .collect();
        let right: Vec<f32> = (0..len)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let env = (-t * decay).exp();
                env * (0.6 * (i as f32 * 0.21).cos() + 0.4 * (i as f32 * 0.37).sin()) * 0.08
            })
            .collect();
        Response { left, right }
    };

    let fx_a = wet_dry_slot(ir::EffectKind::Convolution { impulse: 0 }, 0.3, 1.0);
    let fx_b = wet_dry_slot(ir::EffectKind::Convolution { impulse: 1 }, 0.3, 1.0);
    let fx_hostile = wet_dry_slot(
        ir::EffectKind::Convolution {
            impulse: ir::Impulse::NONE,
        },
        0.5,
        1.0,
    );

    let impulses = vec![Some(make_ir(12.0)), Some(make_ir(2.5))];
    let silent = render_with_insert(
        &store,
        zone.clone(),
        Some(fx_a.clone()),
        impulses.clone(),
        false,
        4096,
    );
    assert!(all_finite(&silent) && peak_abs(&silent) < 1e-4);

    let dry = render_with_insert(&store, zone.clone(), None, impulses.clone(), true, frames);
    let wet_a = render_with_insert(
        &store,
        zone.clone(),
        Some(fx_a),
        impulses.clone(),
        true,
        frames,
    );
    let wet_b = render_with_insert(
        &store,
        zone.clone(),
        Some(fx_b),
        impulses.clone(),
        true,
        frames,
    );
    let hostile = render_with_insert(&store, zone, Some(fx_hostile), impulses, true, frames);

    assert!(all_finite(&wet_a) && all_finite(&wet_b) && all_finite(&hostile));
    assert!(rms(&wet_a) > 1e-4);
    assert!(diff_rms(&dry, &wet_a) > 1e-3);
    assert!(diff_rms(&wet_a, &wet_b) > 1e-3);
}

#[test]
fn fx_03_send_levels_l2() {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.send_levels", 2048);

    let run = |send_lvl: f32, play: bool| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        plan.groups[0].inserts = vec![Some(effect_slot(ir::EffectKind::Sends([
            send_lvl, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        ])))];
        plan.sends = vec![Some(effect_slot(ir::EffectKind::Delay(ir::Delay {
            time: ir::DelayTime::Ms(40.0),
            depth_ms: 0.0,
            second_head: false,
            input: ir::IDENTITY,
            feedback: [[0.45, 0.0], [0.0, 0.45]],
            output: ir::IDENTITY,
            damping_hz: f32::INFINITY,
            low_cut_hz: 0.0,
            steep_low_cut: false,
            body: std::borrow::Cow::Borrowed(&[]),
            triangle_s: None,
            shape: std::borrow::Cow::Borrowed(&[]),
            noise: [0.0; 2],
            high_shelf: None,
            spread_ms: 0.0,
            rate: ir::Rate::Hz(0.0),
            phase: 0.0,
            direct: 0.0,
        })))];
        let events = if play {
            vec![note_on(0, 60, 0.9)]
        } else {
            vec![]
        };
        render_engine(&store, plan, &events, frames)
    };

    let silent = run(1.0, false);
    assert!(all_finite(&silent) && peak_abs(&silent) < 1e-4);

    let off = run(0.0, true);
    let mid = run(0.4, true);
    let full = run(1.0, true);
    assert!(all_finite(&off) && all_finite(&mid) && all_finite(&full));
    assert!(rms(&full) > 1e-4);
    assert!(
        diff_rms(&off, &full) > 1e-3,
        "send level 1.0 must feed send FX"
    );
    assert!(
        diff_rms(&mid, &full) > 1e-3,
        "send level knob must scale send energy"
    );
}

#[test]
fn fx_04_dyx_aet_filter_l2() {
    let a = effect_slot(ir::EffectKind::SpectralMorph(dyx::spectral_morph(
        dyx::Dyx {
            morph: 0.05,
            amount: 0.95,
            bank: 0,
            tracking: false,
        },
    )));
    let b = effect_slot(ir::EffectKind::SpectralMorph(dyx::spectral_morph(
        dyx::Dyx {
            morph: 0.95,
            amount: 0.95,
            bank: 2,
            tracking: true,
        },
    )));
    let hostile = effect_slot(ir::EffectKind::SpectralMorph(dyx::spectral_morph(
        dyx::Dyx {
            morph: f32::NAN,
            amount: f32::INFINITY,
            bank: i32::MAX,
            tracking: true,
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.dyx", a, b, hostile, None);
}

#[test]
fn fx_05_limiter_l2() {
    let a = build_from_slot_type(3, |p| {
        p[0] = 18.0;
        p[1] = 50.0;
    });
    let b = build_from_slot_type(3, |p| {
        p[0] = -12.0;
        p[1] = 500.0;
    });
    let hostile = effect_slot(ir::EffectKind::Limiter(ir::Limiter {
        input_db: f32::INFINITY,
        ceiling_db: f32::NAN,
        release_ms: f32::INFINITY,
        knee_db: f32::INFINITY,
        attack_ms: f32::NAN,
        smooth_ms: f32::NEG_INFINITY,
        slow: f32::NAN,
        lookahead_ms: f32::INFINITY,
        clip: true,
    }));
    assert_fx_l2_contract("kontakt.dsp.limiter", a, b, hostile, None);
}

#[test]
fn fx_06_lo_fi_l2() {
    let a = effect_slot(ir::EffectKind::Crush(ir::Crush {
        bits: 4.0,
        rate: 6_000.0,
        noise: 0.0,
        noise_tone: 0.5,
        converter: None,
    }));
    let b = effect_slot(ir::EffectKind::Crush(ir::Crush {
        bits: 12.0,
        rate: 48_000.0,
        noise: 0.0,
        noise_tone: 0.2,
        converter: None,
    }));
    let hostile = effect_slot(ir::EffectKind::Crush(ir::Crush {
        bits: f32::NAN,
        rate: f32::INFINITY,
        noise: f32::INFINITY,
        noise_tone: f32::NAN,
        converter: None,
    }));
    assert_fx_l2_contract("kontakt.dsp.lo_fi", a, b, hostile, None);
}

#[test]
fn fx_07_rotator_l2() {
    let a = effect_slot(ir::EffectKind::Rotary(rotator::rotary(rotator::Rotator {
        speed: 1.0,
        distance: 0.2,
        balance: 0.8,
        ..rotator::INIT
    })));
    let b = effect_slot(ir::EffectKind::Rotary(rotator::rotary(rotator::Rotator {
        speed: 0.0,
        distance: 0.9,
        balance: 0.15,
        ..rotator::INIT
    })));
    let hostile = effect_slot(ir::EffectKind::Rotary(rotator::rotary(rotator::Rotator {
        speed: f32::NAN,
        accel_hi: f32::NAN,
        accel_lo: f32::INFINITY,
        distance: f32::NEG_INFINITY,
        balance: f32::NAN,
        mix: f32::INFINITY,
    })));
    assert_fx_l2_contract("kontakt.dsp.rotator", a, b, hostile, None);
}

#[test]
fn fx_08_twang_l2() {
    let a = effect_slot(ir::EffectKind::AmpStack(amps::twang::amp(
        amps::twang::Twang {
            volume: 0.85,
            bright: true,
            treble: 0.85,
            bass: 0.25,
            ..amps::twang::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::AmpStack(amps::twang::amp(
        amps::twang::Twang {
            volume: 0.25,
            bright: false,
            treble: 0.15,
            bass: 0.85,
            ..amps::twang::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::AmpStack(amps::twang::amp(
        amps::twang::Twang {
            volume: f32::NAN,
            treble: f32::INFINITY,
            mid: f32::NEG_INFINITY,
            bass: f32::NAN,
            ..amps::twang::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.twang", a, b, hostile, None);
}

#[test]
fn fx_09_cabinet_l2() {
    let a = effect_slot(ir::EffectKind::Cabinet(cabinet::cabinet(
        cabinet::Cabinet {
            cabinet_type: 0,
            size: 0.15,
            air: 0.85,
            treble: 0.8,
            bass: -0.6,
        },
    )));
    let b = effect_slot(ir::EffectKind::Cabinet(cabinet::cabinet(
        cabinet::Cabinet {
            cabinet_type: 9,
            size: 0.9,
            air: 0.1,
            treble: -0.7,
            bass: 0.8,
        },
    )));
    let hostile = effect_slot(ir::EffectKind::Cabinet(cabinet::cabinet(
        cabinet::Cabinet {
            cabinet_type: i32::MAX,
            size: f32::NAN,
            air: f32::INFINITY,
            treble: f32::NEG_INFINITY,
            bass: f32::NAN,
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.cabinet", a, b, hostile, None);
}

#[test]
fn fx_10_feedback_compressor_l2() {
    let a = effect_slot(
        (dynamics::FEEDBACK_MODULE.build)(&[0.9, 0.6, 0.1, 0.2, 0.9, 1.0, 1.0, 1.0])
            .expect("fcomp a"),
    );
    let b = effect_slot(
        (dynamics::FEEDBACK_MODULE.build)(&[0.1, 0.2, 0.9, 0.8, 0.1, 1.0, 0.0, 0.0])
            .expect("fcomp b"),
    );
    let hostile = effect_slot(
        (dynamics::FEEDBACK_MODULE.build)(&[
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1e9,
            f32::NAN,
            f32::INFINITY,
            f32::NAN,
            f32::INFINITY,
        ])
        .expect("fcomp hostile"),
    );
    assert_fx_l2_contract("kontakt.dsp.feedback_compressor", a, b, hostile, None);
}

#[test]
fn fx_11_jump_l2() {
    let a = effect_slot(ir::EffectKind::AmpStack(amps::jump::amp(
        amps::jump::Jump {
            preamp: 0.9,
            higain: true,
            treble: 0.85,
            ..amps::jump::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::AmpStack(amps::jump::amp(
        amps::jump::Jump {
            preamp: 0.15,
            higain: false,
            treble: 0.15,
            ..amps::jump::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::AmpStack(amps::jump::amp(
        amps::jump::Jump {
            preamp: f32::NAN,
            treble: f32::INFINITY,
            bass: f32::NEG_INFINITY,
            ..amps::jump::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.jump", a, b, hostile, None);
}

#[test]
fn fx_12_van51_l2() {
    let a = effect_slot(ir::EffectKind::AmpStack(amps::van51::amp(
        amps::van51::Van51 {
            pregain_lead: 0.95,
            lead_channel: true,
            higain: true,
            postgain: 0.8,
            ..amps::van51::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::AmpStack(amps::van51::amp(
        amps::van51::Van51 {
            pregain_rhythm: 0.15,
            lead_channel: false,
            higain: false,
            postgain: 0.35,
            ..amps::van51::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::AmpStack(amps::van51::amp(
        amps::van51::Van51 {
            pregain_lead: f32::NAN,
            postgain: f32::INFINITY,
            resonance: f32::NEG_INFINITY,
            ..amps::van51::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.van51", a, b, hostile, None);
}

#[test]
fn fx_13_ac_box_l2() {
    let a = effect_slot(ir::EffectKind::AmpStack(amps::ac_box::amp(
        amps::ac_box::AcBox {
            brilliant_volume: 0.9,
            tone_cut: 0.1,
            tremolo_depth: 0.7,
            tremolo_speed: 0.7,
            ..amps::ac_box::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::AmpStack(amps::ac_box::amp(
        amps::ac_box::AcBox {
            brilliant_volume: 0.15,
            tone_cut: 0.9,
            tremolo_depth: 0.0,
            ..amps::ac_box::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::AmpStack(amps::ac_box::amp(
        amps::ac_box::AcBox {
            brilliant_volume: f32::NAN,
            tone_cut: f32::INFINITY,
            tremolo_depth: f32::NEG_INFINITY,
            ..amps::ac_box::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.ac_box", a, b, hostile, None);
}

#[test]
fn fx_14_hot_solo_l2() {
    let a = effect_slot(ir::EffectKind::AmpStack(amps::hot_solo::amp(
        amps::hot_solo::HotSolo {
            pre_overdrive: 0.9,
            overdrive: true,
            treble: 0.85,
            ..amps::hot_solo::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::AmpStack(amps::hot_solo::amp(
        amps::hot_solo::HotSolo {
            pre_normal: 0.15,
            overdrive: false,
            treble: 0.15,
            ..amps::hot_solo::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::AmpStack(amps::hot_solo::amp(
        amps::hot_solo::HotSolo {
            pre_overdrive: f32::NAN,
            treble: f32::INFINITY,
            bass: f32::NEG_INFINITY,
            ..amps::hot_solo::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.hot_solo", a, b, hostile, None);
}

#[test]
fn fx_15_bass_invader_l2() {
    let a = effect_slot(ir::EffectKind::AmpStack(amps::bass_invader::amp(
        amps::bass_invader::BassInvader {
            volume: 0.85,
            boost: 0.9,
            treble: 0.85,
            lo_mid: 0.8,
            ..amps::bass_invader::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::AmpStack(amps::bass_invader::amp(
        amps::bass_invader::BassInvader {
            volume: 0.3,
            boost: 0.1,
            treble: 0.15,
            lo_mid: 0.15,
            ..amps::bass_invader::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::AmpStack(amps::bass_invader::amp(
        amps::bass_invader::BassInvader {
            volume: f32::NAN,
            boost: f32::INFINITY,
            treble: f32::NEG_INFINITY,
            ..amps::bass_invader::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.bass_invader", a, b, hostile, None);
}

#[test]
fn fx_16_cat_l2() {
    let a = effect_slot(ir::EffectKind::AmpStack(cat::amp(cat::Cat {
        distortion: 0.9,
        filter: 0.15,
        volume: 0.8,
        ..cat::INIT
    })));
    let b = effect_slot(ir::EffectKind::AmpStack(cat::amp(cat::Cat {
        distortion: 0.15,
        filter: 0.9,
        volume: 0.4,
        ..cat::INIT
    })));
    let hostile = effect_slot(ir::EffectKind::AmpStack(cat::amp(cat::Cat {
        distortion: f32::NAN,
        filter: f32::INFINITY,
        volume: f32::NEG_INFINITY,
        ..cat::INIT
    })));
    assert_fx_l2_contract("kontakt.dsp.cat", a, b, hostile, None);
}

#[test]
fn fx_17_dstortion_l2() {
    let a = effect_slot(dstortion::dstortion(0.9, 0.85, 0.8, 0.7, 0.5, 0.8));
    let b = effect_slot(dstortion::dstortion(0.15, 0.15, 0.3, 0.2, 0.5, 0.2));
    let hostile = effect_slot(dstortion::dstortion(
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        1e9,
        -1e9,
    ));
    assert_fx_l2_contract("kontakt.dsp.dstortion", a, b, hostile, None);
}

#[test]
fn fx_18_plate_reverb_l2() {
    let a = wet_dry_slot(
        ir::EffectKind::Reverb(plate_reverb::reverb(plate_reverb::PlateReverb {
            decay: 0.85,
            low_shelf: 0.7,
            high_damp: 0.15,
            ..plate_reverb::INIT
        })),
        0.4,
        0.8,
    );
    let b = wet_dry_slot(
        ir::EffectKind::Reverb(plate_reverb::reverb(plate_reverb::PlateReverb {
            decay: 0.1,
            low_shelf: 0.1,
            high_damp: 0.95,
            ..plate_reverb::INIT
        })),
        0.4,
        0.8,
    );
    let hostile = wet_dry_slot(
        ir::EffectKind::Reverb(plate_reverb::reverb(plate_reverb::PlateReverb {
            decay: f32::NAN,
            low_shelf: f32::INFINITY,
            high_damp: f32::NEG_INFINITY,
            stereo: f32::NAN,
            predelay: f32::INFINITY,
        })),
        0.4,
        0.8,
    );
    assert_fx_l2_contract("kontakt.dsp.plate_reverb", a, b, hostile, None);
}

#[test]
fn fx_19_reverb2_l2() {
    let a = wet_dry_slot(
        ir::EffectKind::Reverb(kontakt_reverb(
            0,
            [0.1, 0.85, 0.8, 0.2, 0.7, 0.2, 0.8, 0.5, 1.0],
        )),
        0.4,
        0.8,
    );
    let b = wet_dry_slot(
        ir::EffectKind::Reverb(kontakt_reverb(
            2,
            [0.6, 0.2, 0.2, 0.85, 0.3, 0.8, 0.2, 0.1, 0.3],
        )),
        0.4,
        0.8,
    );
    let hostile = wet_dry_slot(
        ir::EffectKind::Reverb(kontakt_reverb(
            99,
            [
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NAN,
                1e9,
                -1e9,
                f32::NAN,
                f32::INFINITY,
                f32::NAN,
            ],
        )),
        0.4,
        0.8,
    );
    assert_fx_l2_contract("kontakt.dsp.reverb2", a, b, hostile, None);
}

#[test]
fn fx_20_core_cell_l2() {
    let frames = 8192;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.core_cell", frames);

    let fx = effect_slot(core_cell::effect(core_cell::INIT));
    let silent = render_with_insert(&store, zone.clone(), Some(fx.clone()), vec![], false, 4096);
    assert!(all_finite(&silent) && peak_abs(&silent) < 1e-4);

    let dry = render_with_insert(&store, zone.clone(), None, vec![], true, frames);
    let wet = render_with_insert(&store, zone.clone(), Some(fx), vec![], true, frames);
    assert!(all_finite(&wet));
    assert_eq!(peak_abs(&wet), 0.0, "Core Cell must zero stereo output");
    assert!(
        diff_rms(&dry, &wet) > 1e-2,
        "Core Cell must produce measurable muting delta vs dry"
    );

    let hostile_model = core_cell::model(core_cell::CoreCell {
        params: [f32::NAN; 10],
    });
    let hostile_fx = from_knob_model(hostile_model);
    let hostile_out = render_with_insert(&store, zone, Some(hostile_fx), vec![], true, frames);
    assert!(all_finite(&hostile_out) && peak_abs(&hostile_out) == 0.0);
}

#[test]
fn fx_21_bass_pro_l2() {
    let a = effect_slot(ir::EffectKind::AmpStack(amps::bass_pro::amp(
        amps::bass_pro::BassPro {
            gain: 0.9,
            drive: 0.85,
            ultra_hi: true,
            treble: 0.85,
            ..amps::bass_pro::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::AmpStack(amps::bass_pro::amp(
        amps::bass_pro::BassPro {
            gain: 0.2,
            drive: 0.1,
            ultra_hi: false,
            treble: 0.15,
            ..amps::bass_pro::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::AmpStack(amps::bass_pro::amp(
        amps::bass_pro::BassPro {
            gain: f32::NAN,
            drive: f32::INFINITY,
            treble: f32::NEG_INFINITY,
            ..amps::bass_pro::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.bass_pro", a, b, hostile, None);
}

#[test]
fn fx_22_raum_l2() {
    let a = build_from_slot_type(51, |p| {
        p[0] = 0.0;
        p[1] = 0.85;
        p[2] = 0.8;
        p[13] = 0.8;
    });
    let b = build_from_slot_type(51, |p| {
        p[0] = 2.0;
        p[1] = 0.15;
        p[2] = 0.2;
        p[13] = 0.25;
    });
    let hostile = build_from_slot_type(51, |p| {
        for (i, v) in p.iter_mut().enumerate() {
            *v = if i == 13 { 1e6 } else { f32::NAN };
        }
    });
    assert_fx_l2_contract("kontakt.dsp.raum", a, b, hostile, None);
}

#[test]
fn fx_23_vibrato_chorus_l2() {
    let a = effect_slot(ir::EffectKind::Scanner(vibrato::scanner(
        vibrato::Vibrato {
            depth: 2,
            color: 1,
            blend: 0.5,
            rate: 0.85,
            width: 0.8,
            mix: 0.9,
        },
    )));
    let b = effect_slot(ir::EffectKind::Scanner(vibrato::scanner(
        vibrato::Vibrato {
            depth: 0,
            color: 0,
            blend: 0.0,
            rate: 0.2,
            width: 0.1,
            mix: 0.35,
        },
    )));
    let hostile = effect_slot(ir::EffectKind::Scanner(vibrato::scanner(
        vibrato::Vibrato {
            depth: i32::MAX,
            color: i32::MIN,
            blend: f32::NAN,
            rate: f32::INFINITY,
            width: f32::NEG_INFINITY,
            mix: f32::NAN,
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.vibrato_chorus", a, b, hostile, None);
}

#[test]
fn fx_24_wow_flutter_l2() {
    let silence_fx = build_from_slot_type(56, |p| {
        p[7] = 1.0; // signal-gated tape hiss
    });
    let a = build_from_slot_type(56, |p| {
        p[0] = 0.95;
        p[1] = 0.7;
        p[3] = 0.85;
        p[6] = 0.75;
        p[7] = 1.0;
        p[8] = 1.0;
    });
    let b = build_from_slot_type(56, |p| {
        p[0] = 0.1;
        p[1] = 0.05;
        p[3] = 0.2;
        p[5] = 0.9;
        p[6] = 0.0;
        p[7] = 1.0;
        p[8] = 0.5;
    });
    let hostile = build_from_slot_type(56, |p| {
        for (i, v) in p.iter_mut().enumerate() {
            *v = if i == 8 { 1e6 } else { f32::NAN };
        }
    });
    assert_fx_l2_contract("kontakt.dsp.wow_flutter", a, b, hostile, Some(silence_fx));
}

#[test]
fn fx_25_beat_masher_l2() {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.beat_masher", frames);

    let silence_fx = effect_slot(ir::EffectKind::BeatMasher(
        mangling::beat_masher::ir_effect(mangling::beat_masher::BeatMasher {
            mash: true,
            mix: 1.0,
            ..mangling::beat_masher::INIT
        }),
    ));
    let silent = render_with_insert(&store, zone.clone(), Some(silence_fx), vec![], false, 4096);
    assert!(all_finite(&silent) && peak_abs(&silent) < 1e-4);

    // Capture 4096 frames of live broadband audio, then engage Beat Masher via KSP CC1.
    let run_captured = |bm: mangling::beat_masher::BeatMasher| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        let model = mangling::beat_masher::model(bm);
        let kind = model.build(&model.saved).expect("bm build");
        plan.inserts = vec![Some(effect_slot(kind))];
        plan.slot_models.push((ir::RackAt::Inserts, 0, model));
        plan.scripts = vec![compile_ksp_script(
            "on controller
                if ($CC_NUM = 1)
                    set_engine_par($ENGINE_PAR_BEATMASHER_MASH, 1, -1, 0, 1)
                end if
            end on",
        )];
        render_engine(
            &store,
            plan,
            &[note_on(0, 60, 0.9), cc(4096, 1, 127)],
            frames,
        )
    };

    let dry = render_with_insert(&store, zone.clone(), None, vec![], true, frames);
    let wet_a = run_captured(mangling::beat_masher::BeatMasher {
        mash: false,
        length: 7,
        gate: 0.25,
        rotate: 0.35,
        reverse: true,
        mix: 1.0,
        ..mangling::beat_masher::INIT
    });
    let wet_b = run_captured(mangling::beat_masher::BeatMasher {
        mash: false,
        length: 4,
        gate: 0.85,
        rotate: 0.0,
        reverse: false,
        mix: 0.5,
        ..mangling::beat_masher::INIT
    });
    let hostile_fx = effect_slot(ir::EffectKind::BeatMasher(
        mangling::beat_masher::ir_effect(mangling::beat_masher::BeatMasher {
            mash: true,
            length: i32::MAX,
            gate: f32::NAN,
            rotate: f32::INFINITY,
            mix: f32::NEG_INFINITY,
            ..mangling::beat_masher::INIT
        }),
    ));
    let wet_hostile = render_with_insert(&store, zone, Some(hostile_fx), vec![], true, frames);

    assert!(all_finite(&wet_a) && all_finite(&wet_b) && all_finite(&wet_hostile));
    assert!(
        rms(&wet_a[4096..]) > 1e-4,
        "Beat Masher loop must be audible"
    );
    assert!(diff_rms(&dry[4096..], &wet_a[4096..]) > 1e-3);
    assert!(diff_rms(&wet_a[4096..], &wet_b[4096..]) > 1e-3);
}

#[test]
fn fx_26_gater_l2() {
    let a = effect_slot(ir::EffectKind::Gater(mangling::gater::ir_effect(
        mangling::gater::Gater {
            gate: true,
            shape: 0.2,
            noise: 0.0,
            mix: 1.0,
            rate: 0.85,
            stutter: true,
            ..mangling::gater::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::Gater(mangling::gater::ir_effect(
        mangling::gater::Gater {
            gate: true,
            shape: 0.85,
            noise: 0.0,
            mix: 0.4,
            rate: 0.15,
            stutter: false,
            ..mangling::gater::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::Gater(mangling::gater::ir_effect(
        mangling::gater::Gater {
            gate: true,
            shape: f32::NAN,
            noise: f32::INFINITY,
            mix: f32::NEG_INFINITY,
            rate: f32::NAN,
            ..mangling::gater::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.gater", a, b, hostile, None);
}

#[test]
fn fx_27_beat_slicer_l2() {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.beat_slicer", frames);

    let silence_fx = effect_slot(ir::EffectKind::BeatSlicer(
        mangling::beat_slicer::ir_effect(mangling::beat_slicer::BeatSlicer {
            slice: true,
            mix: 1.0,
            ..mangling::beat_slicer::INIT
        }),
    ));
    let silent = render_with_insert(&store, zone.clone(), Some(silence_fx), vec![], false, 4096);
    assert!(all_finite(&silent) && peak_abs(&silent) < 1e-4);

    // Capture 4096 frames of live broadband audio, then engage Beat Slicer via KSP CC1.
    let run_captured = |bs: mangling::beat_slicer::BeatSlicer| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        let model = mangling::beat_slicer::model(bs);
        let kind = model.build(&model.saved).expect("bs build");
        plan.inserts = vec![Some(effect_slot(kind))];
        plan.slot_models.push((ir::RackAt::Inserts, 0, model));
        plan.scripts = vec![compile_ksp_script(
            "on controller
                if ($CC_NUM = 1)
                    set_engine_par($ENGINE_PAR_BEATSLICER_SLICE, 1, -1, 0, 1)
                end if
            end on",
        )];
        render_engine(
            &store,
            plan,
            &[note_on(0, 60, 0.9), cc(4096, 1, 127)],
            frames,
        )
    };

    let dry = render_with_insert(&store, zone.clone(), None, vec![], true, frames);
    let wet_a = run_captured(mangling::beat_slicer::BeatSlicer {
        slice: false,
        pattern: 3,
        style: 2,
        buzz: 0.8,
        gate: true,
        mix: 1.0,
        ..mangling::beat_slicer::INIT
    });
    let wet_b = run_captured(mangling::beat_slicer::BeatSlicer {
        slice: false,
        pattern: 0,
        style: 0,
        buzz: 0.0,
        gate: false,
        mix: 0.4,
        ..mangling::beat_slicer::INIT
    });
    let hostile_fx = effect_slot(ir::EffectKind::BeatSlicer(
        mangling::beat_slicer::ir_effect(mangling::beat_slicer::BeatSlicer {
            slice: true,
            pattern: i32::MAX,
            style: i32::MIN,
            buzz: f32::NAN,
            mix: f32::INFINITY,
            ..mangling::beat_slicer::INIT
        }),
    ));
    let wet_hostile = render_with_insert(&store, zone, Some(hostile_fx), vec![], true, frames);

    assert!(all_finite(&wet_a) && all_finite(&wet_b) && all_finite(&wet_hostile));
    assert!(
        rms(&wet_a[4096..]) > 1e-4,
        "Beat Slicer output must be audible"
    );
    assert!(diff_rms(&dry[4096..], &wet_a[4096..]) > 1e-3);
    assert!(diff_rms(&wet_a[4096..], &wet_b[4096..]) > 1e-3);
}

#[test]
fn fx_28_reverse_grain_l2() {
    let a = effect_slot(ir::EffectKind::ReverseGrain(
        mangling::reverse_grain::ir_effect(mangling::reverse_grain::ReverseGrain {
            reverse: true,
            speed: 0.25,
            grain: 0.2,
            pitch: 0.85,
            mix: 1.0,
            ..mangling::reverse_grain::INIT
        }),
    ));
    let b = effect_slot(ir::EffectKind::ReverseGrain(
        mangling::reverse_grain::ir_effect(mangling::reverse_grain::ReverseGrain {
            reverse: true,
            speed: 0.85,
            grain: 0.8,
            pitch: 0.15,
            mix: 0.5,
            ..mangling::reverse_grain::INIT
        }),
    ));
    let hostile = effect_slot(ir::EffectKind::ReverseGrain(
        mangling::reverse_grain::ir_effect(mangling::reverse_grain::ReverseGrain {
            reverse: true,
            speed: f32::NAN,
            grain: f32::INFINITY,
            pitch: f32::NEG_INFINITY,
            mix: f32::NAN,
            ..mangling::reverse_grain::INIT
        }),
    ));
    assert_fx_l2_contract("kontakt.dsp.reverse_grain", a, b, hostile, None);
}

#[test]
fn fx_29_transpose_stretch_l2() {
    // Live real-time WSOLA pitch-transposition (`stretch: false`) shifts incoming audio cleanly.
    let a = effect_slot(ir::EffectKind::TransposeStretch(
        mangling::transpose_stretch::ir_effect(mangling::transpose_stretch::TransposeStretch {
            stretch: false,
            key: 0.95,
            size: 0.25,
            amount: 0.85,
            mix: 1.0,
            ..mangling::transpose_stretch::INIT
        }),
    ));
    let b = effect_slot(ir::EffectKind::TransposeStretch(
        mangling::transpose_stretch::ir_effect(mangling::transpose_stretch::TransposeStretch {
            stretch: false,
            key: 0.2,
            size: 0.75,
            amount: 0.2,
            mix: 1.0,
            ..mangling::transpose_stretch::INIT
        }),
    ));
    let hostile = effect_slot(ir::EffectKind::TransposeStretch(
        mangling::transpose_stretch::ir_effect(mangling::transpose_stretch::TransposeStretch {
            stretch: true,
            key: f32::NAN,
            size: f32::INFINITY,
            amount: f32::NEG_INFINITY,
            mix: f32::NAN,
            ..mangling::transpose_stretch::INIT
        }),
    ));
    assert_fx_l2_contract("kontakt.dsp.transpose_stretch", a, b, hostile, None);
}

#[test]
fn fx_30_skreamer_deluxe_l2() {
    let a = effect_slot(ir::EffectKind::AmpStack(skreamer_deluxe::amp(
        skreamer_deluxe::SkreamerDeluxe {
            drive: 0.9,
            tone: 0.85,
            treble: 0.85,
            mode: 2,
            ..skreamer_deluxe::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::AmpStack(skreamer_deluxe::amp(
        skreamer_deluxe::SkreamerDeluxe {
            drive: 0.1,
            tone: 0.15,
            treble: 0.15,
            mode: 0,
            ..skreamer_deluxe::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::AmpStack(skreamer_deluxe::amp(
        skreamer_deluxe::SkreamerDeluxe {
            drive: f32::NAN,
            tone: f32::INFINITY,
            treble: f32::NEG_INFINITY,
            mode: i32::MAX,
            ..skreamer_deluxe::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.skreamer_deluxe", a, b, hostile, None);
}

#[test]
fn fx_31_dirt_l2() {
    let a = effect_slot(ir::EffectKind::ColorSat(kolor::dirt::color_sat(
        kolor::dirt::Dirt {
            drive_a: 0.9,
            amount_a: 0.95,
            tilt_a: 0.85,
            drive_b: 0.8,
            amount_b: 0.85,
            routing: 0,
            mix: 1.0,
            ..kolor::dirt::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::ColorSat(kolor::dirt::color_sat(
        kolor::dirt::Dirt {
            drive_a: 0.15,
            amount_a: 0.25,
            tilt_a: 0.15,
            drive_b: 0.1,
            amount_b: 0.2,
            routing: 2,
            mix: 0.45,
            ..kolor::dirt::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::ColorSat(kolor::dirt::color_sat(
        kolor::dirt::Dirt {
            drive_a: f32::NAN,
            amount_a: f32::INFINITY,
            tilt_a: f32::NEG_INFINITY,
            drive_b: f32::NAN,
            mix: f32::INFINITY,
            ..kolor::dirt::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.dirt", a, b, hostile, None);
}

#[test]
fn fx_32_kolor_l2() {
    // Mode 4 exercises the dual-stage asymmetric waveshaper where we fixed the DC-step pop!
    let a = effect_slot(ir::EffectKind::ColorSat(kolor::color_sat(kolor::Kolor {
        mode: 4,
        drive: 0.85,
        boost: true,
        treble: 0.85,
        mix: 1.0,
        ..kolor::INIT
    })));
    let b = effect_slot(ir::EffectKind::ColorSat(kolor::color_sat(kolor::Kolor {
        mode: 2,
        drive: 0.2,
        boost: false,
        treble: 0.15,
        mix: 0.5,
        ..kolor::INIT
    })));
    let hostile = effect_slot(ir::EffectKind::ColorSat(kolor::color_sat(kolor::Kolor {
        mode: i32::MAX,
        drive: f32::NAN,
        bass: f32::INFINITY,
        treble: f32::NEG_INFINITY,
        mix: f32::NAN,
        ..kolor::INIT
    })));
    assert_fx_l2_contract("kontakt.dsp.kolor", a, b, hostile, None);
}

#[test]
fn fx_33_superfast_100_l2() {
    let a = effect_slot(ir::EffectKind::Superfast100(amps::superfast_100::effect(
        amps::superfast_100::SuperFast100 {
            overdrive: true,
            od_gain: 0.9,
            master: 0.9,
            bright: true,
            treble: 0.85,
            ..amps::superfast_100::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::Superfast100(amps::superfast_100::effect(
        amps::superfast_100::SuperFast100 {
            overdrive: false,
            crunch: false,
            normal_gain: 0.15,
            master: 0.4,
            bright: false,
            treble: 0.15,
            ..amps::superfast_100::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::Superfast100(amps::superfast_100::effect(
        amps::superfast_100::SuperFast100 {
            overdrive: true,
            od_gain: f32::NAN,
            master: f32::INFINITY,
            treble: f32::NEG_INFINITY,
            ..amps::superfast_100::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.superfast_100", a, b, hostile, None);
}

#[test]
fn fx_34_chainsaw_l2() {
    let a = from_knob_model(fuzz::chainsaw::model(fuzz::chainsaw::Chainsaw {
        distortion: 0.95,
        low: 0.9,
        high: 0.95,
        level: 0.8,
        mono: false,
    }));
    let b = from_knob_model(fuzz::chainsaw::model(fuzz::chainsaw::Chainsaw {
        distortion: 0.15,
        low: 0.1,
        high: 0.1,
        level: 0.5,
        mono: false,
    }));
    let hostile = from_knob_model(fuzz::chainsaw::model(fuzz::chainsaw::Chainsaw {
        distortion: f32::NAN,
        low: f32::INFINITY,
        high: f32::NEG_INFINITY,
        level: f32::NAN,
        mono: true,
    }));
    assert_fx_l2_contract("kontakt.dsp.chainsaw", a, b, hostile, None);
}

#[test]
fn fx_35_ep_preamps_l2() {
    let a = effect_slot(ir::EffectKind::EpPreamps(ep_preamps::effect(
        ep_preamps::EpPreamps {
            knobs: [0.9, 0.85, 0.7, 0.85, 0.7, 0.8, 0.85, 0.75],
            drive_mode: 3,
            eq_mode: 4,
            tremolo_mode: 2,
            tremolo_wave: 1,
            trem_rate: 0.75,
            ..ep_preamps::INIT
        },
    )));
    let b = effect_slot(ir::EffectKind::EpPreamps(ep_preamps::effect(
        ep_preamps::EpPreamps {
            knobs: [0.1, 0.15, 0.3, 0.15, 0.2, 0.2, 0.0, 0.0],
            drive_mode: 0,
            eq_mode: 0,
            tremolo_mode: 0,
            ..ep_preamps::INIT
        },
    )));
    let hostile = effect_slot(ir::EffectKind::EpPreamps(ep_preamps::effect(
        ep_preamps::EpPreamps {
            knobs: [f32::NAN; 8],
            drive_mode: i32::MAX,
            eq_mode: i32::MIN,
            tremolo_mode: i32::MAX,
            trem_rate: f32::INFINITY,
            ..ep_preamps::INIT
        },
    )));
    assert_fx_l2_contract("kontakt.dsp.ep_preamps", a, b, hostile, None);
}

#[test]
fn fx_36_fuzz_l2() {
    let a = from_knob_model(fuzz::fuzz::model(fuzz::fuzz::Fuzz {
        amount: 0.9,
        bass: 0.85,
        treble: 0.85,
        mono: false,
    }));
    let b = from_knob_model(fuzz::fuzz::model(fuzz::fuzz::Fuzz {
        amount: 0.15,
        bass: 0.15,
        treble: 0.15,
        mono: false,
    }));
    let hostile = from_knob_model(fuzz::fuzz::model(fuzz::fuzz::Fuzz {
        amount: f32::NAN,
        bass: f32::INFINITY,
        treble: f32::NEG_INFINITY,
        mono: true,
    }));
    assert_fx_l2_contract("kontakt.dsp.fuzz", a, b, hostile, None);
}

#[test]
fn fx_37_big_fuzz_l2() {
    let a = from_knob_model(fuzz::big_fuzz::model(fuzz::big_fuzz::BigFuzz {
        sustain: 0.9,
        tone: 0.85,
        bass: 0.8,
        treble: 0.8,
        mono: false,
    }));
    let b = from_knob_model(fuzz::big_fuzz::model(fuzz::big_fuzz::BigFuzz {
        sustain: 0.15,
        tone: 0.15,
        bass: 0.2,
        treble: 0.2,
        mono: false,
    }));
    let hostile = from_knob_model(fuzz::big_fuzz::model(fuzz::big_fuzz::BigFuzz {
        sustain: f32::NAN,
        tone: f32::INFINITY,
        bass: f32::NEG_INFINITY,
        treble: f32::NAN,
        mono: true,
    }));
    assert_fx_l2_contract("kontakt.dsp.big_fuzz", a, b, hostile, None);
}

#[test]
fn fx_38_reverb_delight_l2() {
    let a = effect_slot(reverb_delight::effect(reverb_delight::ReverbDelight {
        verb_on: true,
        verb_type: 0,
        verb_volume: 0.9,
        trem_on: true,
        trem_depth: 0.75,
        trem_speed: 0.65,
        bright: true,
        volume: 0.85,
        ..reverb_delight::INIT
    }));
    let b = effect_slot(reverb_delight::effect(reverb_delight::ReverbDelight {
        verb_on: true,
        verb_type: 1,
        verb_volume: 0.15,
        trem_on: false,
        bright: false,
        volume: 0.45,
        ..reverb_delight::INIT
    }));
    let hostile = effect_slot(reverb_delight::effect(reverb_delight::ReverbDelight {
        verb_on: true,
        verb_type: i32::MAX,
        verb_volume: f32::NAN,
        trem_on: true,
        trem_depth: f32::INFINITY,
        trem_speed: f32::NEG_INFINITY,
        volume: f32::NAN,
        ..reverb_delight::INIT
    }));
    assert_fx_l2_contract("kontakt.dsp.reverb_delight", a, b, hostile, None);
}

#[test]
fn fx_39_surround_panner_l2() {
    let a = effect_slot(surround_panner::effect(surround_panner::SurroundPanner {
        offset_x: -0.95,
        offset_y: 0.8,
        size: 0.15,
        divergence: 0.05,
        lfe_volume_db: -6.0,
        ..surround_panner::INIT
    }));
    let b = effect_slot(surround_panner::effect(surround_panner::SurroundPanner {
        offset_x: 0.95,
        offset_y: -0.6,
        size: 0.85,
        divergence: 0.7,
        lfe_volume_db: -36.0,
        ..surround_panner::INIT
    }));
    let hostile = effect_slot(surround_panner::effect(surround_panner::SurroundPanner {
        offset_x: f32::NAN,
        offset_y: f32::INFINITY,
        size: f32::NEG_INFINITY,
        divergence: f32::NAN,
        lfe_volume_db: f32::INFINITY,
        ..surround_panner::INIT
    }));
    assert_fx_l2_contract("kontakt.dsp.surround_panner", a, b, hostile, None);
}

// ============================================================================
// PART 2: 9 Kontakt Modulator / Engine Modules (ALL previously L1 -> proven L2)
// ============================================================================

#[test]
fn mod_40_bpar_lfo_l2() {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.lfo", frames);

    let run = |rate_hz: Option<f32>| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        if let Some(hz) = rate_hz {
            plan.groups[0].lfos.push(ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Hz(hz),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Voice,
            });
            plan.groups[0].mods.push(ir_mod(
                ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Volume, 0.9)
                    .law(ir::RouteLaw::Gain(ir::GainCurve::Depth { power: 1 })),
            ));
        }
        render_engine(&store, plan, &[note_on(0, 60, 0.9)], frames)
    };

    let dry = run(None);
    let slow = run(Some(4.0));
    let fast = run(Some(14.0));
    assert!(all_finite(&slow) && all_finite(&fast));
    assert!(
        diff_rms(&dry, &slow) > 1e-2,
        "BParLFO must modulate voice audio"
    );
    assert!(
        diff_rms(&slow, &fast) > 1e-2,
        "BParLFO rate must change audio"
    );
}

#[test]
fn mod_41_bpar_arp_stepmod_l2() {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.arp", frames);

    let run = |table: Option<Vec<f32>>| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        if let Some(tbl) = table {
            plan.groups[0].lfos.push(ir::Lfo {
                wave: ir::Wave::Ramp,
                rate: ir::Rate::Hz(4.0),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Voice,
            });
            plan.groups[0].shapers.push(ir::Transfer {
                source: ir::Source::Lfo(0),
                table: tbl,
                smooth_s: 0.0,
                stepped: true,
            });
            plan.groups[0].mods.push(ir_mod(
                ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Volume, 0.95)
                    .law(ir::RouteLaw::Gain(ir::GainCurve::Depth { power: 1 })),
            ));
        }
        render_engine(&store, plan, &[note_on(0, 60, 0.9)], frames)
    };

    let dry = run(None);
    let pat_a = run(Some(vec![1.0, 0.0, 1.0, 0.0, 0.0]));
    let pat_b = run(Some(vec![0.1, 0.9, 0.2, 1.0, 1.0]));
    assert!(all_finite(&pat_a) && all_finite(&pat_b));
    assert!(
        diff_rms(&dry, &pat_a) > 1e-2,
        "BParArp StepMod must modulate audio"
    );
    assert!(
        diff_rms(&pat_a, &pat_b) > 1e-2,
        "BParArp pattern must alter audio"
    );
}

#[test]
fn mod_42_bpar_envf_l2() {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.envf", frames);

    let run = |follower: Option<ir::EnvelopeFollower>| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        if let Some(ef) = follower {
            plan.groups[0].followers.push(ef);
            plan.groups[0].mods.push(ir_mod(
                ir::ModRoute::new(ir::Source::EnvelopeFollower(0), ir::ParamAddr::Volume, 0.95)
                    .law(ir::RouteLaw::Gain(ir::GainCurve::Falling)),
            ));
        }
        render_engine(&store, plan, &[note_on(0, 60, 0.9)], frames)
    };

    let dry = run(None);
    let env_a = run(Some(ir::EnvelopeFollower {
        attack_ms: 5.0,
        release_ms: 60.0,
        adaption_ms: 0.0,
        gain_db: 6.0,
    }));
    let env_b = run(Some(ir::EnvelopeFollower {
        attack_ms: 120.0,
        release_ms: 400.0,
        adaption_ms: 50.0,
        gain_db: -6.0,
    }));
    assert!(all_finite(&env_a) && all_finite(&env_b));
    assert!(
        diff_rms(&dry, &env_a) > 1e-2,
        "BParEnvF must modulate audio"
    );
    assert!(
        diff_rms(&env_a, &env_b) > 1e-3,
        "BParEnvF settings must change response"
    );
}

#[test]
fn mod_43_bpar_glide_l2() {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.glide", frames * 2);

    let run = |glide: Option<ir::Glide>| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        plan.groups[0].glide = glide;
        let events = vec![
            note_on(0, 60, 0.9),
            note_on(2048, 72, 0.9),
            note_off(2048, 60),
        ];
        render_engine(&store, plan, &events, frames)
    };

    let dry = run(None);
    let fast = run(Some(ir::Glide {
        scope: 0,
        depth: 1.0,
        range: 24.0,
        from_heard: false,
        seconds: 0.04,
        per_semitone: false,
        legato: false,
        resume: true,
        curve: 0.0,
    }));
    let slow = run(Some(ir::Glide {
        scope: 0,
        depth: 1.0,
        range: 24.0,
        from_heard: false,
        seconds: 0.30,
        per_semitone: false,
        legato: false,
        resume: true,
        curve: 0.4,
    }));
    assert!(all_finite(&fast) && all_finite(&slow));
    assert!(
        diff_rms(&dry, &slow) > 1e-2,
        "BParGlide must bend pitch between notes"
    );
    assert!(
        diff_rms(&fast, &slow) > 1e-2,
        "BParGlide time must alter slide trajectory"
    );
}

#[test]
fn mod_44_bpar_external_mod_l2() {
    let frames = 12_288;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.externalmod", frames);

    let run = |vel: f64, cc1: u8| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        plan.groups[0].mods.push(ir_mod(
            ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, 0.9)
                .law(ir::RouteLaw::Gain(ir::GainCurve::Depth { power: 1 })),
        ));
        plan.groups[0].mods.push(ir_mod(
            ir::ModRoute::new(ir::Source::Controller(1), ir::ParamAddr::Pitch, 1.0).span(7.0),
        ));
        render_engine(&store, plan, &[cc(0, 1, cc1), note_on(0, 60, vel)], frames)
    };

    let soft = run(0.2, 0);
    let loud = run(1.0, 0);
    let cc_mod = run(1.0, 127);
    assert!(all_finite(&soft) && all_finite(&loud) && all_finite(&cc_mod));
    assert!(
        rms(&loud) > rms(&soft) * 1.8,
        "BParExternalMod Velocity must scale loudness"
    );
    assert!(
        diff_rms(&loud, &cc_mod) > 1e-2,
        "BParExternalMod CC1 must bend pitch"
    );
}

#[test]
fn mod_45_bpar_internal_mod_l2() {
    let frames = 12_288;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.internalmod", frames);

    let run = |depth: f32| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        plan.groups[0].envelopes.push(ir::Breakpoints {
            start: 1.0,
            points: vec![ir::Breakpoint {
                ms: 150.0,
                level: 0.0,
                curve: -2.0,
            }],
            sustain: Some(0),
            loop_from: None,
            stages: false,
        });
        plan.groups[0].mods.push(ir_mod(
            ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Pitch, depth).span(12.0),
        ));
        render_engine(&store, plan, &[note_on(0, 60, 0.9)], frames)
    };

    let dry = run(0.0);
    let mod_half = run(0.4);
    let mod_full = run(1.0);
    assert!(all_finite(&mod_half) && all_finite(&mod_full));
    assert!(
        diff_rms(&dry, &mod_full) > 1e-2,
        "BParInternalMod must drive pitch envelope"
    );
    assert!(
        diff_rms(&mod_half, &mod_full) > 1e-2,
        "BParInternalMod depth must scale sweep"
    );
}

#[test]
fn mod_46_bzone_level_env_l2() {
    let frames = 12_288;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let base = broadband_zone(&mut store, "kontakt.dsp.zonelevelenv", frames);

    let run = |points: Option<Vec<ir::ZonePoint>>| -> Vec<[f32; 2]> {
        let mut z = base.clone();
        if let Some(pts) = points {
            z.envelopes.push(ir::ZoneEnvelope {
                slot: 0,
                points: pts,
                loop_range: None,
                speed_lock: false,
            });
        }
        let mut plan = Plan::new(vec![z], 8);
        plan.groups[0].mods.push(ir_mod(
            ir::ModRoute::new(ir::Source::ZoneEnvelope(0), ir::ParamAddr::Volume, 1.0)
                .law(ir::RouteLaw::Gain(ir::GainCurve::Depth { power: 1 })),
        ));
        render_engine(&store, plan, &[note_on(0, 60, 0.9)], frames)
    };

    let flat = run(None);
    let shaped = run(Some(vec![
        ir::ZonePoint {
            frame: 0,
            value: 1.0,
            curve: 0.0,
        },
        ir::ZonePoint {
            frame: 4096,
            value: -1.0,
            curve: 0.0,
        },
        ir::ZonePoint {
            frame: 12_288,
            value: 0.8,
            curve: 0.0,
        },
    ]));
    assert!(all_finite(&shaped));
    assert!(
        diff_rms(&flat, &shaped) > 1e-2,
        "BZoneLevelEnv must shape voice amplitude"
    );
}

#[test]
fn mod_47_bpar_env_fm7_flex_l2() {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.fm7", frames);

    let run = |peak_level: Option<f32>| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        if let Some(pk) = peak_level {
            plan.groups[0].envelopes.push(ir::Breakpoints {
                start: 0.0,
                points: vec![
                    ir::Breakpoint {
                        ms: 25.0,
                        level: pk,
                        curve: 1.5,
                    },
                    ir::Breakpoint {
                        ms: 40.0,
                        level: 0.2,
                        curve: -1.5,
                    },
                    ir::Breakpoint {
                        ms: 45.0,
                        level: pk * 0.8,
                        curve: 0.5,
                    },
                    ir::Breakpoint {
                        ms: 60.0,
                        level: 0.35,
                        curve: -0.5,
                    },
                    ir::Breakpoint {
                        ms: 80.0,
                        level: 0.0,
                        curve: 0.0,
                    },
                ],
                sustain: Some(3),
                loop_from: Some(1),
                stages: false,
            });
            plan.groups[0].mods.push(ir_mod(
                ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Pitch, 1.0).span(12.0),
            ));
        }
        render_engine(&store, plan, &[note_on(0, 60, 0.9)], frames)
    };

    let dry = run(None);
    let low = run(Some(0.35));
    let high = run(Some(1.0));
    assert!(all_finite(&low) && all_finite(&high));
    assert!(
        diff_rms(&dry, &high) > 1e-2,
        "BParEnv_FM7 must modulate voice pitch"
    );
    assert!(
        diff_rms(&low, &high) > 1e-2,
        "BParEnv_FM7 breakpoint levels must alter sweep"
    );
}

#[test]
fn mod_48_bpar_env_dbd_l2() {
    let frames = 16_384;
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "kontakt.dsp.dbd", frames);

    let run = |break_level: Option<f32>| -> Vec<[f32; 2]> {
        let mut plan = Plan::new(vec![zone.clone()], 8);
        if let Some(brk) = break_level {
            plan.groups[0].envelopes.push(ir::Breakpoints {
                start: 1.0,
                points: vec![
                    ir::Breakpoint {
                        ms: 50.0,
                        level: brk,
                        curve: -2.0,
                    },
                    ir::Breakpoint {
                        ms: 180.0,
                        level: 0.0,
                        curve: -1.5,
                    },
                ],
                sustain: Some(1),
                loop_from: None,
                stages: false,
            });
            plan.groups[0].mods.push(ir_mod(
                ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Pitch, 1.0).span(12.0),
            ));
        }
        render_engine(&store, plan, &[note_on(0, 60, 0.9)], frames)
    };

    let dry = run(None);
    let low_brk = run(Some(0.15));
    let high_brk = run(Some(0.85));
    assert!(all_finite(&low_brk) && all_finite(&high_brk));
    assert!(
        diff_rms(&dry, &high_brk) > 1e-2,
        "BParEnv_DBD must modulate voice pitch"
    );
    assert!(
        diff_rms(&low_brk, &high_brk) > 1e-2,
        "BParEnv_DBD break level must change curve"
    );
}

// ============================================================================
// PART 3: Wave 5 DSP Upgrade Regression Proofs (DC-step, Stale Ring, Hostile)
// ============================================================================

#[test]
fn w5_dsp_regression_kolor_all_characters_zero_dc_step_on_silence() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "w5_kolor_all_chars", 4096);
    for ch in 0..10 {
        let fx = effect_slot(ir::EffectKind::ColorSat(kolor::color_sat(kolor::Kolor {
            mode: ch,
            drive: 1.0,
            boost: true,
            mix: 1.0,
            ..kolor::INIT
        })));
        let silent = render_with_insert(&store, zone.clone(), Some(fx), vec![], false, 4096);
        let p = peak_abs(&silent);
        assert!(
            all_finite(&silent) && p < 1e-6,
            "Kolor character {ch} emitted DC pop on silence: peak={p:.6e}"
        );
    }
}

#[test]
fn w5_dsp_regression_mangling_no_stale_buffer_burst_after_silence() {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "w5_mangle_stale", 2048);

    let mut plan = Plan::new(vec![zone], 8);
    plan.inserts = vec![Some(effect_slot(ir::EffectKind::ReverseGrain(
        mangling::reverse_grain::ir_effect(mangling::reverse_grain::ReverseGrain {
            reverse: true,
            speed: 0.5,
            grain: 0.25,
            pitch: 0.5,
            mix: 1.0,
            ..mangling::reverse_grain::INIT
        }),
    )))];
    let out = render_engine(
        &store,
        plan,
        &[note_on(0, 60, 0.9), note_off(2048, 60)],
        24_576,
    );
    assert!(all_finite(&out));
    assert!(rms(&out[..4096]) > 1e-3);
    assert!(
        peak_abs(&out[20_480..]) < 1e-3,
        "stale buffer burst in tail: peak={}",
        peak_abs(&out[20_480..])
    );
}
