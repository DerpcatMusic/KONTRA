//! Shared helpers for `kontra-engine` integration tests.
#![cfg(test)]
#![allow(
    dead_code,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]

pub mod ksp;

use std::f64::consts::TAU;
use std::path::PathBuf;
use std::sync::Arc;

use kontra_effects::Response;
use kontra_engine::{Engine, Plan, Timed, Zone, ir};
use kontra_events::{Event, HostNote, HostPattern};
use kontra_stream::{BlobKey, Encoding, MemSource, Sample, SampleFmt, Store, StoreConfig};
use kontra_time::SampleTime;
use kontra_voice::Region;

pub const RATE: u32 = 48_000;
pub const FMT: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};
pub const STEREO_FMT: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 2,
};

/// A constant-level mono sample: its level identifies which zone sounds.
pub fn region(store: &mut Store, level: f32, frames: u64) -> std::io::Result<Region> {
    let bytes = (0..frames).flat_map(|_| level.to_le_bytes()).collect();
    let key = BlobKey {
        file: format!("dc{level}").into(),
        offset: frames,
        fmt: FMT,
    };
    let sample = store.load(
        &key,
        Arc::new(MemSource::new(FMT, bytes)),
        frames,
        std::slice::from_ref(&(0..frames)),
    )?;
    Ok(Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    })
}

/// A named constant-level mono sample (for tests creating multiple distinct DC samples).
pub fn named_dc_region(store: &mut Store, name: &str, level: f32, frames: u64) -> Region {
    let bytes = (0..frames).flat_map(|_| level.to_le_bytes()).collect();
    let key = BlobKey {
        file: name.into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load dc sample");
    Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    }
}

/// A zone whose output level is `level` at full velocity, centre pan, no velocity scaling.
pub fn zone(store: &mut Store, level: f32) -> Zone {
    Zone::new(region(store, level, 48_000).unwrap(), 60, RATE)
}

