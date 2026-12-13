//! Wave 3 end-to-end audio behavioral tests for Core Engine & Modulation Parity:
//! 1. HQI Interpolation Selector (Standard 2-pt Linear vs High 4-pt Hermite vs Perfect 8-pt Sinc)
//! 2. CC #64 Sustain Pedal Modes (Standard, SustainNoRetrigger, Hold/Toggle),
//!    All Notes / Sounds Off toggle, Per-Group MIDI Channel, and Sequencer Only
//! 3. Strict PolyAftertouch vs MonoAftertouch split
//! 4. Modulation Matrix Parity: LFO->LFO rate & intensity, Internal/Velocity->AHDSR stages,
//!    StepMod one-shot (free & synced), FlexEnv tempo sync & one-shot, Per-voice EnvelopeFollower
//! 5. Group Amp Phase Invert, L/R Swap, Direct Out, and Bus `-2` Bypass Insert FX

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "integration tests assert loudly on broken fixtures"
)]

use std::f64::consts::TAU;
use std::path::PathBuf;
use std::sync::Arc;

use kontra_engine::{
    Engine, Event, HostNote, HostPattern, Play, SampleTime, SustainPedal, Timed, ir,
};
use kontra_stream::{Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;

fn cc_ev(at: u64, channel: u8, cc: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xB0 | (channel & 0x0F), cc, value),
    }
}

fn poly_at_ev(at: u64, channel: u8, key: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xA0 | (channel & 0x0F), key, value),
    }
}

fn mono_at_ev(at: u64, channel: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xD0 | (channel & 0x0F), value, 0),
    }
}

fn note_on(at: u64, channel: u8, key: u8, velocity: f64) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel,
                key,
                id: -1,
                clap: false,
            },
            velocity,
            tune: 0.0,
        },
    }
}

fn note_off(at: u64, channel: u8, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOff(HostPattern {
            port: 0,
            channel: i32::from(channel),
            key: i32::from(key),
            id: -1,
            clap: false,
        }),
    }
}

struct MemSample {
    ir: ir::Sample,
    source: Arc<MemSource>,
}

fn stereo_pcm_sample(id: usize, frames: Vec<[f32; 2]>) -> MemSample {
    let mut bytes = Vec::with_capacity(frames.len() * 8);
    for [l, r] in &frames {
        bytes.extend_from_slice(&l.to_le_bytes());
        bytes.extend_from_slice(&r.to_le_bytes());
    }
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 2,
    };
    let len = bytes.len() as u64;
    let source = Arc::new(MemSource::new(fmt, bytes));
    let ir = ir::Sample {
        name: format!("mem_{id}"),
        file: PathBuf::from(format!("mem_{id}.pcm")),
        offset: id as u64,
        len: Some(len),
        channels: 2,
        frames: frames.len() as u64,
        rate: RATE,
        keystream: None,
        raw: None,
    };
    MemSample { ir, source }
}

fn dc_sample(id: usize, left: f32, right: f32, frames: usize) -> MemSample {
    stereo_pcm_sample(id, vec![[left, right]; frames])
}

fn sine_sample(id: usize, hz: f64, amp: f32, frames: usize) -> MemSample {
    let data = (0..frames)
        .map(|n| {
            let s = (TAU * hz * n as f64 / f64::from(RATE)).sin() as f32 * amp;
            [s, s]
        })
        .collect();
    stereo_pcm_sample(id, data)
}

fn zone_for(sample: usize, keys: std::ops::RangeInclusive<u8>, root: u8, end: u64) -> ir::Zone {
    ir::Zone {
        id: 0,
        sample,
        keys,
        velocities: 1..=127,
        velocity_fade: (0, 0),
        key_fade: (0, 0),
        crossfades: Vec::new(),
        root,
        tune: 0.0,
        volume_db: 0.0,
        pan: 0.0,
        start: 0,
        end,
        start_mod: 0,
        loops: Vec::new(),
        one_shot: false,
        reverse: false,
        mix: Vec::new(),
        slot: 0,
        envelopes: Vec::new(),
    }
}

fn build_engine(inst: &ir::Instrument, sources: &[Arc<MemSource>]) -> (Engine, Store) {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 2,
    };
    let (plan, _) = kontra_prepare::prepare(inst, RATE, &mut store, &|sample| {
        let src = sources
            .get(sample.offset as usize)
            .cloned()
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "missing mem sample")
            })?;
        Ok((src as Arc<dyn kontra_stream::Source>, fmt))
    });
    let engine = Engine::new(Arc::new(plan), store.client(), RATE);
    (engine, store)
}

fn render_blocks(
    engine: &mut Engine,
    total_frames: usize,
    block_size: usize,
    events: &[Timed<Event>],
) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0; 2]; total_frames];
    let mut pos = 0usize;
    while pos < total_frames {
        let len = block_size.min(total_frames - pos);
        let lo = pos as u64;
        let hi = (pos + len) as u64;
        let block_events: Vec<_> = events
            .iter()
            .copied()
            .filter(|e| e.at.0 >= lo && e.at.0 < hi)
            .collect();
        engine.process(&mut out[pos..pos + len], &block_events);
        pos += len;
    }
    out
}

fn rms_channel(buf: &[[f32; 2]], ch: usize) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f64 = buf.iter().map(|f| f64::from(f[ch]).powi(2)).sum();
    (sum / buf.len() as f64).sqrt() as f32
}

fn mean_channel(buf: &[[f32; 2]], ch: usize) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f64 = buf.iter().map(|f| f64::from(f[ch])).sum();
    (sum / buf.len() as f64) as f32
}

fn peak_abs(buf: &[[f32; 2]]) -> f32 {
    buf.iter()
        .fold(0.0f32, |acc, &[l, r]| acc.max(l.abs()).max(r.abs()))
}

