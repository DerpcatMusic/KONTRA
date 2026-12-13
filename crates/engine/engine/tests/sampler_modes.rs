#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::f32::consts::TAU;
use std::sync::Arc;

use kontra_behaviour::source_mode;
use kontra_engine::{Engine, Event, Group, Plan, Region, Timed, Zone};
use kontra_events::HostNote;
use kontra_ir::{self as ir, held_key};
use kontra_stream::{BlobKey, Encoding, LoadRequest, MemSource, SampleFmt, Store, StoreConfig};
use kontra_time::SampleTime;
use kontra_voice::{
    Inharmonic, ModOsc, ModOscKind, PERIOD, Quality, Read, SIZE, Shape, Shaper, Side, Table, Unit,
    Warp,
};

const RATE: u32 = 48_000;

fn make_tone_sample(
    store: &mut Store,
    frames: usize,
    f: impl Fn(usize) -> f32,
) -> Arc<kontra_stream::Sample> {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let mut bytes = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        bytes.extend_from_slice(&f(i).to_le_bytes());
    }
    store
        .load_many_now(vec![LoadRequest {
            key: BlobKey {
                file: "<mode-test>".into(),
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

fn note_on(key: u8) -> Timed<Event> {
    Timed {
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
    }
}

fn render_mode(
    sample: Arc<kontra_stream::Sample>,
    frames: usize,
    key: u8,
    root: u8,
    held: Vec<(i8, u32, i32)>,
) -> Vec<f32> {
    let end = sample.frames();
    let mut zone = Zone::new(
        Region {
            sample,
            start: 0,
            end,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        root,
        RATE,
    );
    zone.keys = 0..=127;
    let mut group = Group::standard();
    group.held = held;
    let mut plan = Plan::new(vec![zone], 8);
    plan.groups = vec![group];
    let mut engine = Engine::new(
        Arc::new(plan),
        Store::new(StoreConfig::DEFAULT).unwrap().client(),
        RATE,
    );
    let mut out = vec![[0.0f32; 2]; frames];
    let chunk = 64;
    engine.process(&mut out[..chunk], &[note_on(key)]);
    for start in (chunk..frames).step_by(chunk) {
        let end = (start + chunk).min(frames);
        engine.process(&mut out[start..end], &[]);
    }
    out.into_iter().map(|f| f[0]).collect()
}

#[allow(clippy::too_many_arguments)]
fn render_with_opts(
    store: &Store,
    sample: Arc<kontra_stream::Sample>,
    frames: usize,
    key: u8,
    root: u8,
    sample_rate: u32,
    host_rate: u32,
    speed: Option<f32>,
    held: Vec<(i8, u32, i32)>,
) -> Vec<f32> {
    let end = sample.frames();
    let mut zone = Zone::new(
        Region {
            sample,
            start: 0,
            end,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        root,
        sample_rate,
    );
    zone.keys = 0..=127;
    let mut group = Group::standard();
    group.speed = speed;
    group.held = held;
    let mut plan = Plan::new(vec![zone], 8);
    plan.groups = vec![group];
    let mut engine = Engine::new(Arc::new(plan), store.client(), host_rate);
    let mut out = vec![[0.0f32; 2]; frames];
    let chunk = 64;
    engine.process(&mut out[..chunk.min(frames)], &[note_on(key)]);
    for start in (chunk..frames).step_by(chunk) {
        let end = (start + chunk).min(frames);
        engine.process(&mut out[start..end], &[]);
    }
    out.into_iter().map(|f| f[0]).collect()
}

fn active_frames(x: &[f32]) -> usize {
    x.iter().rposition(|&s| s.abs() > 1e-4).map_or(0, |i| i + 1)
}

fn render_with_store(
    store: &Store,
    sample: Arc<kontra_stream::Sample>,
    frames: usize,
    key: u8,
    root: u8,
    held: Vec<(i8, u32, i32)>,
) -> Vec<f32> {
    let end = sample.frames();
    let mut zone = Zone::new(
        Region {
            sample,
            start: 0,
            end,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        root,
        RATE,
    );
    zone.keys = 0..=127;
    let mut group = Group::standard();
    group.held = held;
    let mut plan = Plan::new(vec![zone], 8);
    plan.groups = vec![group];
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; frames];
    let chunk = 64;
    engine.process(&mut out[..chunk], &[note_on(key)]);
    for start in (chunk..frames).step_by(chunk) {
        let end = (start + chunk).min(frames);
        engine.process(&mut out[start..end], &[]);
    }
    out.into_iter().map(|f| f[0]).collect()
}

fn rms(x: &[f32]) -> f32 {
    let s: f64 = x.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
    (s / x.len().max(1) as f64).sqrt() as f32
}

fn spectral_centroid_hz(x: &[f32], rate: u32) -> f64 {
    let n = x.len().min(2048);
    let mut num = 0.0;
    let mut den = 0.0;
    for k in 1..n / 2 {
        let mut re = 0.0;
        let mut im = 0.0;
        let w = std::f64::consts::TAU * k as f64 / n as f64;
        for (i, &v) in x.iter().take(n).enumerate() {
            let hann = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos();
            let sample = f64::from(v) * hann;
            let (s, c) = (w * i as f64).sin_cos();
            re += sample * c;
            im -= sample * s;
        }
        let mag = (re * re + im * im).sqrt();
        let hz = k as f64 * f64::from(rate) / n as f64;
        num += hz * mag;
        den += mag;
    }
    if den > 0.0 { num / den } else { 0.0 }
}

#[test]
fn source_mode_held_hashes_match_ir_held_key() {
    assert_eq!(
        source_mode::KEY_SOURCE_MODE,
        held_key("$ENGINE_PAR_SOURCE_MODE")
    );
    assert_eq!(source_mode::KEY_HQI_MODE, held_key("$ENGINE_PAR_HQI_MODE"));
    assert_eq!(
        source_mode::KEY_TM_LEGATO,
        held_key("$ENGINE_PAR_TM_LEGATO")
    );
    assert_eq!(
        source_mode::KEY_TMPRO_KEEP_FORMANTS,
        held_key("$ENGINE_PAR_TMPRO_KEEP_FORMANTS")
    );
    assert_eq!(source_mode::KEY_SMOOTH, held_key("$ENGINE_PAR_SMOOTH"));
    assert_eq!(source_mode::KEY_FORMANT, held_key("$ENGINE_PAR_FORMANT"));
    assert_eq!(
        source_mode::KEY_GRAIN_LENGTH,
        held_key("$ENGINE_PAR_GRAIN_LENGTH")
    );
    assert_eq!(
        source_mode::KEY_ENVELOPE_ORDER,
        held_key("$ENGINE_PAR_ENVELOPE_ORDER")
    );
    assert_eq!(
        source_mode::KEY_FORMANT_SHIFT,
        held_key("$ENGINE_PAR_FORMANT_SHIFT")
    );
    assert_eq!(
        source_mode::KEY_SLICE_ATTACK,
        held_key("$ENGINE_PAR_SLICE_ATTACK")
    );
    assert_eq!(
        source_mode::KEY_SLICE_RELEASE,
        held_key("$ENGINE_PAR_SLICE_RELEASE")
    );
    assert_eq!(
        source_mode::KEY_S1200_FILTER_MODE,
        held_key("$ENGINE_PAR_S1200_FILTER_MODE")
    );
}

#[test]
fn s1200_and_mp60_produce_distinct_vintage_dac_and_filter_responses() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // Bright harmonic waveform + 14 kHz sine so 26.04 kHz vs 40 kHz DAC + 12-bit + filter clearly differ.
    let sample = make_tone_sample(&mut store, 4096, |i| {
        let t = i as f32 / RATE as f32;
        0.4 * (TAU * 1_000.0 * t).sin() + 0.4 * (TAU * 14_000.0 * t).sin()
    });

    let plain = render_with_store(&store, sample.clone(), 2048, 60, 60, vec![]);
    let s1200_raw = render_with_store(
        &store,
        sample.clone(),
        2048,
        60,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 7),
            (-1, source_mode::KEY_S1200_FILTER_MODE, 1), // NONE
        ],
    );
    let s1200_low = render_with_store(
        &store,
        sample.clone(),
        2048,
        60,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 7),
            (-1, source_mode::KEY_S1200_FILTER_MODE, 2), // LOW ~3.5 kHz
        ],
    );
    let mp60 = render_with_store(
        &store,
        sample,
        2048,
        60,
        60,
        vec![(-1, source_mode::KEY_SOURCE_MODE, 8)],
    );

    let max_diff = |a: &[f32], b: &[f32]| -> f32 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f32::max)
    };
    assert!(
        max_diff(&plain, &s1200_raw) > 0.05,
        "S1200 must differ from plain"
    );
    assert!(
        max_diff(&plain, &mp60) > 0.02,
        "MP60 must differ from plain"
    );
    assert!(
        max_diff(&s1200_raw, &mp60) > 0.03,
        "S1200 (26k) and MP60 (40k) must differ"
    );

    let c_raw = spectral_centroid_hz(&s1200_raw[256..], RATE);
    let c_low = spectral_centroid_hz(&s1200_low[256..], RATE);
    assert!(
        c_low < c_raw * 0.6,
        "S1200 LOW filter must attenuate high frequencies: raw={c_raw:.0} Hz, low={c_low:.0} Hz"
    );
    let _ = render_mode;
}