/// A named stereo DC zone covering keys `0..=127`.
pub fn dc_zone(store: &mut Store, name: &str, amp: f32, frames: u64) -> Zone {
    let mut bytes = Vec::with_capacity(frames as usize * 8);
    for _ in 0..frames {
        bytes.extend(amp.to_le_bytes());
        bytes.extend(amp.to_le_bytes());
    }
    let sample = store
        .load(
            &BlobKey {
                file: name.into(),
                offset: 0,
                fmt: STEREO_FMT,
            },
            Arc::new(MemSource::new(STEREO_FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load dc sample");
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

/// Loads a generated mono f32 sample into `store`.
pub fn make_sample(
    store: &mut Store,
    name: &str,
    frames: usize,
    f: impl Fn(usize) -> f32,
) -> Arc<Sample> {
    let mut bytes = Vec::with_capacity(frames * 4);
    for i in 0..frames {
        bytes.extend_from_slice(&f(i).to_le_bytes());
    }
    let key = BlobKey {
        file: name.into(),
        offset: 0,
        fmt: FMT,
    };
    store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames as u64,
            std::slice::from_ref(&(0..frames as u64)),
        )
        .expect("load sample")
}

/// A second of a 1 kHz sine at 0.1.
pub fn sine(store: &mut Store) -> Region {
    let frames = 48_000u64;
    let sample = make_sample(store, "sine", frames as usize, |i| {
        (TAU * 1000.0 * i as f64 / 48_000.0).sin() as f32 * 0.1
    });
    Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    }
}

/// A stereo f32 sine region of `frames` at `hz` (amplitude 0.35).
pub fn sine_region(store: &mut Store, name: &str, hz: f64, frames: u64) -> Region {
    let mut bytes = Vec::with_capacity(frames as usize * 8);
    for n in 0..frames {
        let s = (TAU * hz * n as f64 / f64::from(RATE)).sin() as f32 * 0.35;
        bytes.extend_from_slice(&s.to_le_bytes());
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    let key = BlobKey {
        file: name.into(),
        offset: 0,
        fmt: STEREO_FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(STEREO_FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load sine sample");
    Region {
        sample,
        start: 0,
        end: frames,
        loops: None,
        mix: None,
        table: None,
        reverse: false,
    }
}

/// A stereo f32 band-limited multi-harmonic saw region of `frames` at `hz`.
pub fn saw_region(store: &mut Store, name: &str, hz: f64, frames: u64) -> Region {
    let mut bytes = Vec::with_capacity(frames as usize * 8);
    for n in 0..frames {
        let t = n as f64 / f64::from(RATE);
        let mut s = 0.0f64;
        for h in 1..=8 {
            s += (TAU * hz * f64::from(h) * t).sin() / f64::from(h);
        }
        let s = (s * 0.25) as f32;
        bytes.extend_from_slice(&s.to_le_bytes());
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    let key = BlobKey {
        file: name.into(),
        offset: 0,
        fmt: STEREO_FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(STEREO_FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load saw sample");
    Region {
        sample,
        start: 0,
        end: frames,
        loops: None,
        mix: None,
        table: None,
        reverse: false,
    }
}

/// A 1-second mono sine zone on `group` covering keys `0..=127`.
pub fn tone_zone(store: &mut Store, group: u16, freq_hz: f32, amp: f32) -> Zone {
    tone_zone_named(
        store,
        &format!("tone_g{group}_{freq_hz:.0}_{amp:.2}"),
        group,
        freq_hz,
        amp,
    )
}

/// Like [`tone_zone`] with an explicit blob key name.
pub fn tone_zone_named(store: &mut Store, name: &str, group: u16, freq_hz: f32, amp: f32) -> Zone {
    let frames = RATE as usize;
    let sample = make_sample(store, name, frames, |i| {
        (std::f32::consts::TAU * freq_hz * i as f32 / RATE as f32).sin() * amp
    });
    let mut z = Zone::new(
        Region {
            sample,
            start: 0,
            end: frames as u64,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        },
        60,
        RATE,
    );
    z.group = u32::from(group);
    z.keys = 0..=127;
    z
}

/// In-memory stereo sample descriptor + source for `kontra_prepare::prepare` tests.
pub struct MemSample {
    pub ir: ir::Sample,
    pub source: Arc<MemSource>,
}

pub fn stereo_pcm_sample(id: usize, frames: Vec<[f32; 2]>) -> MemSample {
    let mut bytes = Vec::with_capacity(frames.len() * 8);
    for [l, r] in &frames {
        bytes.extend_from_slice(&l.to_le_bytes());
        bytes.extend_from_slice(&r.to_le_bytes());
    }
    let len = bytes.len() as u64;
    let source = Arc::new(MemSource::new(STEREO_FMT, bytes));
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

pub fn dc_sample(id: usize, left: f32, right: f32, frames: usize) -> MemSample {
    stereo_pcm_sample(id, vec![[left, right]; frames])
}

pub fn sine_sample(id: usize, hz: f64, amp: f32, frames: usize) -> MemSample {
    let pcm: Vec<[f32; 2]> = (0..frames)
        .map(|i| {
            let v = (TAU * hz * i as f64 / f64::from(RATE)).sin() as f32 * amp;
            [v, v]
        })
        .collect();
    stereo_pcm_sample(id, pcm)
}

pub fn zone_for(sample: usize, keys: std::ops::RangeInclusive<u8>, root: u8, end: u64) -> ir::Zone {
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

/// Builds an [`Engine`] from an [`ir::Instrument`] through `kontra_prepare::prepare`.
pub fn build_prepared_engine(inst: &ir::Instrument, sources: &[Arc<MemSource>]) -> (Engine, Store) {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let (plan, _) = kontra_prepare::prepare(inst, RATE, &mut store, &|sample| {
        let src = sources
            .get(sample.offset as usize)
            .cloned()
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "missing mem sample")
            })?;
        Ok((src as Arc<dyn kontra_stream::Source>, STEREO_FMT))
    });
    let engine = Engine::new(Arc::new(plan), store.client(), RATE);
    (engine, store)
}

/// Synthetic exponentially decaying stereo impulse response.
pub fn synthetic_ir_response(seconds: f32, seed: u32) -> Response {
    let frames = (RATE as f32 * seconds) as usize;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    let mut sl = seed ^ 0x1234_5678;
    let mut sr = seed ^ 0x9abc_def1;
    for i in 0..frames {
        let t = i as f32 / RATE as f32;
        let env = (-3.5 * t).exp() * 0.06;
        sl = sl.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        sr = sr.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        left.push(((sl as f32 / u32::MAX as f32) * 2.0 - 1.0) * env);
        right.push(((sr as f32 / u32::MAX as f32) * 2.0 - 1.0) * env);
    }
    Response { left, right }
}

/// The plan's groups ignore velocity.
pub fn engine(store: &Store, mut plan: Plan) -> Engine {
    for g in &mut plan.groups {
        g.mods.clear();
    }
    Engine::new(Arc::new(plan), store.client(), RATE)
}

pub fn host(key: u8) -> HostNote {
    host_ch(0, key)
}

pub fn host_ch(channel: u8, key: u8) -> HostNote {
    HostNote {
        port: 0,
        channel,
        key,
        id: -1,
        clap: true,
    }
}

pub fn on(key: u8, velocity: f64) -> Timed<Event> {
    on_at(0, key, velocity)
}

pub fn on_at(at: u64, key: u8, velocity: f64) -> Timed<Event> {
    on_ch(at, 0, key, velocity)
}

pub fn on_ch(at: u64, channel: u8, key: u8, velocity: f64) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOn {
            note: host_ch(channel, key),
            velocity,
            tune: 0.0,
        },
    }
}

pub fn off(key: u8) -> Timed<Event> {
    off_at(0, key)
}

pub fn off_at(at: u64, key: u8) -> Timed<Event> {
    off_ch(at, 0, key)
}

pub fn off_ch(at: u64, channel: u8, key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::NoteOff(HostPattern {
            port: 0,
            channel: i32::from(channel),
            key: i32::from(key),
            id: -1,
            clap: true,
        }),
    }
}

pub fn cc(controller: u8, value: u8) -> Timed<Event> {
    cc_at(0, controller, value)
}

pub fn cc_at(at: u64, controller: u8, value: u8) -> Timed<Event> {
    cc_ch(at, 0, controller, value)
}

pub fn cc_ch(at: u64, channel: u8, controller: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xB0 | (channel & 0x0F), controller, value),
    }
}

pub fn pitch_bend(at: u64, raw14: u16) -> Timed<Event> {
    let lsb = (raw14 & 0x7F) as u8;
    let msb = ((raw14 >> 7) & 0x7F) as u8;
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xE0, lsb, msb),
    }
}