// ============================================================================
// 1. HQI Interpolation Selector on Sampler / DFD
// ============================================================================

#[test]
fn hqi_selector_produces_distinct_standard_high_perfect_interpolation() {
    let frames = 4096usize;
    // 7 kHz sine transposed up +7 semitones (~10.5 kHz, well below Nyquist so
    // exact analytical ground truth exists, yet steep enough that Linear,
    // 4-pt Cubic Hermite, and 8-pt Windowed Sinc differ sharply).
    let base_hz = 7_000.0;
    let sample = sine_sample(0, base_hz, 0.8, frames);

    let render_hqi = |quality: ir::Interpolation| {
        let mut group = ir::Group {
            envelope: ir::Envelope::GATE,
            zones: vec![zone_for(0, 0..=127, 60, frames as u64)],
            ..ir::Group::DEFAULT
        };
        group.set_interpolation(quality);
        let inst = ir::Instrument {
            samples: vec![sample.ir.clone()],
            groups: vec![group],
            ..ir::Instrument::DEFAULT
        };
        let (mut engine, _store) = build_engine(&inst, std::slice::from_ref(&sample.source));
        render_blocks(&mut engine, 1024, 256, &[note_on(0, 0, 67, 1.0)])
    };

    let out_std = render_hqi(ir::Interpolation::Standard);
    let out_high = render_hqi(ir::Interpolation::High);
    let out_perf = render_hqi(ir::Interpolation::Perfect);

    // Compare against the exact analytical transposed sine wave in the steady region.
    let step = (7.0f64 / 12.0).exp2();
    let rms_err = |buf: &[[f32; 2]]| -> f64 {
        let slice = &buf[128..896];
        let sum: f64 = slice
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let n = (i + 128) as f64;
                let expected = (TAU * base_hz * step * n / f64::from(RATE)).sin() * 0.8;
                (f64::from(f[0]) - expected).powi(2)
            })
            .sum();
        (sum / slice.len() as f64).sqrt()
    };

    let err_std = rms_err(&out_std);
    let err_high = rms_err(&out_high);
    let err_perf = rms_err(&out_perf);

    let diff = |a: &[[f32; 2]], b: &[[f32; 2]]| -> f32 {
        a[128..896]
            .iter()
            .zip(&b[128..896])
            .fold(0.0f32, |m, (x, y)| m.max((x[0] - y[0]).abs()))
    };
    assert!(
        diff(&out_std, &out_high) > 1e-3,
        "Standard vs High must differ: err_std={err_std}, err_high={err_high}"
    );
    assert!(
        diff(&out_high, &out_perf) > 1e-4,
        "High vs Perfect must differ: err_high={err_high}, err_perf={err_perf}"
    );
    assert!(
        err_perf < err_high && err_high < err_std,
        "Expected strictly decreasing interpolation error Perfect < High < Standard, got perf={err_perf:.6}, high={err_high:.6}, std={err_std:.6}"
    );
}

// ============================================================================
// 2. CC #64 Sustain Pedal Modes, All Notes/Sounds Off, Per-Group MIDI Ch, Seq Only
// ============================================================================

#[test]
fn sustain_pedal_modes_standard_no_retrigger_and_hold() {
    let sample = dc_sample(0, 0.25, 0.25, 48_000);
    let make_inst = |mode: ir::SustainMode| {
        let group = ir::Group {
            envelope: ir::Envelope {
                attack: 0.0,
                hold: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.005,
                ..ir::Envelope::GATE
            },
            zones: vec![zone_for(0, 0..=127, 60, 48_000)],
            ..ir::Group::DEFAULT
        };
        let mut inst = ir::Instrument {
            samples: vec![sample.ir.clone()],
            groups: vec![group],
            ..ir::Instrument::DEFAULT
        };
        inst.set_sustain_mode(mode);
        inst
    };

    // Standard Sustain: CC 64 down holds note-off; re-pressing key 60 retriggers a 2nd voice (2x level).
    {
        let (mut engine, _store) = build_engine(
            &make_inst(ir::SustainMode::Standard),
            std::slice::from_ref(&sample.source),
        );
        let events = [
            cc_ev(0, 0, 64, 127),
            note_on(0, 0, 60, 1.0),
            note_off(512, 0, 60),
            note_on(1024, 0, 60, 1.0),
            note_off(1536, 0, 60),
            cc_ev(2048, 0, 64, 0),
        ];
        let out = render_blocks(&mut engine, 3584, 256, &events);
        let held_lvl = mean_channel(&out[768..1024], 0);
        let retrig_lvl = mean_channel(&out[1280..1536], 0);
        let released_lvl = peak_abs(&out[3072..3584]);
        assert!(held_lvl > 0.20, "Standard should hold note: {held_lvl}");
        assert!(
            retrig_lvl > held_lvl * 1.6,
            "Standard should retrigger 2nd voice: held={held_lvl}, retrig={retrig_lvl}"
        );
        assert!(
            released_lvl < 0.01,
            "Standard should release on pedal up: {released_lvl}"
        );
    }

    // Sustain without Retrigger: re-pressing an already pedal-held key does NOT spawn a 2nd voice.
    {
        let (mut engine, _store) = build_engine(
            &make_inst(ir::SustainMode::NoRetrigger),
            std::slice::from_ref(&sample.source),
        );
        let events = [
            cc_ev(0, 0, 64, 127),
            note_on(0, 0, 60, 1.0),
            note_off(512, 0, 60),
            note_on(1024, 0, 60, 1.0),
            note_off(1536, 0, 60),
            cc_ev(2048, 0, 64, 0),
        ];
        let out = render_blocks(&mut engine, 3584, 256, &events);
        let held_lvl = mean_channel(&out[768..1024], 0);
        let after_repress = mean_channel(&out[1280..1536], 0);
        let released_lvl = peak_abs(&out[3072..3584]);
        assert!(held_lvl > 0.20, "NoRetrigger should hold note: {held_lvl}");
        assert!(
            (after_repress - held_lvl).abs() < 0.03,
            "NoRetrigger must suppress duplicate voice: held={held_lvl}, after_repress={after_repress}"
        );
        assert!(
            released_lvl < 0.01,
            "NoRetrigger should release on pedal up: {released_lvl}"
        );
    }

    // Hold / Toggle mode: first CC 64=127 latches ON (even after CC 64=0!); second CC 64=127 toggles OFF.
    {
        let (mut engine, _store) = build_engine(
            &make_inst(ir::SustainMode::Hold),
            std::slice::from_ref(&sample.source),
        );
        let events = [
            cc_ev(0, 0, 64, 127),
            cc_ev(256, 0, 64, 0),
            note_on(512, 0, 60, 1.0),
            note_off(1024, 0, 60),
            cc_ev(2048, 0, 64, 127),
        ];
        let out = render_blocks(&mut engine, 3584, 256, &events);
        let latched_lvl = mean_channel(&out[1536..2048], 0);
        let after_toggle_off = peak_abs(&out[3072..3584]);
        assert!(
            latched_lvl > 0.20,
            "Hold mode must stay latched after pedal release: {latched_lvl}"
        );
        assert!(
            after_toggle_off < 0.01,
            "Hold mode must release on second pedal press: {after_toggle_off}"
        );
    }

    assert_ne!(SustainPedal::Holds, SustainPedal::SustainNoRetrigger);
    assert_ne!(SustainPedal::SustainNoRetrigger, SustainPedal::Hold);
}