#[test]
fn beat_machine_applies_slice_attack_and_release_gate() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let sample = make_tone_sample(&mut store, 12_000, |i| {
        0.5 * (TAU * 440.0 * i as f32 / RATE as f32).sin()
    });

    // Kontakt Beat Machine exponential ms laws (matching `source_pars.rs`):
    // - SLICE_ATTACK:  0 -> 0 ms, 500_000 -> ~6.1 ms (~293 frames), 1_000_000 -> 30 ms (1440 frames)
    // - SLICE_RELEASE: 0 -> 0.5 ms (24 frames), 1_000_000 -> 70 ms (3360 frames fade-out at slice end)
    let no_atk = render_with_store(
        &store,
        sample.clone(),
        12_000,
        60,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 5),
            (-1, source_mode::KEY_SLICE_ATTACK, 0),
            (-1, source_mode::KEY_SLICE_RELEASE, 0),
            (-1, source_mode::KEY_SMOOTH, 0),
        ],
    );
    let mid_atk = render_with_store(
        &store,
        sample.clone(),
        12_000,
        60,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 5),
            (-1, source_mode::KEY_SLICE_ATTACK, 500_000),
            (-1, source_mode::KEY_SLICE_RELEASE, 0),
            (-1, source_mode::KEY_SMOOTH, 0),
        ],
    );
    let max_atk = render_with_store(
        &store,
        sample.clone(),
        12_000,
        60,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 5),
            (-1, source_mode::KEY_SLICE_ATTACK, 1_000_000),
            (-1, source_mode::KEY_SLICE_RELEASE, 0),
            (-1, source_mode::KEY_SMOOTH, 0),
        ],
    );
    let long_rel = render_with_store(
        &store,
        sample,
        12_000,
        60,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 5),
            (-1, source_mode::KEY_SLICE_ATTACK, 0),
            (-1, source_mode::KEY_SLICE_RELEASE, 1_000_000),
            (-1, source_mode::KEY_SMOOTH, 0),
        ],
    );

    // Exponential attack law: at 500_000 (~6.1 ms = 293 frames), frames 500..1200 are already full
    // amplitude (unlike old linear 0..250ms where 500_000 was 125ms = 6000 frames!), while at
    // 1_000_000 (30 ms = 1440 frames), onset frames 0..600 are strongly attenuated.
    assert!(
        rms(&max_atk[0..600]) < rms(&no_atk[0..600]) * 0.35,
        "30 ms slice_attack must ramp onset: max_atk={}, no_atk={}",
        rms(&max_atk[0..600]),
        rms(&no_atk[0..600])
    );
    assert!(
        rms(&mid_atk[500..1200]) > rms(&no_atk[500..1200]) * 0.90,
        "exponential 500_000 (~6.1 ms) attack must reach full level before frame 500: mid={}, no={}",
        rms(&mid_atk[500..1200]),
        rms(&no_atk[500..1200])
    );
    assert!(
        rms(&mid_atk[0..250]) < rms(&no_atk[0..250]) * 0.70,
        "exponential 500_000 (~6.1 ms) attack must still attenuate first 250 frames: mid={}, no={}",
        rms(&mid_atk[0..250]),
        rms(&no_atk[0..250])
    );
    // Exponential release law: 70 ms (3360 frames) fade-out at slice end attenuates frames
    // 10_000..11_900 relative to 0.5 ms (24 frames) release while keeping full slice duration.
    assert!(
        rms(&long_rel[10_000..11_900]) < rms(&no_atk[10_000..11_900]) * 0.50,
        "70 ms slice_release must fade tail before slice end: long_rel={}, short_rel={}",
        rms(&long_rel[10_000..11_900]),
        rms(&no_atk[10_000..11_900])
    );
    assert!(
        rms(&long_rel[4_000..7_000]) > rms(&no_atk[4_000..7_000]) * 0.95,
        "70 ms slice_release must not attenuate mid-slice body"
    );
}