pub fn channel_at(at: u64, channel: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xD0 | (channel & 0x0F), value, 0),
    }
}

pub fn poly_at(at: u64, channel: u8, key: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body: Event::midi1(0xA0 | (channel & 0x0F), key, value),
    }
}

/// Plays `events` at the start of a 256-frame block and returns the level at frame 128.
pub fn level(engine: &mut Engine, events: &[Timed<Event>]) -> [f32; 2] {
    let now = engine.now();
    let input: Vec<_> = events
        .iter()
        .map(|e| Timed {
            at: now,
            body: e.body,
        })
        .collect();
    let mut out = vec![[0.0; 2]; 256];
    engine.process(&mut out, &input);
    out[128]
}

/// Renders `total_frames` in `block_size` chunks, filtering `events` by timestamp `[pos, pos + len)`.
pub fn render_blocks_pos(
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

/// Renders `total` frames in `block`-frame chunks, slicing `events` by timestamp into each block.
pub fn render_blocks(
    engine: &mut Engine,
    events: &[Timed<Event>],
    total: usize,
    block: usize,
) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0f32; 2]; total];
    let mut done = 0usize;
    let mut cursor = 0usize;
    while done < total {
        let len = (total - done).min(block);
        let start = engine.now().0;
        let end = start + len as u64;
        while cursor < events.len() && events[cursor].at.0 < start {
            cursor += 1;
        }
        let from = cursor;
        while cursor < events.len() && events[cursor].at.0 < end {
            cursor += 1;
        }
        engine.process(&mut out[done..done + len], &events[from..cursor]);
        done += len;
    }
    out
}