#[test]
fn accept_all_notes_and_sounds_off_toggle() {
    let sample = dc_sample(0, 0.5, 0.5, 48_000);
    let run_case = |accept: bool, cc: u8| {
        let group = ir::Group {
            envelope: ir::Envelope {
                attack: 0.0,
                hold: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.005,
                ..ir::Envelope::GATE
            },
            zones: vec![zone_for(0, 0..=127, 60, 48_000)],
            ..ir::Group::DEFAULT
        };
        let mut inst = ir::Instrument {
            samples: vec![sample.ir.clone()],
            groups: vec![group],
            ..ir::Instrument::DEFAULT
        };
        inst.set_accept_all_notes_off(accept);
        let (mut engine, _store) = build_engine(&inst, std::slice::from_ref(&sample.source));
        let events = [note_on(0, 0, 60, 1.0), cc_ev(512, 0, cc, 0)];
        let out = render_blocks(&mut engine, 2048, 256, &events);
        peak_abs(&out[1536..2048])
    };

    assert!(
        run_case(true, 120) < 0.01,
        "CC 120 must silence when accepted"
    );
    assert!(
        run_case(false, 120) > 0.40,
        "CC 120 must be ignored when disabled"
    );
    assert!(
        run_case(true, 123) < 0.01,
        "CC 123 must release when accepted"
    );
    assert!(
        run_case(false, 123) > 0.40,
        "CC 123 must be ignored when disabled"
    );
}

#[test]
fn per_group_midi_channel_and_sequencer_only() {
    let s0 = dc_sample(0, 0.6, 0.6, 4096);
    let s1 = dc_sample(1, 0.2, 0.2, 4096);
    let mut g0 = ir::Group {
        zones: vec![zone_for(0, 0..=127, 60, 4096)],
        ..ir::Group::DEFAULT
    };
    g0.set_midi_channel(Some(0));
    let mut g1 = ir::Group {
        zones: vec![zone_for(1, 0..=127, 60, 4096)],
        ..ir::Group::DEFAULT
    };
    g1.set_midi_channel(Some(2));
    let inst = ir::Instrument {
        samples: vec![s0.ir.clone(), s1.ir.clone()],
        groups: vec![g0, g1],
        ..ir::Instrument::DEFAULT
    };

    for (ch, expected) in [(0u8, 0.6f32), (1u8, 0.0f32), (2u8, 0.2f32)] {
        let (mut engine, _store) = build_engine(&inst, &[s0.source.clone(), s1.source.clone()]);
        let out = render_blocks(&mut engine, 1024, 256, &[note_on(0, ch, 60, 1.0)]);
        let lvl = mean_channel(&out[256..768], 0);
        assert!(
            (lvl - expected).abs() < 0.03,
            "channel {ch}: expected {expected}, got {lvl}"
        );
    }

    // Sequencer Only: silent when stopped, audible when running.
    let s_seq = dc_sample(0, 0.5, 0.5, 4096);
    let mut seq_group = ir::Group {
        zones: vec![zone_for(0, 0..=127, 60, 4096)],
        ..ir::Group::DEFAULT
    };
    seq_group.set_sequencer_only(true);
    let seq_inst = ir::Instrument {
        samples: vec![s_seq.ir.clone()],
        groups: vec![seq_group],
        ..ir::Instrument::DEFAULT
    };
    let (mut engine, _store) = build_engine(&seq_inst, std::slice::from_ref(&s_seq.source));
    engine.set_transport(Play::Stopped, 0.0, (4, 4));
    let stopped = render_blocks(&mut engine, 1024, 256, &[note_on(0, 0, 60, 1.0)]);
    assert_eq!(
        peak_abs(&stopped),
        0.0,
        "Sequencer Only group must be silent when transport is stopped"
    );

    engine.set_transport(Play::Running, 0.0, (4, 4));
    let playing = render_blocks(&mut engine, 1024, 256, &[note_on(0, 0, 60, 1.0)]);
    assert!(
        peak_abs(&playing[256..768]) > 0.40,
        "Sequencer Only group must play when transport is running"
    );
}

// ============================================================================
// 3. Separate PolyAftertouch vs MonoAftertouch
// ============================================================================