#[test]
fn tm_modes_respect_speed_and_smooth_does_not_alter_duration() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let sample_frames = 12_000usize;
    let sample = make_tone_sample(&mut store, sample_frames, |i| {
        let t = i as f32 / RATE as f32;
        0.4 * (TAU * 330.0 * t).sin() + 0.25 * (TAU * 660.0 * t).sin()
    });

    for (name, mode_id) in [("Tm1", 3), ("Tm2", 6), ("TmPro", 9)] {
        let s1 = render_with_opts(
            &store,
            sample.clone(),
            28_000,
            60,
            60,
            RATE,
            RATE,
            Some(1.0),
            vec![
                (-1, source_mode::KEY_SOURCE_MODE, mode_id),
                (-1, source_mode::KEY_SMOOTH, 0),
            ],
        );
        let s1_smooth = render_with_opts(
            &store,
            sample.clone(),
            28_000,
            60,
            60,
            RATE,
            RATE,
            Some(1.0),
            vec![
                (-1, source_mode::KEY_SOURCE_MODE, mode_id),
                (-1, source_mode::KEY_SMOOTH, 1_000_000),
            ],
        );
        let s2 = render_with_opts(
            &store,
            sample.clone(),
            28_000,
            60,
            60,
            RATE,
            RATE,
            Some(2.0),
            vec![
                (-1, source_mode::KEY_SOURCE_MODE, mode_id),
                (-1, source_mode::KEY_SMOOTH, 500_000),
            ],
        );
        let s_half = render_with_opts(
            &store,
            sample.clone(),
            28_000,
            60,
            60,
            RATE,
            RATE,
            Some(0.5),
            vec![
                (-1, source_mode::KEY_SOURCE_MODE, mode_id),
                (-1, source_mode::KEY_SMOOTH, 500_000),
            ],
        );
        let pitched_up = render_with_opts(
            &store,
            sample.clone(),
            28_000,
            72, // +12 st
            60,
            RATE,
            RATE,
            Some(1.0),
            vec![
                (-1, source_mode::KEY_SOURCE_MODE, mode_id),
                (-1, source_mode::KEY_TMPRO_KEEP_FORMANTS, 0),
            ],
        );

        let d1 = active_frames(&s1);
        let d1_smooth = active_frames(&s1_smooth);
        let d2 = active_frames(&s2);
        let d_half = active_frames(&s_half);
        let d_pitch = active_frames(&pitched_up);

        // 1.0x speed matches sample_frames (12_000) closely.
        assert!(
            d1.abs_diff(sample_frames) <= 256,
            "{name} 1x duration must match {sample_frames}: got {d1}"
        );
        // $ENGINE_PAR_SMOOTH MUST NOT alter playback duration!
        assert!(
            d1_smooth.abs_diff(d1) <= 128,
            "{name} $ENGINE_PAR_SMOOTH must not alter duration: smooth=0 -> {d1}, smooth=1 -> {d1_smooth}"
        );
        // 2.0x speed halves duration (~6_000 frames).
        assert!(
            d2.abs_diff(sample_frames / 2) <= 256,
            "{name} 2x speed must halve duration (~{}): got {d2}",
            sample_frames / 2
        );
        // 0.5x speed doubles duration (~24_000 frames).
        assert!(
            d_half.abs_diff(sample_frames * 2) <= 256,
            "{name} 0.5x speed must double duration (~{}): got {d_half}",
            sample_frames * 2
        );
        // Pitch independence: +12st keeps the exact 1x duration while shifting pitch up.
        assert!(
            d_pitch.abs_diff(sample_frames) <= 256,
            "{name} +12st pitch shift must preserve 1x duration: got {d_pitch}"
        );
        let c_base = spectral_centroid_hz(&s1_smooth[2000..6000], RATE);
        let c_up = spectral_centroid_hz(&pitched_up[2000..6000], RATE);
        assert!(
            c_up > c_base * 1.4,
            "{name} +12st pitch shift must raise pitch: base={c_base:.0} Hz, up={c_up:.0} Hz"
        );
    }
}