/// Renders `frames` in a single `engine.process` call.
pub fn render(engine: &mut Engine, events: &[Timed<Event>], frames: usize) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0f32; 2]; frames];
    engine.process(&mut out, events);
    out
}

/// Stereo RMS over both channels (f64).
pub fn rms_f64(buf: &[[f32; 2]]) -> f64 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f64 = buf
        .iter()
        .map(|[l, r]| f64::from(*l) * f64::from(*l) + f64::from(*r) * f64::from(*r))
        .sum();
    (sum / (2.0 * buf.len() as f64)).sqrt()
}

/// Stereo RMS over both channels (f32).
pub fn rms(buf: &[[f32; 2]]) -> f32 {
    rms_f64(buf) as f32
}

pub fn rms_channel(buf: &[[f32; 2]], ch: usize) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f64 = buf
        .iter()
        .map(|f| f64::from(f[ch]) * f64::from(f[ch]))
        .sum();
    (sum / buf.len() as f64).sqrt() as f32
}

pub fn mean_channel(buf: &[[f32; 2]], ch: usize) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    let sum: f64 = buf.iter().map(|f| f64::from(f[ch])).sum();
    (sum / buf.len() as f64) as f32
}

pub fn diff_rms(a: &[[f32; 2]], b: &[[f32; 2]]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = a[..n]
        .iter()
        .zip(&b[..n])
        .map(|(x, y)| {
            let dl = f64::from(x[0] - y[0]);
            let dr = f64::from(x[1] - y[1]);
            dl * dl + dr * dr
        })
        .sum();
    (sum / (2.0 * n as f64)).sqrt()
}

pub fn l1_diff(a: &[[f32; 2]], b: &[[f32; 2]]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x[0] - y[0]).abs() + (x[1] - y[1]).abs())
        .sum()
}

pub fn peak_abs(buf: &[[f32; 2]]) -> f32 {
    buf.iter()
        .fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()))
}

pub fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

pub fn first_sound(out: &[[f32; 2]], channel: usize) -> Option<usize> {
    out.iter().position(|frame| frame[channel].abs() > 1e-4)
}

pub fn sine_buf(frames: usize, hz: f32, amp: f32) -> Vec<[f32; 2]> {
    (0..frames)
        .map(|i| {
            let s = (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin() * amp;
            [s, s]
        })
        .collect()
}

pub fn estimate_freq_hz(buf: &[[f32; 2]]) -> f32 {
    let mut crossings = 0usize;
    for w in buf.windows(2) {
        if w[0][0] <= 0.0 && w[1][0] > 0.0 {
            crossings += 1;
        }
    }
    let dur = buf.len() as f32 / RATE as f32;
    crossings as f32 / dur
}

pub fn spectral_centroid_hz(x: &[f32], rate: u32) -> f64 {
    let n = x.len().min(2048);
    let mut num = 0.0;
    let mut den = 0.0;
    for k in 1..n / 2 {
        let mut re = 0.0;
        let mut im = 0.0;
        let w = TAU * k as f64 / n as f64;
        for (i, &v) in x.iter().take(n).enumerate() {
            let hann = 0.5 - 0.5 * (TAU * i as f64 / n as f64).cos();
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