#[test]
fn poly_aftertouch_vs_mono_aftertouch_are_strictly_isolated() {
    let sample = dc_sample(0, 0.5, 0.5, 16_384);
    let build_at_inst = |source: ir::Source| {
        let vol_mod = ir::Mod {
            name: "at".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(source, ir::ParamAddr::Volume, 1.0)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        };
        let group = ir::Group {
            mods: vec![vol_mod],
            zones: vec![
                ir::Zone {
                    pan: -1.0,
                    ..zone_for(0, 60..=60, 60, 16_384)
                },
                ir::Zone {
                    pan: 1.0,
                    ..zone_for(0, 64..=64, 64, 16_384)
                },
            ],
            ..ir::Group::DEFAULT
        };
        ir::Instrument {
            samples: vec![sample.ir.clone()],
            groups: vec![group],
            ..ir::Instrument::DEFAULT
        }
    };

    // Case A: PolyPressure responds ONLY to PolyAT on its own key, NEVER to MonoAT or another key's PolyAT.
    {
        let (mut engine, _store) = build_engine(
            &build_at_inst(ir::Source::PolyPressure),
            std::slice::from_ref(&sample.source),
        );
        let events = [
            note_on(0, 0, 60, 1.0),
            note_on(0, 0, 64, 1.0),
            mono_at_ev(512, 0, 127),
            poly_at_ev(1536, 0, 60, 127),
        ];
        let out = render_blocks(&mut engine, 3072, 256, &events);
        let after_mono_l = rms_channel(&out[1024..1536], 0);
        let after_mono_r = rms_channel(&out[1024..1536], 1);
        assert!(
            after_mono_l < 0.01 && after_mono_r < 0.01,
            "PolyPressure must ignore MonoAT: L={after_mono_l}, R={after_mono_r}"
        );
        let after_poly_l = rms_channel(&out[2304..3072], 0);
        let after_poly_r = rms_channel(&out[2304..3072], 1);
        assert!(
            after_poly_l > 0.35 && after_poly_r < 0.01,
            "PolyAT(60) must modulate ONLY voice 60 (L), not voice 64 (R): L={after_poly_l}, R={after_poly_r}"
        );
    }

    // Case B: ChannelPressure responds ONLY to MonoAT (modulating BOTH voices), NEVER to PolyAT.
    {
        let (mut engine, _store) = build_engine(
            &build_at_inst(ir::Source::ChannelPressure),
            std::slice::from_ref(&sample.source),
        );
        let events = [
            note_on(0, 0, 60, 1.0),
            note_on(0, 0, 64, 1.0),
            poly_at_ev(512, 0, 60, 127),
            mono_at_ev(1536, 0, 127),
        ];
        let out = render_blocks(&mut engine, 3072, 256, &events);
        let after_poly_l = rms_channel(&out[1024..1536], 0);
        let after_poly_r = rms_channel(&out[1024..1536], 1);
        assert!(
            after_poly_l < 0.01 && after_poly_r < 0.01,
            "ChannelPressure must ignore PolyAT: L={after_poly_l}, R={after_poly_r}"
        );
        let after_mono_l = rms_channel(&out[2304..3072], 0);
        let after_mono_r = rms_channel(&out[2304..3072], 1);
        assert!(
            after_mono_l > 0.35 && after_mono_r > 0.35,
            "MonoAT must modulate BOTH voices (L and R): L={after_mono_l}, R={after_mono_r}"
        );
    }
}

// ============================================================================
// 4. Full Modulation Matrix Parity
// ============================================================================

#[test]
fn lfo_to_lfo_rate_and_intensity_modulation_and_cycle_guard() {
    let sample = dc_sample(0, 0.5, 0.5, 24_000);
    let render_with_mod =
        |enable_rate_mod: bool, enable_intensity_mod: bool, mutual_cycle: bool| {
            let mut mods = vec![ir::Mod {
                name: "lfo1_vol".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Lfo(1), ir::ParamAddr::Volume, 0.8)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            }];
            if enable_rate_mod {
                mods.push(ir::Mod {
                    name: "lfo0_to_lfo1_rate".into(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route: ir::ModRoute::new(
                        ir::Source::Lfo(0),
                        ir::ParamAddr::LfoParam {
                            lfo: 1,
                            param: ir::LfoParam::Rate,
                        },
                        1.0,
                    )
                    .span(3.0)
                    .law(ir::RouteLaw::Range([0.1, 100.0])),
                });
            }
            if enable_intensity_mod {
                mods.push(ir::Mod {
                    name: "lfo0_to_lfo1_depth".into(),
                    slot: 0,
                    target: 1,
                    bypass: false,
                    route: ir::ModRoute::new(
                        ir::Source::Lfo(0),
                        ir::ParamAddr::RouteIntensity {
                            of: ir::Source::Lfo(1),
                        },
                        0.9,
                    ),
                });
            }
            if mutual_cycle {
                mods.push(ir::Mod {
                    name: "lfo1_to_lfo0_rate".into(),
                    slot: 1,
                    target: 1,
                    bypass: false,
                    route: ir::ModRoute::new(
                        ir::Source::Lfo(1),
                        ir::ParamAddr::LfoParam {
                            lfo: 0,
                            param: ir::LfoParam::Rate,
                        },
                        0.5,
                    )
                    .span(2.0)
                    .law(ir::RouteLaw::Range([0.1, 100.0])),
                });
            }
            let group = ir::Group {
                lfos: vec![
                    ir::Lfo {
                        wave: ir::Wave::Sine,
                        rate: ir::Rate::Hz(2.0),
                        phase: 0.25,
                        fade_ms: 0.0,
                        clock: ir::Clock::Voice,
                    },
                    ir::Lfo {
                        wave: ir::Wave::Sine,
                        rate: ir::Rate::Hz(5.0),
                        phase: 0.0,
                        fade_ms: 0.0,
                        clock: ir::Clock::Voice,
                    },
                ],
                mods,
                zones: vec![zone_for(0, 0..=127, 60, 24_000)],
                ..ir::Group::DEFAULT
            };
            let inst = ir::Instrument {
                samples: vec![sample.ir.clone()],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            };
            let (mut engine, _store) = build_engine(&inst, std::slice::from_ref(&sample.source));
            render_blocks(&mut engine, 16_000, 256, &[note_on(0, 0, 60, 1.0)])
        };

    let base = render_with_mod(false, false, false);
    let rate_modded = render_with_mod(true, false, false);
    let depth_modded = render_with_mod(false, true, false);
    let cyclic = render_with_mod(true, false, true);

    let max_diff = |a: &[[f32; 2]], b: &[[f32; 2]]| -> f32 {
        a.iter()
            .zip(b)
            .fold(0.0f32, |m, (x, y)| m.max((x[0] - y[0]).abs()))
    };
    assert!(
        max_diff(&base, &rate_modded) > 0.05,
        "LFO -> LFO rate modulation must audibly shift target LFO trajectory"
    );
    assert!(
        max_diff(&base, &depth_modded) > 0.05,
        "LFO -> LFO intensity modulation must audibly shift target LFO depth"
    );
    assert!(
        cyclic.iter().all(|f| f[0].is_finite() && f[1].is_finite()),
        "Mutual LFO <-> LFO modulation must stay finite and terminate cleanly"
    );
}