#[test]
fn tone_machine_and_tm_modes_honor_sample_rate_ratio() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // 44.1 kHz sample of exact duration 0.20 s (8820 frames).
    let src_rate = 44_100u32;
    let src_frames = 8_820usize;
    let sample = make_tone_sample(&mut store, src_frames, |i| {
        0.5 * (TAU * 440.0 * i as f32 / src_rate as f32).sin()
    });

    for (name, mode_id) in [("ToneMachine", 1), ("Tm1", 3), ("Tm2", 6), ("TmPro", 9)] {
        for (host_rate, expected) in [(48_000u32, 9_600usize), (96_000u32, 19_200usize)] {
            let out = render_with_opts(
                &store,
                sample.clone(),
                expected + 4_000,
                60,
                60,
                src_rate,
                host_rate,
                Some(1.0),
                vec![(-1, source_mode::KEY_SOURCE_MODE, mode_id)],
            );
            let dur = active_frames(&out);
            assert!(
                dur.abs_diff(expected) <= 320,
                "{name} 44.1 kHz @ {host_rate} Hz host must last ~{expected} frames (0.20 s), got {dur}"
            );
        }
    }
}

#[test]
fn tmpro_formant_bank_shapes_formants_by_envelope_order_and_shift() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // Broadband harmonic complex spanning F1/F2/F3 regions (400..3500 Hz).
    let sample = make_tone_sample(&mut store, 16_000, |i| {
        let t = i as f32 / RATE as f32;
        0.25 * (TAU * 500.0 * t).sin()
            + 0.25 * (TAU * 1_450.0 * t).sin()
            + 0.25 * (TAU * 2_800.0 * t).sin()
    });

    let order_zero = render_with_opts(
        &store,
        sample.clone(),
        12_000,
        72,
        60,
        RATE,
        RATE,
        Some(1.0),
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 9),
            (-1, source_mode::KEY_TMPRO_KEEP_FORMANTS, 1),
            (-1, source_mode::KEY_ENVELOPE_ORDER, 0),
            (-1, source_mode::KEY_FORMANT_SHIFT, 500_000),
        ],
    );
    let order_high = render_with_opts(
        &store,
        sample.clone(),
        12_000,
        72,
        60,
        RATE,
        RATE,
        Some(1.0),
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 9),
            (-1, source_mode::KEY_TMPRO_KEEP_FORMANTS, 1),
            (-1, source_mode::KEY_ENVELOPE_ORDER, 1_000_000),
            (-1, source_mode::KEY_FORMANT_SHIFT, 500_000),
        ],
    );
    let shifted_up = render_with_opts(
        &store,
        sample,
        12_000,
        72,
        60,
        RATE,
        RATE,
        Some(1.0),
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 9),
            (-1, source_mode::KEY_TMPRO_KEEP_FORMANTS, 1),
            (-1, source_mode::KEY_ENVELOPE_ORDER, 1_000_000),
            (-1, source_mode::KEY_FORMANT_SHIFT, 750_000),
        ],
    );

    let max_diff = |a: &[f32], b: &[f32]| -> f32 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f32::max)
    };
    assert!(
        max_diff(&order_zero[2000..8000], &order_high[2000..8000]) > 0.05,
        "TmPro $ENGINE_PAR_ENVELOPE_ORDER must audibly shape formant resonance bank"
    );
    let c_mid = spectral_centroid_hz(&order_high[2000..8000], RATE);
    let c_up = spectral_centroid_hz(&shifted_up[2000..8000], RATE);
    assert!(
        c_up > c_mid * 1.15,
        "TmPro positive formant shift must shift spectral centroid upward: mid={c_mid:.0} Hz, up={c_up:.0} Hz"
    );
}

