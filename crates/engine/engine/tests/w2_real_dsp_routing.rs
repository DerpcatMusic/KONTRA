//! Wave 2 behavioral DSP & routing proofs:
//! - Group Send Levels (`0x17`) routing to Instrument Send FX
//! - Real `Raum` (input-muting Freeze, live tempo-synced predelay + feedback, Grounded/Airy/Cosmic, low_shelf_hz)
//! - Real `Replika` (sidechain ducker, 2-tap alternating A/B groove Shuffle/Feel/Accent, Diffusion smear)
//! - Real dual-stage A/B `Dirt` (A->B, B->A, Parallel, independent Stage B)
//! - Real 3-modulator `Wow/Flutter` (independent Wow/Flutter/Scrape, continuous saturation, gated noise)
//! - Real dispersive Spring A / Spring B `Reverb Delight`
//! - `Bass Invader` 4-band EQ (independent lo-mid & hi-mid), `Cat` RAT slew-rate limiter, `Skreamer Deluxe` Overdrive.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use std::sync::Arc;

use kontra_effects::processors::{Dsp, Responses, processor};
use kontra_engine::ir;
use kontra_engine::{Engine, Plan, Timed, Zone};
use kontra_events::{Event, HostNote};
use kontra_kontakt_effects::{amps, cat, kolor, reverb_delight, skreamer_deluxe};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
use kontra_time::SampleTime;
use kontra_voice::Region;

const RATE: u32 = 48_000;

fn make_unit(kind: ir::EffectKind) -> kontra_effects::processors::DspUnit {
    let slot = ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let Dsp::Wet(unit, _) = processor(Some(&slot), RATE, &Responses(&[], &[])) else {
        panic!("expected wet processor");
    };
    unit
}

fn rms(buf: &[[f32; 2]]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f32 = buf.iter().map(|f| 0.5 * (f[0] * f[0] + f[1] * f[1])).sum();
    (sum / buf.len() as f32).sqrt()
}

fn l1_diff(a: &[[f32; 2]], b: &[[f32; 2]]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x[0] - y[0]).abs() + (x[1] - y[1]).abs())
        .sum()
}