#[test]
fn velocity_and_internal_mod_to_ahdsr_attack_changes_attack_time() {
    let sample = dc_sample(0, 0.5, 0.5, 16_000);
    let render_attack = |source: ir::Source, velocity: f64, depth: f32| {
        let group = ir::Group {
            envelope: ir::Envelope {
                attack: 0.08, // 80 ms base attack
                hold: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.01,
                ..ir::Envelope::GATE
            },
            lfos: vec![ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Hz(1.0),
                phase: 0.25, // starts at +1.0
                fade_ms: 0.0,
                clock: ir::Clock::Voice,
            }],
            mods: vec![ir::Mod {
                name: "attack_mod".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    source,
                    ir::ParamAddr::EnvelopeStage {
                        envelope: None,
                        stage: ir::EnvStage::Attack,
                    },
                    depth,
                )
                .law(ir::RouteLaw::Time(ir::TimeScale::Linear { power: 1 })),
            }],
            zones: vec![zone_for(0, 0..=127, 60, 16_000)],
            ..ir::Group::DEFAULT
        };
        let inst = ir::Instrument {
            samples: vec![sample.ir.clone()],
            groups: vec![group],
            ..ir::Instrument::DEFAULT
        };
        let (mut engine, _store) = build_engine(&inst, std::slice::from_ref(&sample.source));
        render_blocks(&mut engine, 4096, 256, &[note_on(0, 0, 60, velocity)])
    };

    let low_vel = render_attack(ir::Source::Velocity, 0.1, -0.8);
    let high_vel = render_attack(ir::Source::Velocity, 1.0, -0.8);
    let early_low = mean_channel(&low_vel[768..1280], 0);
    let early_high = mean_channel(&high_vel[768..1280], 0);
    assert!(
        early_high > early_low * 1.5,
        "Velocity -> AHDSR Attack must shorten attack at high velocity: low={early_low}, high={early_high}"
    );

    let no_mod = render_attack(ir::Source::Lfo(0), 1.0, 0.0);
    let lfo_mod = render_attack(ir::Source::Lfo(0), 1.0, -0.8);
    let early_unmod = mean_channel(&no_mod[768..1280], 0);
    let early_lfo = mean_channel(&lfo_mod[768..1280], 0);
    assert!(
        early_lfo > early_unmod * 1.5,
        "Internal LFO -> AHDSR Attack must shorten attack: unmod={early_unmod}, lfo={early_lfo}"
    );
}

#[test]
fn step_mod_oneshot_free_and_synced_holds_final_step() {
    let run_step_mod = |rate: ir::Rate, tempo: f32, total_frames: usize| {
        let sample = dc_sample(0, 0.5, 0.5, total_frames + 4096);
        let group = ir::Group {
            lfos: vec![ir::Lfo {
                wave: ir::Wave::Ramp,
                rate,
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::VoiceOneShot,
            }],
            shapers: vec![ir::Transfer {
                source: ir::Source::Lfo(0),
                table: vec![0.1, 0.3, 0.6, 1.0, 1.0],
                stepped: true,
                smooth_s: 0.0,
            }],
            mods: vec![ir::Mod {
                name: "step_vol".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Volume, 1.0)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            }],
            zones: vec![zone_for(0, 0..=127, 60, total_frames as u64 + 4096)],
            ..ir::Group::DEFAULT
        };
        let inst = ir::Instrument {
            samples: vec![sample.ir],
            groups: vec![group],
            ..ir::Instrument::DEFAULT
        };
        let (mut engine, _store) = build_engine(&inst, &[sample.source]);
        engine.set_tempo(tempo);
        render_blocks(&mut engine, total_frames, 256, &[note_on(0, 0, 60, 1.0)])
    };

    // Free-running one-shot: 20 Hz full cycle = 50 ms (2400 frames).
    let free = run_step_mod(ir::Rate::Hz(20.0), 120.0, 9600);
    let free_start = mean_channel(&free[128..384], 0);
    let free_late = mean_channel(&free[7200..9000], 0);
    assert!(
        free_start < 0.12 && free_late > 0.45,
        "Free StepMod one-shot must start low and hold final step: start={free_start}, late={free_late}"
    );

    // Tempo-synced one-shot: 0.5 beats at 120 BPM = 250 ms (12,000 frames).
    let synced = run_step_mod(
        ir::Rate::Steps {
            beats: 0.5,
            count: 1.0,
        },
        120.0,
        28_800,
    );
    let sync_start = mean_channel(&synced[256..768], 0);
    let sync_late = mean_channel(&synced[22_000..28_000], 0);
    assert!(
        sync_start < 0.12 && sync_late > 0.45,
        "Synced StepMod one-shot must start low and hold final step: start={sync_start}, late={sync_late}"
    );
}