#[test]
fn tone_machine_and_tm_variants_preserve_duration_and_differentiate() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // 16_000-frame harmonic tone (fundamental 220 Hz + 2nd + 5th harmonic).
    let sample = make_tone_sample(&mut store, 16_000, |i| {
        let t = i as f32 / RATE as f32;
        0.35 * (TAU * 220.0 * t).sin()
            + 0.30 * (TAU * 440.0 * t).sin()
            + 0.25 * (TAU * 1_100.0 * t).sin()
    });

    // Play 1 octave up (+12 st): Plain sampler finishes in 8_000 frames (silent in 10_000..15_000).
    let plain_up = render_with_store(&store, sample.clone(), 16_000, 72, 60, vec![]);
    assert!(
        rms(&plain_up[10_000..15_000]) < 1e-4,
        "plain pitched +12st must finish before frame 10000"
    );

    // Tone Machine, TM1, TM2, TM Pro preserve timeline duration into 10_000..15_000!
    let tone = render_with_store(
        &store,
        sample.clone(),
        16_000,
        72,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 1),
            (-1, source_mode::KEY_FORMANT, 500_000),
        ],
    );
    let tone_formant_up = render_with_store(
        &store,
        sample.clone(),
        16_000,
        72,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 1),
            (-1, source_mode::KEY_FORMANT, 750_000), // +12 st formant shift
        ],
    );
    let tm1 = render_with_store(
        &store,
        sample.clone(),
        16_000,
        72,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 3),
            (-1, source_mode::KEY_GRAIN_LENGTH, 200_000),
        ],
    );
    let tm2 = render_with_store(
        &store,
        sample.clone(),
        16_000,
        72,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 6),
            (-1, source_mode::KEY_HQI_MODE, 1),
        ],
    );
    let tmpro_keep = render_with_store(
        &store,
        sample.clone(),
        16_000,
        72,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 9),
            (-1, source_mode::KEY_TMPRO_KEEP_FORMANTS, 1),
            (-1, source_mode::KEY_HQI_MODE, 2),
        ],
    );
    let tmpro_shift = render_with_store(
        &store,
        sample,
        16_000,
        72,
        60,
        vec![
            (-1, source_mode::KEY_SOURCE_MODE, 9),
            (-1, source_mode::KEY_TMPRO_KEEP_FORMANTS, 0),
            (-1, source_mode::KEY_HQI_MODE, 2),
        ],
    );

    for (name, buf) in [
        ("ToneMachine", &tone),
        ("TM1", &tm1),
        ("TM2", &tm2),
        ("TMPro keep", &tmpro_keep),
    ] {
        assert!(
            rms(&buf[10_000..14_500]) > 0.05,
            "{name} must preserve timeline duration when pitched +12st (rms_1k={}, rms_6k={}, rms_8k5={}, rms_10k={})",
            rms(&buf[1000..3000]),
            rms(&buf[6000..7500]),
            rms(&buf[8500..9500]),
            rms(&buf[10_000..14_500])
        );
    }
    // Spectral differentiation: Tone Machine formant shift increases centroid;
    // TMPro keep_formants keeps lower formant centroid than TMPro unpreserved (+12st).
    let c_tone = spectral_centroid_hz(&tone[2000..6000], RATE);
    let c_tone_hi = spectral_centroid_hz(&tone_formant_up[2000..6000], RATE);
    assert!(
        c_tone_hi > c_tone * 1.25,
        "Tone Machine formant shift must move spectral centroid up: base={c_tone:.0}, hi={c_tone_hi:.0}"
    );
    let c_keep = spectral_centroid_hz(&tmpro_keep[2000..6000], RATE);
    let c_shift = spectral_centroid_hz(&tmpro_shift[2000..6000], RATE);
    assert!(
        c_shift > c_keep * 1.25,
        "TMPro keep_formants=1 must preserve lower formants vs keep_formants=0: keep={c_keep:.0}, shift={c_shift:.0}"
    );
    let tm_diff: f32 = tm1[2000..4000]
        .iter()
        .zip(&tm2[2000..4000])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(
        tm_diff > 0.02,
        "TM1 and TM2 must produce distinct waveforms"
    );
}