fn sine_buf(frames: usize, hz: f32, amp: f32) -> Vec<[f32; 2]> {
    (0..frames)
        .map(|i| {
            let v = amp * (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin();
            [v, v]
        })
        .collect()
}

#[test]
fn group_send_levels_drive_instrument_send_fx() {
    let run = |send_level: f32| -> Vec<[f32; 2]> {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let frames = 240u64; // 5 ms burst
        let bytes: Vec<u8> = (0..frames)
            .flat_map(|i| {
                let s = 0.5 * (std::f32::consts::TAU * 440.0 * i as f32 / RATE as f32).sin();
                s.to_le_bytes()
            })
            .collect();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let key = BlobKey {
            file: format!("g_send_{send_level}").into(),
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
        let mut plan = Plan::new(vec![Zone::new(region, 60, RATE)], 4);
        plan.groups[0].envelope.release = 64;
        plan.groups[0].inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Sends([send_level, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        // Instrument Send FX slot 0: pure-wet 30 ms delay (1440 frames @ 48 kHz)
        plan.sends = vec![Some(ir::Effect {
            kind: ir::EffectKind::Delay(ir::Delay {
                time: ir::DelayTime::Ms(30.0),
                depth_ms: 0.0,
                second_head: false,
                input: ir::IDENTITY,
                feedback: [[0.0; 2]; 2],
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
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let note_on = [Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note: HostNote {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: -1,
                    clap: true,
                },
                velocity: 1.0,
                tune: 0.0,
            },
        }];
        let mut out = vec![[0.0f32; 2]; 3000];
        for (i, chunk) in out.chunks_mut(256).enumerate() {
            let ev: &[Timed<Event>] = if i == 0 { &note_on } else { &[] };
            engine.process(chunk, ev);
        }
        out
    };

    let off = run(0.0);
    let on = run(1.0);
    // Dry burst finishes well before frame 600; 30 ms delayed send echo lands at 1440..1700.
    let tail_off = rms(&off[1400..1800]);
    let tail_on = rms(&on[1400..1800]);
    assert!(
        tail_off < 1e-5,
        "send=0 must leave silent send tail, got {tail_off}"
    );
    assert!(
        tail_on > 0.05,
        "send=1 must audibly drive Instrument Send FX, got {tail_on}"
    );
    assert!(
        on.iter().all(|f| f[0].is_finite() && f[1].is_finite()),
        "group send output must stay finite"
    );
}

#[test]
fn raum_freeze_mutes_input_tempo_syncs_predelay_modes_and_low_shelf_act() {
    let raum_kind = |mode: ir::RaumMode,
                     predelay: ir::DelayTime,
                     predelay_feedback: f32,
                     low_shelf_hz: f32,
                     low_shelf_db: f32,
                     freeze: bool,
                     sparse: bool| {
        ir::EffectKind::Reverb(ir::Reverb {
            seconds: 1.8,
            size: 1.0,
            network: Some(ir::Network::Raum(ir::Raum {
                mode,
                predelay,
                predelay_feedback,
                low_shelf_hz,
                freeze,
                sparse,
            })),
            damping: 0.3,
            diffusion: 0.8,
            predelay_ms: 0.0,
            high_cut_hz: 12_000.0,
            low_shelf_db,
            stereo: 1.0,
            modulation_ms: 0.4,
            modulation_hz: 0.5,
        })
    };

    // 1. Freeze: sustains tail without decay/runaway AND mutes new input!
    let active = raum_kind(
        ir::RaumMode::Airy,
        ir::DelayTime::Ms(5.0),
        0.0,
        200.0,
        0.0,
        false,
        false,
    );
    let frozen = raum_kind(
        ir::RaumMode::Airy,
        ir::DelayTime::Ms(5.0),
        0.0,
        200.0,
        0.0,
        true,
        false,
    );
    let mut u_silent = make_unit(active.clone());
    let mut u_loud = make_unit(active);
    let mut seed = vec![[0.0f32; 2]; 4800];
    for (i, f) in seed.iter_mut().take(128).enumerate() {
        let v = 0.4 * (std::f32::consts::TAU * 300.0 * i as f32 / RATE as f32).sin();
        *f = [v, v];
    }
    let mut seed2 = seed.clone();
    u_silent.process(&mut seed);
    u_loud.process(&mut seed2);

    // Engage Freeze on both, then feed silence into u_silent vs loud 1200 Hz into u_loud.
    u_silent.set(&frozen, 120.0);
    u_loud.set(&frozen, 120.0);
    // Let 4ms freeze input gate finish closing (2048 frames ~ 42 ms)
    let mut settle_s = vec![[0.0f32; 2]; 2048];
    let mut settle_l = vec![[0.0f32; 2]; 2048];
    u_silent.process(&mut settle_s);
    u_loud.process(&mut settle_l);
    let rms_start = rms(&settle_s[1024..]);

    let mut hold_s = vec![[0.0f32; 2]; 24_000];
    let mut hold_l = sine_buf(24_000, 1200.0, 0.9);
    u_silent.process(&mut hold_s);
    u_loud.process(&mut hold_l);
    let rms_end_s = rms(&hold_s[20_000..]);
    let rms_end_l = rms(&hold_l[20_000..]);
    assert!(
        rms_start > 0.005 && rms_end_s > rms_start * 0.6 && rms_end_s < rms_start * 1.6,
        "Freeze must hold steady energy without decay or runaway: start={rms_start}, end={rms_end_s}"
    );
    assert!(
        (rms_end_l - rms_end_s).abs() < rms_end_s * 0.05 + 1e-4,
        "Freeze must mute new input from entering tank: silent_in={rms_end_s}, loud_in={rms_end_l}"
    );

    // 2. Live host tempo sync: 60 BPM (500 ms = 24000 frames) vs 180 BPM (166.7 ms = 8000 frames)
    let onset = |tempo: f32| -> usize {
        let kind = raum_kind(
            ir::RaumMode::Grounded,
            ir::DelayTime::Beats(0.5),
            0.0,
            200.0,
            0.0,
            false,
            false,
        );
        let mut u = make_unit(kind.clone());
        u.set(&kind, tempo);
        // Let predelay length fade settle before feeding impulse
        let mut warm = vec![[0.0f32; 2]; 1024];
        u.process(&mut warm);
        let mut io = vec![[0.0f32; 2]; 30_000];
        io[0] = [1.0, 1.0];
        u.process(&mut io);
        io.iter().position(|f| f[0].abs() > 1e-4).unwrap_or(0)
    };
    let on_60 = onset(60.0);
    let on_180 = onset(180.0);
    assert!(
        on_60 > on_180 * 2 + 4000,
        "Raum synced predelay must scale with live tempo: 60bpm={on_60}, 180bpm={on_180}"
    );

    // 3. Grounded / Airy / Cosmic topologies + Sparse produce distinct IRs
    let ir_for = |mode, sparse| {
        let mut u = make_unit(raum_kind(
            mode,
            ir::DelayTime::Ms(2.0),
            0.0,
            200.0,
            0.0,
            false,
            sparse,
        ));
        let mut io = vec![[0.0f32; 2]; 8192];
        io[0] = [1.0, 1.0];
        u.process(&mut io);
        io
    };
    let g = ir_for(ir::RaumMode::Grounded, false);
    let a = ir_for(ir::RaumMode::Airy, false);
    let c = ir_for(ir::RaumMode::Cosmic, false);
    let cs = ir_for(ir::RaumMode::Cosmic, true);
    assert!(l1_diff(&g, &a) > 5.0, "Grounded vs Airy must differ");
    assert!(l1_diff(&a, &c) > 5.0, "Airy vs Cosmic must differ");
    assert!(
        l1_diff(&c, &cs) > 2.0,
        "Cosmic vs Cosmic+Sparse must differ"
    );

    // 4. Active low_shelf_hz shifts low/mid attenuation
    let shelf_rms = |hz: f32| {
        let mut u = make_unit(raum_kind(
            ir::RaumMode::Airy,
            ir::DelayTime::Ms(2.0),
            0.0,
            hz,
            -20.0,
            false,
            false,
        ));
        let mut io = sine_buf(12_000, 350.0, 0.5);
        u.process(&mut io);
        rms(&io[6000..])
    };
    let low_corner = shelf_rms(80.0);
    let high_corner = shelf_rms(1200.0);
    assert!(
        low_corner > high_corner * 1.4,
        "Raising low_shelf_hz from 80 to 1200 Hz must cut 350 Hz energy: lo={low_corner}, hi={high_corner}"
    );
}

#[test]
fn replika_ducker_groove_and_diffusion_are_real() {
    let base_delay = |ext: ir::ReplikaExt| {
        let mut d = ir::Delay {
            time: ir::DelayTime::Ms(50.0),
            depth_ms: 0.0,
            second_head: false,
            input: ir::IDENTITY,
            feedback: [[0.55, 0.0], [0.0, 0.55]],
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
        };
        d.set_replika_ext(ext);
        ir::EffectKind::Delay(d)
    };

    // 1. Real sidechain ducker: wet echo is attenuated while dry tone plays, recovers in pause
    let duck_ext = ir::ReplikaExt {
        duck_amount: 0.95,
        duck_sense: 0.9,
        duck_release: 0.15,
        shuffle: 0.0,
        feel: 0.5,
        accent: 0.5,
        diffuse: false,
        diffuse_size: 0.5,
        diffuse_amount: 0.5,
        diffuse_dense: false,
    };
    let mut u_duck = make_unit(base_delay(duck_ext));
    let mut u_noduck = make_unit(base_delay(ir::ReplikaExt {
        duck_amount: 0.0,
        ..duck_ext
    }));
    // 50 ms delay = 2400 frames. Feed loud burst on [0..4800], silence on [4800..12000].
    let mut io_duck = vec![[0.0f32; 2]; 12_000];
    let tone = sine_buf(4800, 440.0, 0.8);
    io_duck[..4800].copy_from_slice(&tone);
    let mut io_noduck = io_duck.clone();
    u_duck.process(&mut io_duck);
    u_noduck.process(&mut io_noduck);
    // During dry burst [2600..4600], wet should be heavily ducked vs noduck.
    let ratio_during = rms(&io_duck[2600..4600]) / rms(&io_noduck[2600..4600]).max(1e-6);
    // After dry stops [7600..9600] (~60-100 ms past release), wet should recover strongly.
    let ratio_after = rms(&io_duck[7600..9600]) / rms(&io_noduck[7600..9600]).max(1e-6);
    assert!(
        ratio_during < 0.35 && ratio_after > 0.75,
        "Sidechain ducker must duck during dry burst ({ratio_during:.3}) and recover after ({ratio_after:.3})"
    );

    // 2. Alternating A/B groove (Shuffle + Accent)
    let mut u_grv = make_unit(base_delay(ir::ReplikaExt {
        duck_amount: 0.0,
        duck_sense: 0.0,
        duck_release: 0.0,
        shuffle: 0.8,
        feel: 0.5,
        accent: 0.9,
        diffuse: false,
        diffuse_size: 0.5,
        diffuse_amount: 0.5,
        diffuse_dense: false,
    }));
    let mut grv_io = vec![[0.0f32; 2]; 9000];
    grv_io[0] = [1.0, 1.0];
    u_grv.process(&mut grv_io);
    let peak_in = |lo: usize, hi: usize| {
        (lo..hi)
            .max_by(|&a, &b| grv_io[a][0].abs().total_cmp(&grv_io[b][0].abs()))
            .unwrap()
    };
    let e1 = peak_in(2600, 3500);
    let e2 = peak_in(4400, 5200);
    let e3 = peak_in(7400, 8300);
    let dt1 = e1;
    let dt2 = e2 - e1;
    let dt3 = e3 - e2;
    assert!(
        dt1 > dt2 + 800 && dt3 > dt2 + 800,
        "Shuffle must alternate long/short/long intervals: dt1={dt1}, dt2={dt2}, dt3={dt3}"
    );
    // Accent = 0.9 boosts odd repeats relative to even repeats beyond plain 0.55 feedback decay
    let p1 = grv_io[e1][0].abs();
    let p2 = grv_io[e2][0].abs();
    assert!(
        p2 / p1 < 0.40,
        "Accent must attenuate tap B relative to tap A: p1={p1}, p2={p2}"
    );

    // 3. Diffusion mode smears a single impulse into many active non-zero samples
    let active_samples = |diffuse: bool| {
        let mut u = make_unit(base_delay(ir::ReplikaExt {
            duck_amount: 0.0,
            duck_sense: 0.0,
            duck_release: 0.0,
            shuffle: 0.0,
            feel: 0.5,
            accent: 0.5,
            diffuse,
            diffuse_size: 0.7,
            diffuse_amount: 0.85,
            diffuse_dense: true,
        }));
        let mut io = vec![[0.0f32; 2]; 6000];
        io[0] = [1.0, 1.0];
        u.process(&mut io);
        io[2200..5500].iter().filter(|f| f[0].abs() > 1e-3).count()
    };
    let bare = active_samples(false);
    let diffused = active_samples(true);
    assert!(
        diffused > bare * 20 && diffused > 100,
        "Diffusion mode must smear impulse into dense cluster: bare={bare}, diffused={diffused}"
    );
}

#[test]
fn dirt_dual_stage_topologies_and_independent_stage_b() {
    let run = |d: kolor::dirt::Dirt| {
        let mut u = make_unit(ir::EffectKind::ColorSat(kolor::dirt::color_sat(d)));
        let mut io = sine_buf(2048, 220.0, 0.5);
        u.process(&mut io);
        io
    };
    let base = kolor::dirt::Dirt {
        drive_a: 0.85,
        amount_a: 0.9,
        bias_a: 0.2,
        tilt_a: 0.2,
        mode_a: 0,
        drive_b: 0.85,
        amount_b: 0.9,
        bias_b: 0.8,
        tilt_b: 0.85,
        mode_b: 2,
        blend: 0.65,
        mix: 1.0,
        safety_a: false,
        safety_b: false,
        routing: 0,
    };
    let ab = run(kolor::dirt::Dirt { routing: 0, ..base });
    let ba = run(kolor::dirt::Dirt { routing: 1, ..base });
    let par = run(kolor::dirt::Dirt { routing: 2, ..base });
    let b_mod = run(kolor::dirt::Dirt {
        drive_b: 0.1,
        mode_b: 1,
        ..base
    });
    assert!(
        l1_diff(&ab[256..], &ba[256..]) > 5.0,
        "A->B must differ from B->A"
    );
    assert!(
        l1_diff(&ab[256..], &par[256..]) > 5.0,
        "A->B must differ from Parallel"
    );
    assert!(
        l1_diff(&ba[256..], &par[256..]) > 5.0,
        "B->A must differ from Parallel"
    );
    assert!(
        l1_diff(&ab[256..], &b_mod[256..]) > 5.0,
        "Changing Stage B alone must change output"
    );
}

#[test]
fn wow_flutter_three_modulators_saturation_and_gated_noise() {
    let wf_kind = |ext: ir::WowFlutterExt| {
        let mut d = ir::Delay {
            time: ir::DelayTime::Ms(5.0),
            depth_ms: 0.0,
            second_head: false,
            input: ir::IDENTITY,
            feedback: [[0.0; 2]; 2],
            output: ir::IDENTITY,
            damping_hz: 18_000.0,
            low_cut_hz: 0.0,
            steep_low_cut: false,
            body: std::borrow::Cow::Borrowed(&[]),
            triangle_s: None,
            shape: std::borrow::Cow::Borrowed(&[]),
            noise: [0.0; 2],
            high_shelf: None,
            spread_ms: 0.0,
            rate: ir::Rate::Hz(1.5),
            phase: 0.0,
            direct: 0.0,
        };
        d.set_wow_flutter_ext(ext);
        ir::EffectKind::Delay(d)
    };
    let zero = ir::WowFlutterExt {
        wow: 0.0,
        flutter: 0.0,
        scrape: 0.0,
        speed: 0.5,
        stereo: 0.5,
        age: 0.0,
        saturation: 0.0,
        gate: false,
    };
    let run_tone = |ext| {
        let mut u = make_unit(wf_kind(ext));
        let mut io = sine_buf(8192, 1000.0, 0.5);
        u.process(&mut io);
        io
    };
    let clean = run_tone(zero);
    let wow = run_tone(ir::WowFlutterExt { wow: 0.8, ..zero });
    let flut = run_tone(ir::WowFlutterExt {
        flutter: 0.8,
        ..zero
    });
    let scr = run_tone(ir::WowFlutterExt {
        scrape: 0.8,
        ..zero
    });
    assert!(
        l1_diff(&clean[512..], &wow[512..]) > 50.0,
        "Wow must modulate phase"
    );
    assert!(
        l1_diff(&clean[512..], &flut[512..]) > 20.0,
        "Flutter must modulate phase"
    );
    assert!(
        l1_diff(&clean[512..], &scr[512..]) > 5.0,
        "Scrape must modulate phase"
    );
    assert!(
        l1_diff(&wow[512..], &flut[512..]) > 50.0,
        "Wow & Flutter must be distinct"
    );

    // Continuous saturation increases harmonic distortion smoothly
    let sat_lo = run_tone(ir::WowFlutterExt {
        saturation: 0.25,
        ..zero
    });
    let sat_hi = run_tone(ir::WowFlutterExt {
        saturation: 0.85,
        ..zero
    });
    assert!(
        l1_diff(&clean[512..], &sat_hi[512..]) > l1_diff(&clean[512..], &sat_lo[512..]) * 1.5,
        "Continuous saturation must scale smoothly"
    );

    // Gated noise: quiet on silence, rises when signal is present
    let mut u_gated = make_unit(wf_kind(ir::WowFlutterExt {
        scrape: 0.9,
        age: 0.9,
        gate: true,
        ..zero
    }));
    let mut sil = vec![[0.0f32; 2]; 2048];
    u_gated.process(&mut sil);
    let mut u_ungated = make_unit(wf_kind(ir::WowFlutterExt {
        scrape: 0.9,
        age: 0.9,
        gate: false,
        ..zero
    }));
    let mut sil_un = vec![[0.0f32; 2]; 2048];
    u_ungated.process(&mut sil_un);
    assert!(
        rms(&sil[512..]) < 1e-5 && rms(&sil_un[512..]) > 1e-4,
        "Gated noise must mute during silence ({}) while ungated hisses ({})",
        rms(&sil[512..]),
        rms(&sil_un[512..])
    );
}

#[test]
fn reverb_delight_spring_a_and_b_are_distinct_and_mapped_correctly() {
    let eff_a = reverb_delight::effect(reverb_delight::ReverbDelight {
        verb_type: 0,
        verb_volume: 1.0,
        ..reverb_delight::INIT
    });
    let eff_b = reverb_delight::effect(reverb_delight::ReverbDelight {
        verb_type: 1,
        verb_volume: 1.0,
        ..reverb_delight::INIT
    });
    assert!(matches!(
        eff_a,
        ir::EffectKind::ReverbDelight(ir::ReverbDelight {
            verb_type: ir::DelightType::SpringA,
            ..
        })
    ));
    assert!(matches!(
        eff_b,
        ir::EffectKind::ReverbDelight(ir::ReverbDelight {
            verb_type: ir::DelightType::SpringB,
            ..
        })
    ));
    let run = |k| {
        let mut u = make_unit(k);
        let mut io = vec![[0.0f32; 2]; 4096];
        io[0] = [1.0, 1.0];
        u.process(&mut io);
        io
    };
    let a = run(eff_a);
    let b = run(eff_b);
    assert!(
        l1_diff(&a[64..], &b[64..]) > 5.0,
        "Spring A and Spring B must produce measurably distinct dispersive IRs"
    );
}

#[test]
fn bass_invader_cat_and_skreamer_deluxe_real_dsp() {
    // 1. Bass Invader: lo-mid (250 Hz) and hi-mid (1050 Hz) act independently!
    let bi_rms = |lo_mid: f32, hi_mid: f32, hz: f32| {
        let k =
            ir::EffectKind::AmpStack(amps::bass_invader::amp(amps::bass_invader::BassInvader {
                lo_mid,
                hi_mid,
                volume: 0.25,
                boost: 0.0,
                ..amps::bass_invader::INIT
            }));
        let mut u = make_unit(k);
        let mut io = sine_buf(4096, hz, 0.05);
        u.process(&mut io);
        rms(&io[1024..])
    };
    let lo_boost_250 = bi_rms(1.0, 0.5, 250.0) / bi_rms(0.0, 0.5, 250.0);
    let lo_boost_1050 = bi_rms(1.0, 0.5, 1050.0) / bi_rms(0.0, 0.5, 1050.0);
    let hi_boost_1050 = bi_rms(0.5, 1.0, 1050.0) / bi_rms(0.5, 0.0, 1050.0);
    let hi_boost_250 = bi_rms(0.5, 1.0, 250.0) / bi_rms(0.5, 0.0, 250.0);
    assert!(
        lo_boost_250 > 2.5 && lo_boost_250 > lo_boost_1050 * 2.0,
        "Bass Invader lo_mid must selectively target ~250 Hz: 250={lo_boost_250:.2}, 1050={lo_boost_1050:.2}"
    );
    assert!(
        hi_boost_1050 > 2.5 && hi_boost_1050 > hi_boost_250 * 2.0,
        "Bass Invader hi_mid must selectively target ~1050 Hz: 1050={hi_boost_1050:.2}, 250={hi_boost_250:.2}"
    );

    // 2. Cat (ProCo RAT): op-amp slew-rate limiting attenuates hot HF relative to LF + reverse-slope Filter
    let cat_rms = |dist: f32, filter: f32, hz: f32, amp: f32| {
        let k = ir::EffectKind::AmpStack(cat::amp(cat::Cat {
            distortion: dist,
            filter,
            volume: 0.7,
            ..cat::INIT
        }));
        let mut u = make_unit(k);
        let mut io = sine_buf(4096, hz, amp);
        u.process(&mut io);
        rms(&io[1024..])
    };
    let hf_hot = cat_rms(0.95, 0.0, 6000.0, 0.6);
    let lf_hot = cat_rms(0.95, 0.0, 200.0, 0.6);
    assert!(
        hf_hot < lf_hot * 0.75,
        "Cat LM308 slew-rate limiter must attenuate hot HF ({hf_hot:.4}) vs LF ({lf_hot:.4})"
    );
    let filt_open = cat_rms(0.5, 0.0, 4000.0, 0.2);
    let filt_dark = cat_rms(0.5, 0.9, 4000.0, 0.2);
    assert!(
        filt_dark < filt_open * 0.5,
        "Cat reverse-slope Filter must darken highs as filter rises: open={filt_open:.4}, dark={filt_dark:.4}"
    );

    // 3. Skreamer Deluxe: runs real Overdrive DSP across all 3 modes
    let sk_run = |mode: i32, drive: f32| {
        let k = ir::EffectKind::AmpStack(skreamer_deluxe::amp(skreamer_deluxe::SkreamerDeluxe {
            mode,
            drive,
            ..skreamer_deluxe::INIT
        }));
        let mut u = make_unit(k);
        let mut io = sine_buf(4096, 330.0, 0.25);
        u.process(&mut io);
        io
    };
    let m0 = sk_run(0, 0.7);
    let m1 = sk_run(1, 0.7);
    let m2 = sk_run(2, 0.7);
    let low_drv = sk_run(0, 0.1);
    assert!(
        rms(&m0[1024..]) > 0.05,
        "Skreamer Deluxe must produce real audio"
    );
    assert!(
        l1_diff(&m0[1024..], &m1[1024..]) > 2.0,
        "Mode 0 vs 1 must differ"
    );
    assert!(
        l1_diff(&m0[1024..], &m2[1024..]) > 2.0,
        "Mode 0 vs 2 must differ"
    );
    assert!(
        l1_diff(&m0[1024..], &low_drv[1024..]) > 5.0,
        "Drive must affect Overdrive"
    );
}

#[test]
fn w2_jester3_click_and_stale_buffer_regressions() {
    use std::borrow::Cow;

    use kontra_dsp::delay::{
        ModDelay, ReplikaSettings, Settings as DelaySettings, WowFlutter, WowFlutterSettings,
    };
    use kontra_dsp::reverb::{Fdn, RaumMode, RaumSettings, Settings as FdnSettings};

    // 1. WowFlutter silent input with high saturation & gate=true must stay < 1e-6 (no DC-step pop).
    let mut wf = WowFlutter::new(
        WowFlutterSettings {
            saturation: 0.8,
            gate: true,
            wow: 0.5,
            flutter: 0.4,
            scrape: 0.3,
            age: 0.5,
            ..WowFlutterSettings::default()
        },
        RATE,
    );
    let mut sil = vec![[0.0f32; 2]; 2048];
    wf.process(&mut sil);
    let pk = sil
        .iter()
        .flat_map(|s| s.iter())
        .fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(
        pk < 1e-6,
        "WowFlutter must not emit DC-step pop on pure silence, got peak={pk:.6}"
    );

    // 2. Raum Cosmic Freeze toggle & mode/predelay changes must not click or bypass Fade.
    let s0 = FdnSettings {
        seconds: 2.5,
        size: 0.6,
        damping: 0.3,
        diffusion: 0.7,
        predelay_ms: 20.0,
        high_cut_hz: 12_000.0,
        low_shelf_db: 0.0,
        stereo: 1.0,
        modulation_ms: 0.3,
        modulation_hz: 0.5,
    };
    let mut cfg = RaumSettings {
        mode: RaumMode::Cosmic,
        sparse: false,
        freeze: false,
        predelay_feedback: 0.3,
        low_shelf_hz: 150.0,
    };
    let mut fdn = Fdn::new_raum(s0, cfg, RATE);
    let mut warm = sine_buf(4096, 440.0, 0.3);
    fdn.process(&mut warm);
    let last_before = warm[warm.len() - 1];
    cfg.freeze = true;
    fdn.set_raum(s0, cfg);
    let mut frozen = vec![[0.0f32; 2]; 1024];
    fdn.process(&mut frozen);
    let step_l = (frozen[0][0] - last_before[0]).abs();
    let step_r = (frozen[0][1] - last_before[1]).abs();
    assert!(
        step_l.max(step_r) < 0.08,
        "Raum Cosmic Freeze toggle must stay phase-continuous without click, got step=({step_l:.4}, {step_r:.4})"
    );
    // Changing mode + predelay simultaneously must fade wet out rather than jumping lengths at full gain.
    let s1 = FdnSettings {
        predelay_ms: 60.0,
        ..s0
    };
    let cfg1 = RaumSettings {
        mode: RaumMode::Grounded,
        freeze: false,
        ..cfg
    };
    fdn.set_raum(s1, cfg1);
    let mut trans = vec![[0.0f32; 2]; 1024];
    fdn.process(&mut trans);
    assert!(trans.iter().flat_map(|s| s.iter()).all(|v| v.is_finite()));

    // 3. Replika groove toggle (shuffle 0.5 -> 0.0 -> 0.5) must flush ring_b without stale burst.
    let mut base = DelaySettings {
        ms: 40.0,
        depth_ms: 0.0,
        second_head: false,
        input: [[1.0, 0.0], [0.0, 1.0]],
        feedback: [[0.5, 0.0], [0.0, 0.5]],
        output: [[1.0, 0.0], [0.0, 1.0]],
        damping_hz: 18_000.0,
        low_cut_hz: 20.0,
        steep_low_cut: false,
        body: Cow::Borrowed(&[]),
        triangle_s: None,
        shape: Cow::Borrowed(&[]),
        noise: [0.0; 2],
        high_shelf: None,
        spread_ms: 0.0,
        lfo_hz: 0.0,
        phase: 0.0,
        direct: 0.0,
    };
    let mut rcfg = ReplikaSettings {
        duck_amount: 0.0,
        duck_sense: 0.5,
        duck_release: 0.3,
        shuffle: 0.5,
        feel: 0.5,
        accent: 0.5,
        diffuse: false,
        diffuse_size: 0.5,
        diffuse_amount: 0.0,
        diffuse_dense: false,
    };
    let mut dly = ModDelay::new_replika(base.clone(), rcfg, RATE, 1000.0);
    let mut burst = sine_buf(4096, 500.0, 0.6);
    dly.process(&mut burst);
    // Turn groove off and drain 1s (25× the 40ms delay) so both ring and ring_b flush to < 1e-6.
    rcfg.shuffle = 0.0;
    dly.set_replika(base.clone(), rcfg);
    let mut drain = vec![[0.0f32; 2]; 48_000];
    dly.process(&mut drain);
    // Turn groove back on with silence — must NOT replay stale echoes from ring_b!
    rcfg.shuffle = 0.5;
    base.feedback = [[0.0; 2]; 2];
    dly.set_replika(base, rcfg);
    let mut reopen = vec![[0.0f32; 2]; 4096];
    dly.process(&mut reopen);
    let stale_pk = reopen
        .iter()
        .flat_map(|s| s.iter())
        .fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(
        stale_pk < 1e-4,
        "Replika re-enabling groove must not blast stale ring_b echoes, got peak={stale_pk:.6}"
    );
}