#[test]
fn flex_env_tempo_sync_scales_with_bpm_and_oneshot_ignores_release() {
    let sample = dc_sample(0, 0.5, 0.5, 32_000);
    let build_flex = |tempo_sync: bool, oneshot: bool| {
        let mut group = ir::Group {
            envelope: ir::Envelope {
                attack: 0.0,
                hold: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.5,
                ..ir::Envelope::GATE
            },
            envelopes: vec![ir::Breakpoints {
                start: 0.0,
                points: vec![
                    ir::Breakpoint {
                        ms: 100.0, // 100 ms at 120 BPM -> 200 ms at 60 BPM, 66.7 ms at 180 BPM
                        level: 1.0,
                        curve: 0.0,
                    },
                    ir::Breakpoint {
                        ms: 100.0,
                        level: 0.2,
                        curve: 0.0,
                    },
                ],
                sustain: if oneshot { None } else { Some(0) },
                loop_from: None,
                stages: false,
            }],
            mods: vec![ir::Mod {
                name: "flex_vol".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Volume, 1.0)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            }],
            zones: vec![zone_for(0, 0..=127, 60, 32_000)],
            ..ir::Group::DEFAULT
        };
        group.set_envelope_tempo_sync(0, tempo_sync);
        ir::Instrument {
            samples: vec![sample.ir.clone()],
            groups: vec![group],
            ..ir::Instrument::DEFAULT
        }
    };

    // Tempo sync: probe at ~65 ms (3120 frames).
    let inst_sync = build_flex(true, false);
    let (mut eng_60, _s1) = build_engine(&inst_sync, std::slice::from_ref(&sample.source));
    eng_60.set_tempo(60.0);
    let out_60 = render_blocks(&mut eng_60, 4096, 256, &[note_on(0, 0, 60, 1.0)]);

    let (mut eng_180, _s2) = build_engine(&inst_sync, std::slice::from_ref(&sample.source));
    eng_180.set_tempo(180.0);
    let out_180 = render_blocks(&mut eng_180, 4096, 256, &[note_on(0, 0, 60, 1.0)]);

    let lvl_60 = mean_channel(&out_60[2816..3328], 0);
    let lvl_180 = mean_channel(&out_180[2816..3328], 0);
    assert!(
        lvl_180 > lvl_60 * 2.0,
        "FlexEnv tempo sync must scale 3x faster at 180 BPM vs 60 BPM: lvl_60={lvl_60}, lvl_180={lvl_180}"
    );

    // One-shot FlexEnv: send note-off early at 50 ms (2400 frames);
    // one-shot ignores key-up and still climbs to peak 1.0 at 100 ms before descending to 0.2.
    let inst_oneshot = build_flex(false, true);
    let (mut eng_os, _s3) = build_engine(&inst_oneshot, std::slice::from_ref(&sample.source));
    let out_os = render_blocks(
        &mut eng_os,
        12_000,
        256,
        &[note_on(0, 0, 60, 1.0), note_off(2400, 0, 60)],
    );
    let at_peak = mean_channel(&out_os[4608..5120], 0);
    let at_end = mean_channel(&out_os[10_500..11_500], 0);
    assert!(
        at_peak > 0.30 && at_peak > at_end * 2.0,
        "One-shot FlexEnv must complete peak segment despite early release: peak={at_peak}, end={at_end}"
    );
}

#[test]
fn per_voice_polyphonic_envelope_follower_tracks_independently() {
    let s_loud = dc_sample(0, 0.9, 0.9, 16_000);
    let s_quiet = dc_sample(1, 0.05, 0.05, 16_000);
    let group = ir::Group {
        followers: vec![ir::EnvelopeFollower {
            attack_ms: 2.0,
            release_ms: 20.0,
            adaption_ms: 0.0,
            gain_db: 0.0,
        }],
        mods: vec![ir::Mod {
            name: "ef_pan".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::EnvelopeFollower(0), ir::ParamAddr::Pan, 1.0),
        }],
        zones: vec![
            zone_for(0, 60..=60, 60, 16_000),
            zone_for(1, 64..=64, 64, 16_000),
        ],
        ..ir::Group::DEFAULT
    };
    let inst = ir::Instrument {
        samples: vec![s_loud.ir.clone(), s_quiet.ir.clone()],
        groups: vec![group],
        ..ir::Instrument::DEFAULT
    };
    let srcs = [s_loud.source, s_quiet.source];

    let (mut eng_solo, _s1) = build_engine(&inst, &srcs);
    let solo_64 = render_blocks(&mut eng_solo, 4096, 256, &[note_on(0, 0, 64, 1.0)]);

    let (mut eng_60, _s2) = build_engine(&inst, &srcs);
    let solo_60 = render_blocks(&mut eng_60, 4096, 256, &[note_on(0, 0, 60, 1.0)]);

    let (mut eng_both, _s3) = build_engine(&inst, &srcs);
    let both = render_blocks(
        &mut eng_both,
        4096,
        256,
        &[note_on(0, 0, 60, 1.0), note_on(0, 0, 64, 1.0)],
    );

    let loud_l = mean_channel(&solo_60[2048..4096], 0);
    let loud_r = mean_channel(&solo_60[2048..4096], 1);
    assert!(
        loud_r > loud_l * 1.4,
        "Loud voice's EnvelopeFollower must shift its own pan right: L={loud_l}, R={loud_r}"
    );

    let max_cross_talk = both[1024..4096]
        .iter()
        .zip(&solo_60[1024..4096])
        .zip(&solo_64[1024..4096])
        .fold(0.0f32, |m, ((b, a), c)| {
            m.max((b[0] - (a[0] + c[0])).abs())
                .max((b[1] - (a[1] + c[1])).abs())
        });
    assert!(
        max_cross_talk < 1e-4,
        "Per-voice EnvelopeFollower must have zero cross-voice crosstalk, got {max_cross_talk}"
    );
}