#[test]
fn wavetable_mod_oscillator_plays_all_wave_shapes_not_sine_only() {
    let mut data = Vec::new();
    let mut spans = Vec::new();
    for &len in &SIZE {
        let first = data.len() as u32;
        for i in 0..len {
            let ph = f32::from(i as u16) / len as f32;
            let s = (TAU * ph).sin();
            data.push((s * 24_000.0).round() as i16);
        }
        spans.push((first, len));
    }
    let data: Arc<[i16]> = data.into();
    let spans: Arc<[(u32, u32)]> = spans.into();

    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let sample = make_tone_sample(&mut store, 64, |_| 0.0);

    let render_wt = |kind: ModOscKind, wave: u8| -> Vec<f32> {
        let tbl = Table::new(
            (data.clone(), 1.0 / 32_767.0),
            spans.clone(),
            Read {
                position: 0.0,
                phase: 0.0,
                phase_random: 0.0,
                gain: 1.0,
                inharmonic: Inharmonic::OFF,
                modosc: ModOsc {
                    kind,
                    amount: 0.65,
                    tune: 0.5,
                    tune_range: (0.125, 8.0),
                    fm_hz: 1500.0,
                    wave,
                    unit: Unit::Semitones,
                },
                rate: RATE as f32,
                quality: Quality::High,
                warps: [
                    Warp {
                        shape: Shape::Bend { side: Side::Both },
                        shaper: Shaper::Saturate,
                        amount: 0.35,
                    },
                    Warp::OFF,
                ],
            },
        )
        .unwrap();
        let mut zone = Zone::new(
            Region {
                sample: sample.clone(),
                start: 0,
                end: 64,
                loops: None,
                mix: None,
                table: Some(Arc::new(tbl)),
                reverse: false,
            },
            69,
            (440.0 * PERIOD) as u32,
        );
        zone.keys = 0..=127;
        let plan = Plan::new(vec![zone], 8);
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 256];
        engine.process(&mut out[..64], &[note_on(69)]);
        for start in (64..256).step_by(64) {
            engine.process(&mut out[start..start + 64], &[]);
        }
        out.into_iter().map(|f| f[0]).collect()
    };

    for kind in [
        ModOscKind::Fm,
        ModOscKind::FmBy,
        ModOscKind::FmFeedback,
        ModOscKind::Ring,
        ModOscKind::Mix,
        ModOscKind::Pm,
        ModOscKind::PmPost,
        ModOscKind::PmFeedback,
        ModOscKind::Blend,
    ] {
        let sine_wave = render_wt(kind, 0);
        let tri_wave = render_wt(kind, 1);
        let tx3_wave = render_wt(kind, 3);
        let tx8_wave = render_wt(kind, 8);
        if !matches!(kind, ModOscKind::FmFeedback | ModOscKind::PmFeedback) {
            let diff_tri: f32 = sine_wave
                .iter()
                .zip(&tri_wave)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            let diff_tx3: f32 = sine_wave
                .iter()
                .zip(&tx3_wave)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            let diff_tx8: f32 = sine_wave
                .iter()
                .zip(&tx8_wave)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(
                diff_tri > 0.01,
                "{kind:?}: Triangle wave must diverge from Sine (diff={diff_tri})"
            );
            assert!(
                diff_tx3 > 0.01,
                "{kind:?}: TX3 wave must diverge from Sine (diff={diff_tx3})"
            );
            assert!(
                diff_tx8 > 0.01,
                "{kind:?}: TX8 wave must diverge from Sine (diff={diff_tx8})"
            );
        }
        let _ = ir::ModOscKind::Off;
    }
}