// ============================================================================
// 5. Group Amp Phase Invert, L/R Swap, Direct Out & Bus `-2` Bypass Insert FX
// ============================================================================

#[test]
fn group_amp_phase_invert_lr_swap_direct_out_and_bus_bypass_inserts() {
    // 5A. Phase Invert: Group 0 normal + Group 1 phase-inverted playing same sine -> sum ≈ 0!
    {
        let sample = sine_sample(0, 440.0, 0.5, 4096);
        let g_norm = ir::Group {
            zones: vec![zone_for(0, 0..=127, 60, 4096)],
            ..ir::Group::DEFAULT
        };
        let mut g_inv = ir::Group {
            zones: vec![zone_for(0, 0..=127, 60, 4096)],
            ..ir::Group::DEFAULT
        };
        g_inv.set_phase_invert(true);
        let inst = ir::Instrument {
            samples: vec![sample.ir],
            groups: vec![g_norm, g_inv],
            ..ir::Instrument::DEFAULT
        };
        let (mut engine, _store) = build_engine(&inst, &[sample.source]);
        let out = render_blocks(&mut engine, 2048, 256, &[note_on(0, 0, 60, 1.0)]);
        let residual = peak_abs(&out);
        assert!(
            residual < 1e-5,
            "Normal + phase-inverted group must cancel to ~0, got residual {residual}"
        );
    }

    // 5B. L/R Channel Swap: input [0.8, 0.2] -> output [0.2, 0.8].
    {
        let sample = dc_sample(0, 0.8, 0.2, 4096);
        let mut g_swap = ir::Group {
            zones: vec![zone_for(0, 0..=127, 60, 4096)],
            ..ir::Group::DEFAULT
        };
        g_swap.set_swap_lr(true);
        let inst = ir::Instrument {
            samples: vec![sample.ir],
            groups: vec![g_swap],
            ..ir::Instrument::DEFAULT
        };
        let (mut engine, _store) = build_engine(&inst, &[sample.source]);
        let out = render_blocks(&mut engine, 1024, 256, &[note_on(0, 0, 60, 1.0)]);
        let l = mean_channel(&out[256..768], 0);
        let r = mean_channel(&out[256..768], 1);
        assert!(
            (l - 0.2).abs() < 0.02 && (r - 0.8).abs() < 0.02,
            "L/R swap must output L≈0.2, R≈0.8, got L={l}, R={r}"
        );
    }

    // 5C. Group Direct Out (bypassing Insert FX & direct stem 1).
    {
        let sample = dc_sample(0, 0.5, 0.5, 4096);
        let mut g_direct_main = ir::Group {
            zones: vec![zone_for(0, 60..=60, 60, 4096)],
            ..ir::Group::DEFAULT
        };
        g_direct_main.set_direct_out(Some(0));
        let mut g_direct_stem = ir::Group {
            zones: vec![zone_for(0, 64..=64, 64, 4096)],
            ..ir::Group::DEFAULT
        };
        g_direct_stem.set_direct_out(Some(1));
        let inst = ir::Instrument {
            samples: vec![sample.ir],
            groups: vec![g_direct_main, g_direct_stem],
            inserts: vec![Some(ir::Effect {
                kind: ir::EffectKind::Gain(0.1),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })],
            ..ir::Instrument::DEFAULT
        };
        let (mut engine, _store) = build_engine(&inst, std::slice::from_ref(&sample.source));
        assert!(engine.output_count() >= 2);
        let mut main_out = vec![[0.0; 2]; 1024];
        let mut stem1_out = vec![[0.0; 2]; 1024];
        let events = [note_on(0, 0, 60, 1.0)];
        for block in (0..1024).step_by(256) {
            let ev: Vec<_> = events
                .iter()
                .copied()
                .filter(|e| e.at.0 >= block as u64 && e.at.0 < (block + 256) as u64)
                .collect();
            engine.process_multi(
                &mut [
                    &mut main_out[block..block + 256],
                    &mut stem1_out[block..block + 256],
                ],
                &ev,
            );
        }
        let main_lvl = mean_channel(&main_out[256..768], 0);
        assert!(
            (main_lvl - 0.5).abs() < 0.03,
            "Group DirectOut(0) must bypass 0.1x Instrument Insert FX: got {main_lvl}"
        );
        assert_eq!(peak_abs(&stem1_out), 0.0);

        let (mut engine2, _store2) = build_engine(&inst, &[sample.source]);
        let mut main2 = vec![[0.0; 2]; 1024];
        let mut stem1_2 = vec![[0.0; 2]; 1024];
        let ev64 = [note_on(0, 0, 64, 1.0)];
        for block in (0..1024).step_by(256) {
            let ev: Vec<_> = ev64
                .iter()
                .copied()
                .filter(|e| e.at.0 >= block as u64 && e.at.0 < (block + 256) as u64)
                .collect();
            engine2.process_multi(
                &mut [
                    &mut main2[block..block + 256],
                    &mut stem1_2[block..block + 256],
                ],
                &ev,
            );
        }
        assert_eq!(
            peak_abs(&main2),
            0.0,
            "DirectOut(1) must not bleed into main"
        );
        let stem_lvl = mean_channel(&stem1_2[256..768], 0);
        assert!(
            (stem_lvl - 0.5).abs() < 0.03,
            "DirectOut(1) must play full level on stem 1: got {stem_lvl}"
        );
    }

    // 5D. Bus `-2` (`Bus::BYPASS_INSERTS`): bypasses Instrument Insert Rack while Bus 0 goes through it!
    {
        let sample = dc_sample(0, 0.5, 0.5, 4096);
        let g_bus0 = ir::Group {
            bus: 0,
            zones: vec![zone_for(0, 60..=60, 60, 4096)],
            ..ir::Group::DEFAULT
        };
        let g_bus_bypass = ir::Group {
            bus: 1,
            zones: vec![zone_for(0, 64..=64, 64, 4096)],
            ..ir::Group::DEFAULT
        };
        let inst = ir::Instrument {
            samples: vec![sample.ir],
            groups: vec![g_bus0, g_bus_bypass],
            buses: vec![
                ir::Bus::new("Main"),
                ir::Bus {
                    output: ir::Bus::BYPASS_INSERTS,
                    ..ir::Bus::new("BypassInsertFX")
                },
            ],
            inserts: vec![Some(ir::Effect {
                kind: ir::EffectKind::Gain(0.1),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })],
            ..ir::Instrument::DEFAULT
        };

        let (mut eng_normal, _s1) = build_engine(&inst, std::slice::from_ref(&sample.source));
        assert_eq!(eng_normal.output_count(), 1);
        let out_bus0 = render_blocks(&mut eng_normal, 1024, 256, &[note_on(0, 0, 60, 1.0)]);
        let lvl_bus0 = mean_channel(&out_bus0[256..768], 0);

        let (mut eng_bypass, _s2) = build_engine(&inst, &[sample.source]);
        let out_bus1 = render_blocks(&mut eng_bypass, 1024, 256, &[note_on(0, 0, 64, 1.0)]);
        let lvl_bus1 = mean_channel(&out_bus1[256..768], 0);

        assert!(
            (lvl_bus0 - 0.05).abs() < 0.015,
            "Bus 0 must pass through 0.1x Instrument Insert FX: expected ~0.05, got {lvl_bus0}"
        );
        assert!(
            (lvl_bus1 - 0.50).abs() < 0.03,
            "Bus -2 (BYPASS_INSERTS) must bypass Instrument Insert FX: expected ~0.50, got {lvl_bus1}"
        );
    }

    // Sub-test 3: Group `direct_out` must STILL run summed Group Insert FX chains (not bypass them).
    {
        let frames = 4096usize;
        let sample = dc_sample(0, 0.5, 0.5, frames);
        let mut g_fx = ir::Group {
            envelope: ir::Envelope::GATE,
            zones: vec![zone_for(0, 60..=60, 60, frames as u64)],
            inserts: vec![Some(ir::Effect {
                kind: ir::EffectKind::Gain(0.25),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })],
            ..ir::Group::DEFAULT
        };
        g_fx.set_direct_out(Some(0));
        let inst = ir::Instrument {
            samples: vec![sample.ir.clone()],
            groups: vec![g_fx],
            inserts: vec![Some(ir::Effect {
                kind: ir::EffectKind::Gain(0.1),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })],
            ..ir::Instrument::DEFAULT
        };
        let (mut eng, _s) = build_engine(&inst, std::slice::from_ref(&sample.source));
        let out = render_blocks(&mut eng, 1024, 256, &[note_on(0, 0, 60, 1.0)]);
        let lvl = mean_channel(&out[256..768], 0);
        // Sample amp 0.5 * Group Insert Gain 0.25 = 0.125 (Instrument Insert 0.1 is bypassed!).
        assert!(
            (lvl - 0.125).abs() < 0.02,
            "direct_out group must run Group Insert FX (0.25) while bypassing Instrument Insert FX (0.1): got {lvl}"
        );
    }
}

#[test]
fn sustain_no_retrigger_releases_relatched_clap_per_note_id() {
    let frames = 8192usize;
    let sample = dc_sample(0, 0.5, 0.5, frames);
    let mut inst = ir::Instrument {
        samples: vec![sample.ir],
        groups: vec![ir::Group {
            envelope: ir::Envelope {
                attack: 0.0,
                hold: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.002,
                ..ir::Envelope::GATE
            },
            zones: vec![zone_for(0, 0..=127, 60, frames as u64)],
            ..ir::Group::DEFAULT
        }],
        ..ir::Instrument::DEFAULT
    };
    inst.set_sustain_mode(ir::SustainMode::NoRetrigger);
    let (mut engine, _store) = build_engine(&inst, &[sample.source]);

    let clap_on = |at: u64, id: i32| Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        },
    };
    let clap_off = |at: u64, id: i32| Timed {
        at: SampleTime(at),
        body: Event::NoteOff(HostPattern {
            port: 0,
            channel: 0,
            key: 60,
            id,
            clap: true,
        }),
    };

    // 1. Note 1 on (id=1), CC 64 down, Note 1 off (pedal holds it).
    // 2. Note 2 on (id=2) re-latches Note 1 without retriggering.
    // 3. CC 64 up, then Note 2 off (id=2) -> must release the re-latched note (no hang!).
    let events = [
        clap_on(0, 1),
        cc_ev(64, 0, 64, 127),
        clap_off(128, 1),
        clap_on(256, 2),
        cc_ev(384, 0, 64, 0),
        clap_off(512, 2),
    ];
    let out = render_blocks(&mut engine, 2048, 256, &events);
    let tail_peak = out[1536..2048]
        .iter()
        .map(|f| f[0].abs())
        .fold(0.0f32, f32::max);
    assert!(
        tail_peak < 1e-3,
        "SustainNoRetrigger re-latched CLAP note must release on Note 2 NoteOff (no hang): tail_peak={tail_peak}"
    );
}
