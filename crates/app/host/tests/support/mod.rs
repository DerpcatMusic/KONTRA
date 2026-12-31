//! Shared test support for `kontra-host` integration tests.
#![allow(
    dead_code,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

pub mod script_transform;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kontra_engine::{
    Engine, Event, HostNote, HostPattern, Loop, Plan, Region, SampleTime, Timed, Zone, ir,
};
use kontra_host::rack::{Part, Rack, RackAudio, RenderMode};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
use kontra_ui_model as ui;

pub const RATE: u32 = 48_000;
pub const BLOCK: usize = 256;
pub const MONO_F32: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};

// ── Temporary directories ───────────────────────────────────────────────────

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> Self {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("kontra-host-{label}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    pub fn with_samples(label: &str) -> Self {
        let dir = Self::new(label);
        std::fs::create_dir_all(dir.0.join("Samples")).expect("create Samples dir");
        dir
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn join(&self, rel: impl AsRef<Path>) -> PathBuf {
        self.0.join(rel)
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ── WAV writers ─────────────────────────────────────────────────────────────

pub fn wav_mono_i16_bytes(rate: u32, samples: &[i16], cues: &[u32]) -> Vec<u8> {
    wav_mono_i16_bytes_loop(rate, samples, cues, None)
}

pub fn wav_mono_i16_bytes_loop(
    rate: u32,
    samples: &[i16],
    cues: &[u32],
    loop_range: Option<(u32, u32)>,
) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize + 256);
    wav.extend_from_slice(b"RIFF\0\0\0\0WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    if !cues.is_empty() {
        let cue_size = 4u32 + (cues.len() as u32) * 24;
        wav.extend_from_slice(b"cue ");
        wav.extend_from_slice(&cue_size.to_le_bytes());
        wav.extend_from_slice(&(cues.len() as u32).to_le_bytes());
        for (idx, &offset) in cues.iter().enumerate() {
            wav.extend_from_slice(&((idx + 1) as u32).to_le_bytes());
            wav.extend_from_slice(&offset.to_le_bytes());
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&0u32.to_le_bytes());
            wav.extend_from_slice(&0u32.to_le_bytes());
            wav.extend_from_slice(&offset.to_le_bytes());
        }
    }
    if let Some((lo, hi)) = loop_range {
        wav.extend_from_slice(b"smpl");
        wav.extend_from_slice(&(36u32 + 24).to_le_bytes());
        for _ in 0..7 {
            wav.extend_from_slice(&0u32.to_le_bytes());
        }
        wav.extend_from_slice(&1u32.to_le_bytes());
        wav.extend_from_slice(&0u32.to_le_bytes());
        wav.extend_from_slice(&0u32.to_le_bytes());
        wav.extend_from_slice(&0u32.to_le_bytes());
        wav.extend_from_slice(&lo.to_le_bytes());
        wav.extend_from_slice(&hi.to_le_bytes());
        wav.extend_from_slice(&0u32.to_le_bytes());
        wav.extend_from_slice(&0u32.to_le_bytes());
    }
    let riff_size = (wav.len() - 8) as u32;
    wav[4..8].copy_from_slice(&riff_size.to_le_bytes());
    wav
}

pub fn wav_mono_f32_bytes(rate: u32, samples: &[f32], cues: &[u32]) -> Vec<u8> {
    let pcm: Vec<i16> = samples
        .iter()
        .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
        .collect();
    wav_mono_i16_bytes(rate, &pcm, cues)
}

fn write_bytes(path: &Path, bytes: &[u8], label: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent dir");
    }
    std::fs::write(path, bytes).expect(label);
}

pub fn write_wav_mono(path: &Path, samples: &[f32], cues: &[u32]) {
    write_bytes(
        path,
        &wav_mono_f32_bytes(RATE, samples, cues),
        "write mono wav",
    );
}

pub fn write_wav_mono_i16(path: &Path, rate: u32, samples: &[i16]) {
    write_bytes(
        path,
        &wav_mono_i16_bytes(rate, samples, &[]),
        "write mono i16 wav",
    );
}

pub fn write_png_header(path: &Path, width: u32, height: u32) {
    let mut png = Vec::with_capacity(33);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&width.to_be_bytes());
    png.extend_from_slice(&height.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0]);
    png.extend_from_slice(&0u32.to_be_bytes());
    write_bytes(path, &png, "write png header");
}

pub fn sine_wav_bytes(rate: u32, hz: f64, amp: f64, frames: usize, cues: &[u32]) -> Vec<u8> {
    sine_wav_bytes_loop(rate, hz, amp, frames, cues, None)
}

pub fn sine_wav_bytes_loop(
    rate: u32,
    hz: f64,
    amp: f64,
    frames: usize,
    cues: &[u32],
    loop_range: Option<(u32, u32)>,
) -> Vec<u8> {
    let pcm: Vec<i16> = (0..frames)
        .map(|i| {
            let s = if hz > 0.0 {
                (std::f64::consts::TAU * hz * i as f64 / f64::from(rate)).sin() * amp
            } else {
                0.0
            };
            (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
        })
        .collect();
    wav_mono_i16_bytes_loop(rate, &pcm, cues, loop_range)
}

pub fn write_sine_wav(path: &Path, hz: f64, amp: f64, frames: usize, cues: &[u32]) {
    write_bytes(
        path,
        &sine_wav_bytes(RATE, hz, amp, frames, cues),
        "write sine wav",
    );
}

pub fn write_sine_wav_loop(
    path: &Path,
    hz: f64,
    amp: f64,
    frames: usize,
    cues: &[u32],
    loop_range: Option<(u32, u32)>,
) {
    write_bytes(
        path,
        &sine_wav_bytes_loop(RATE, hz, amp, frames, cues, loop_range),
        "write sine wav",
    );
}

pub fn wav_stereo_i16_bytes(rate: u32, frames: &[[i16; 2]]) -> Vec<u8> {
    let data_bytes = (frames.len() * 4) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36u32 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &[l, r] in frames {
        wav.extend_from_slice(&l.to_le_bytes());
        wav.extend_from_slice(&r.to_le_bytes());
    }
    wav
}

pub fn write_wav_stereo(path: &Path, frames: &[[f32; 2]]) {
    let pcm: Vec<[i16; 2]> = frames
        .iter()
        .map(|&[l, r]| {
            [
                (l.clamp(-1.0, 1.0) * 32767.0).round() as i16,
                (r.clamp(-1.0, 1.0) * 32767.0).round() as i16,
            ]
        })
        .collect();
    write_bytes(path, &wav_stereo_i16_bytes(RATE, &pcm), "write stereo wav");
}

pub fn sample_zone(store: &mut Store, name: &str, samples: &[f32]) -> Zone {
    zone_from_samples(store, name, samples, 0, 60, false)
}

// ── Zones & samples ─────────────────────────────────────────────────────────

pub fn zone_from_samples(
    store: &mut Store,
    label: &str,
    samples: &[f32],
    group: u32,
    root: u8,
    looped: bool,
) -> Zone {
    let frames = samples.len() as u64;
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let key = BlobKey {
        file: label.into(),
        offset: 0,
        fmt: MONO_F32,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(MONO_F32, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    let loops = if looped {
        Region::pack_loops([Loop {
            start: 0,
            end: frames,
            count: 0,
            alternating: false,
            until_release: false,
            crossfade: 0,
            tune_ratio: 1.0,
        }])
    } else {
        None
    };
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops,
        reverse: false,
    };
    let mut z = Zone::new(region, root, RATE);
    z.keys = 0..=127;
    z.velocities = 0..=127;
    z.group = group;
    z
}

pub fn dc_zone(store: &mut Store, level: f32, group: u32) -> Zone {
    let tag = format!("dc_{}_{group}", level.to_bits());
    dc_zone_tagged(store, &tag, level, group, 96_000)
}

pub fn dc_zone_tagged(store: &mut Store, tag: &str, level: f32, group: u32, frames: usize) -> Zone {
    let samples = vec![level; frames];
    zone_from_samples(store, tag, &samples, group, 60, false)
}

#[expect(clippy::too_many_arguments, reason = "one zone setting each")]
pub fn sine_zone(
    store: &mut Store,
    tag: &str,
    hz: f32,
    amp: f32,
    frames: usize,
    group: u32,
    root: u8,
    looped: bool,
) -> Zone {
    let samples: Vec<f32> = (0..frames)
        .map(|i| (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin() * amp)
        .collect();
    zone_from_samples(store, tag, &samples, group, root, looped)
}

#[expect(clippy::too_many_arguments, reason = "one zone setting each")]
pub fn saw_zone(
    store: &mut Store,
    tag: &str,
    hz: f32,
    amp: f32,
    frames: usize,
    group: u32,
    root: u8,
    looped: bool,
) -> Zone {
    let samples: Vec<f32> = (0..frames)
        .map(|i| {
            let phase = (i as f32 * hz / RATE as f32).fract();
            (2.0 * phase - 1.0) * amp
        })
        .collect();
    zone_from_samples(store, tag, &samples, group, root, looped)
}

pub fn impulse_zone(store: &mut Store, amp: f32, frames: usize) -> Zone {
    let mut samples = vec![0.0f32; frames];
    samples[0] = amp;
    zone_from_samples(
        store,
        &format!("imp_{frames}_{}", amp.to_bits()),
        &samples,
        0,
        60,
        false,
    )
}

pub fn complex_tone_zone(store: &mut Store, label: &str, frames: usize) -> Zone {
    let samples: Vec<f32> = (0..frames)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            0.22 * (std::f32::consts::TAU * 110.0 * t).sin()
                + 0.14 * (std::f32::consts::TAU * 330.0 * t).sin()
                + 0.10 * (std::f32::consts::TAU * 770.0 * t).sin()
                + 0.08 * (std::f32::consts::TAU * 1760.0 * t).sin()
        })
        .collect();
    zone_from_samples(store, label, &samples, 0, 60, false)
}

// ── MIDI & Host events ──────────────────────────────────────────────────────

pub fn host_note(port: u8, channel: u8, key: u8) -> HostNote {
    HostNote {
        port,
        channel,
        key,
        id: -1,
        clap: true,
    }
}

pub fn note_on_ev(key: u8) -> Event {
    note_on_ch(0, key, 1.0)
}

pub fn note_on_ch(channel: u8, key: u8, velocity: f64) -> Event {
    Event::NoteOn {
        note: HostNote {
            port: 0,
            channel,
            key,
            id: -1,
            clap: true,
        },
        velocity,
        tune: 0.0,
    }
}

pub fn note_on_midi(channel: u8, key: u8, vel7: u8) -> Event {
    Event::NoteOn {
        note: HostNote {
            port: 0,
            channel,
            key,
            id: i32::from(key) + 10,
            clap: false,
        },
        velocity: f64::from(vel7) / 127.0,
        tune: 0.0,
    }
}

pub fn note_off_ev(key: u8) -> Event {
    note_off_ch(0, key)
}

pub fn rack_note_on(key: u8) -> (u32, Event) {
    (0, note_on_ev(key))
}

pub fn rack_note_off(key: u8) -> (u32, Event) {
    (0, note_off_ev(key))
}

pub fn note_off_ch(channel: u8, key: u8) -> Event {
    Event::NoteOff(HostPattern {
        port: 0,
        channel: i32::from(channel),
        key: i32::from(key),
        id: -1,
        clap: true,
    })
}

pub fn midi_note_on(key: u8, vel: u8) -> Event {
    note_on_midi(0, key, vel)
}

pub fn midi_note_off(key: u8) -> Event {
    note_off_midi(-1, key)
}

pub fn midi_note_off_ch(channel: u8, key: u8) -> Event {
    note_off_midi(i32::from(channel), key)
}

pub fn send_and_pump(
    rack: &mut Rack,
    audio: &mut RackAudio,
    ev: Event,
    blocks: usize,
) -> Vec<[f32; 2]> {
    pump_events(rack, audio, &[(0u32, ev)], blocks)
}

pub fn note_off_midi(channel: i32, key: u8) -> Event {
    Event::NoteOff(HostPattern {
        port: -1,
        channel,
        key: i32::from(key),
        id: -1,
        clap: false,
    })
}

pub fn timed(at: u64, body: Event) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body,
    }
}

pub fn timed_on(key: u8) -> Timed<Event> {
    timed(0, note_on_ev(key))
}

pub fn timed_on_vel(at: u64, key: u8, velocity: f64) -> Timed<Event> {
    timed(at, note_on_ch(0, key, velocity))
}

pub fn timed_off(key: u8) -> Timed<Event> {
    timed(0, note_off_ev(key))
}

pub fn timed_off_at(at: u64, key: u8) -> Timed<Event> {
    timed(at, note_off_ev(key))
}

pub fn timed_cc(controller: u8, value: u8) -> Timed<Event> {
    timed(0, Event::midi1(0xB0, controller, value))
}

pub fn timed_bend(value: f64) -> Timed<Event> {
    let raw = ((value.clamp(-1.0, 1.0) + 1.0) * 8192.0)
        .round()
        .clamp(0.0, 16383.0) as u16;
    timed(0, Event::midi1(0xE0, (raw & 0x7F) as u8, (raw >> 7) as u8))
}

pub fn timed_pressure(value: u8) -> Timed<Event> {
    timed(0, Event::midi1(0xD0, value, 0))
}

pub fn ump_cc(channel: u8, cc: u8, val: u8) -> Event {
    let word = (0x2u32 << 28)
        | (0xBu32 << 20)
        | (u32::from(channel & 0xF) << 16)
        | (u32::from(cc & 0x7F) << 8)
        | u32::from(val & 0x7F);
    Event::Ump([word, 0])
}

pub fn ump_pitch_bend(channel: u8, val14: u16) -> Event {
    let lsb = (val14 & 0x7F) as u32;
    let msb = ((val14 >> 7) & 0x7F) as u32;
    let word =
        (0x2u32 << 28) | (0xEu32 << 20) | (u32::from(channel & 0xF) << 16) | (lsb << 8) | msb;
    Event::Ump([word, 0])
}

pub fn ump_aftertouch(channel: u8, pressure: u8) -> Event {
    let word = (0x2u32 << 28)
        | (0xDu32 << 20)
        | (u32::from(channel & 0xF) << 16)
        | (u32::from(pressure & 0x7F) << 8);
    Event::Ump([word, 0])
}

pub fn ump_poly_at(channel: u8, key: u8, pressure: u8) -> Event {
    let word = (0x2u32 << 28)
        | (0xAu32 << 20)
        | (u32::from(channel & 0xF) << 16)
        | (u32::from(key & 0x7F) << 8)
        | u32::from(pressure & 0x7F);
    Event::Ump([word, 0])
}

pub fn ump_program_change(channel: u8, program: u8) -> Event {
    let word = (0x2u32 << 28)
        | (0xCu32 << 20)
        | (u32::from(channel & 0xF) << 16)
        | (u32::from(program & 0x7F) << 8);
    Event::Ump([word, 0])
}

// ── Engine & Rack helpers ───────────────────────────────────────────────────

/// Reads array files from disk, as the host does.
#[derive(Debug)]
pub struct DiskFiles;

impl kontra_engine::files::Files for DiskFiles {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }
}

#[cfg(feature = "compat")]
pub fn ksp_engine(store: &Store, zones: Vec<Zone>, source: &str) -> Engine {
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let mut plan = Plan::new(zones, 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

#[cfg(feature = "compat")]
pub fn ksp_engine_with_files(store: &Store, zones: Vec<Zone>, source: &str) -> Engine {
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let mut plan = Plan::new(zones, 16);
    let mut planned = kontra_host::script::plan(&script, &[], &[]);
    planned.files = Some(Arc::new(DiskFiles));
    plan.scripts = vec![planned];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

#[cfg(feature = "compat")]
pub fn ksp_engine_multi(store: &Store, zones: Vec<Zone>, sources: &[&str]) -> Engine {
    let mut plan = Plan::new(zones, 16);
    plan.scripts = sources
        .iter()
        .map(|s| kontra_host::script::plan(&kontra_ksp::compile(s, &[]).unwrap(), &[], &[]))
        .collect();
    Engine::new(Arc::new(plan), store.client(), RATE)
}

#[cfg(feature = "compat")]
pub fn ksp_engine_plan(store: &Store, mut plan: Plan, source: &str) -> Engine {
    let script = kontra_ksp::compile(source, &[]).unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

#[cfg(feature = "compat")]
pub fn ksp_plan_with_slots(store: &Store, mut plan: Plan, source: &str) -> Engine {
    let script = kontra_ksp::compile(source, &[]).unwrap();
    plan.slot_shapes.types = kontra_format_kontakt::slot_types();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

#[cfg(feature = "compat")]
pub fn ksp_engine_with_slots(store: &Store, zones: Vec<Zone>, source: &str) -> Engine {
    let mut plan = Plan::new(zones, 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    ksp_plan_with_slots(store, plan, source)
}

#[cfg(feature = "compat")]
pub fn ksp_msg_on_note(source: &str) -> String {
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = ksp_engine(&store, Vec::new(), source);
    engine_level(&mut e, &[timed_on(60)]);
    e.last_message().to_owned()
}

pub fn lua_engine_plan(store: &Store, mut plan: Plan, source: &str) -> Engine {
    let compiled = kontra_lua::compile(source, &[], &[]).unwrap();
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

pub fn lua_engine(store: &mut Store, source: &str) -> Engine {
    let zones = vec![dc_zone(store, 0.5, 0)];
    let mut plan = Plan::new(zones, 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    lua_engine_plan(store, plan, source)
}

#[cfg(feature = "compat")]
pub fn load_uvip_file(dir: &Path, name: &str, xml: &str) -> (Rack, RackAudio) {
    let uvip = dir.join(name);
    write_bytes(&uvip, xml.as_bytes(), "write uvip");
    let (mut rack, mut audio) = new_offline_rack();
    rack.load(0, &uvip).expect("load UVI .uvip into Rack");
    pump(&mut rack, &mut audio, 4);
    (rack, audio)
}

#[cfg(feature = "compat")]
pub fn load_uvip_rack(dir: &Path, xml: &str) -> (Rack, RackAudio) {
    load_uvip_file(dir, "test.uvip", xml)
}

#[cfg(feature = "compat")]
pub fn load_uvip_slot(
    rack: &mut Rack,
    audio: &mut RackAudio,
    slot: usize,
    path: &Path,
    xml: &str,
    blocks: usize,
) {
    write_bytes(path, xml.as_bytes(), "write uvip");
    rack.load(slot, path)
        .expect("load UVI .uvip into Rack slot");
    pump(rack, audio, blocks);
}

pub fn settle_rack(rack: &mut Rack, audio: &mut RackAudio) {
    for _ in 0..8 {
        rack.tick();
        audio.process(BLOCK, &[]);
    }
    rack.tick();
}

pub fn render_mono_note(
    rack: &mut Rack,
    audio: &mut RackAudio,
    key: u8,
    vel: u8,
    blocks: usize,
) -> Vec<f32> {
    render_stereo_note(rack, audio, key, vel, blocks)
        .into_iter()
        .map(|s| s[0])
        .collect()
}

pub fn render_stereo_held(
    rack: &mut Rack,
    audio: &mut RackAudio,
    key: u8,
    vel: u8,
    blocks: usize,
) -> Vec<[f32; 2]> {
    pump_events(rack, audio, &[(0u32, note_on_midi(0, key, vel))], blocks)
}

pub fn release_key(rack: &mut Rack, audio: &mut RackAudio, key: u8) {
    pump_events(rack, audio, &[(0u32, note_off_midi(-1, key))], 4);
}

pub fn estimate_hz_rate(samples: &[f32]) -> f64 {
    estimate_hz(samples, f64::from(RATE))
}

pub fn settle_browser(browser: &mut kontra_host::browser::Browser) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while browser.scanning() {
        assert!(
            std::time::Instant::now() < deadline,
            "browser scan timed out"
        );
        browser.poll();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    browser.poll();
}

pub fn render_rack_blocks(
    audio: &mut RackAudio,
    output: usize,
    blocks: usize,
    first_events: &[(u32, Event)],
) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(blocks * BLOCK);
    for i in 0..blocks {
        audio.process(BLOCK, if i == 0 { first_events } else { &[] });
        out.extend_from_slice(audio.output(output, BLOCK));
    }
    out
}

pub fn render_engine_blocks(
    engine: &mut Engine,
    events: &[Timed<Event>],
    total_frames: usize,
    block: usize,
) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(total_frames);
    let mut offset = 0usize;
    let mut block_buf = vec![[0.0f32; 2]; block];
    while offset < total_frames {
        let len = (total_frames - offset).min(block);
        let mut block_events = Vec::new();
        for ev in events {
            let at = ev.at.0 as usize;
            if at >= offset && at < offset + len {
                block_events.push(Timed {
                    at: SampleTime((at - offset) as u64),
                    body: ev.body,
                });
            }
        }
        engine.process(&mut block_buf[..len], &block_events);
        out.extend_from_slice(&block_buf[..len]);
        offset += len;
    }
    out
}

pub fn render_stereo_note(
    rack: &mut Rack,
    audio: &mut RackAudio,
    key: u8,
    vel: u8,
    blocks: usize,
) -> Vec<[f32; 2]> {
    let out = pump_events(rack, audio, &[(0u32, note_on_midi(0, key, vel))], blocks);
    audio.process(BLOCK, &[(0u32, note_off_midi(-1, key))]);
    pump(rack, audio, 4);
    out
}

pub fn new_rack() -> (Rack, RackAudio) {
    new_rack_with_block(BLOCK)
}

pub fn new_rack_with_block(block: usize) -> (Rack, RackAudio) {
    let store = Store::new(StoreConfig::DEFAULT).expect("store");
    Rack::new(RATE, store, block)
}

pub fn new_offline_rack() -> (Rack, RackAudio) {
    let (rack, mut audio) = new_rack();
    audio.set_render_mode(RenderMode::Offline);
    (rack, audio)
}

pub fn pump(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(blocks * BLOCK);
    for _ in 0..blocks {
        rack.tick();
        audio.process(BLOCK, &[]);
        out.extend_from_slice(audio.output(0, BLOCK));
    }
    rack.tick();
    out
}

pub fn pump_events(
    rack: &mut Rack,
    audio: &mut RackAudio,
    events: &[(u32, Event)],
    blocks: usize,
) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(blocks * BLOCK);
    for i in 0..blocks {
        rack.tick();
        if i == 0 {
            audio.process(BLOCK, events);
        } else {
            audio.process(BLOCK, &[]);
        }
        out.extend_from_slice(audio.output(0, BLOCK));
    }
    rack.tick();
    out
}

pub fn render_engine(engine: &mut Engine, events: &[Timed<Event>], frames: usize) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(frames);
    let mut done = 0;
    while done < frames {
        let n = (frames - done).min(256);
        let mut block = vec![[0.0f32; 2]; n];
        engine.process(&mut block, if done == 0 { events } else { &[] });
        out.extend_from_slice(&block);
        done += n;
    }
    out
}

/// Left level at the end of a 4096-frame block.
pub fn engine_level(e: &mut Engine, input: &[Timed<Event>]) -> f32 {
    let mut out = vec![[0.0; 2]; 4096];
    e.process(&mut out, input);
    out.last().unwrap()[0]
}

pub fn fx(kind: ir::EffectKind) -> ir::Effect {
    ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    }
}

pub fn ksp_ir_script(slot: usize, source: impl Into<String>) -> ir::Script {
    ir::Script {
        name: format!("slot_{slot}"),
        slot,
        dialect: ir::Dialect::Ksp,
        source: source.into(),
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    }
}

pub fn make_part(name: &str) -> Part {
    Part {
        editor_state: Default::default(),
        path: None,
        source: None,
        preferred_container: None,
        recall: kontra_engine::Recall::Restart,
        name: name.into(),
        diagnostics: vec![],
        #[cfg(feature = "compat")]
        faces: vec![],
        mix: kontra_host::rack::Mix::DEFAULT,
        solo: false,
        mute: false,
        note_length: false,
        script: Default::default(),
        plan: None,
        delays: None,
        view: None,
        slot_types: Vec::new(),
        slot_responses: Vec::new(),
        load_overrides: Default::default(),
        modified: false,
        named: Default::default(),
        sounds: Default::default(),
        mixer: Default::default(),
    }
}

pub fn make_editor_part(
    name: &str,
    plan: Arc<Plan>,
    scripts: Vec<(String, String, String)>,
) -> Part {
    let mut part = make_part(name);
    part.editor_state
        .init_for_load("Test".to_owned(), plan.groups.len(), scripts);
    part.plan = Some(plan);
    part
}

pub fn dc_plan(store: &mut Store, tag: &str, level: f32) -> Plan {
    let z = dc_zone_tagged(store, tag, level, 0, 96_000);
    let mut plan = Plan::new(vec![z], 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan
}

pub fn dc_engine(store: &mut Store, tag: &str, level: f32) -> Box<Engine> {
    let plan = dc_plan(store, tag, level);
    Box::new(Engine::new(Arc::new(plan), store.client(), RATE))
}

pub fn rack_dc_engine(store: &mut Store, level: f32) -> Box<Engine> {
    dc_engine(store, &format!("dc{level}"), level)
}

pub fn rack_dc_plan(store: &mut Store, level: f32) -> Plan {
    dc_plan(store, &format!("dc{level}"), level)
}

pub fn rack_ch_note(channel: u8) -> Event {
    note_on_ch(channel, 60, 1.0)
}

pub fn rack_out_level(audio: &RackAudio, pair: usize) -> f32 {
    let o = audio.output(pair, BLOCK);
    o.iter().map(|s| s[0]).sum::<f32>() / o.len() as f32
}

pub fn rack_play(audio: &mut RackAudio, input: &[(u32, Event)]) -> [f32; 2] {
    audio.process(BLOCK, input);
    for _ in 0..40 {
        audio.process(BLOCK, &[]);
    }
    [rack_out_level(audio, 0), rack_out_level(audio, 1)]
}

pub fn rack_loudest(audio: &mut RackAudio) -> f32 {
    audio.process(BLOCK, &[(0, rack_ch_note(0))]);
    let mut best = rack_out_level(audio, 0).abs();
    for _ in 0..8 {
        audio.process(BLOCK, &[]);
        best = best.max(rack_out_level(audio, 0).abs());
    }
    best
}

pub fn tone_wav_bytes() -> Vec<u8> {
    let samples = vec![i16::MAX / 2; 16_384];
    wav_mono_i16_bytes(RATE, &samples, &[])
}

pub fn sfz_library(at: &Path, extra: &str) {
    std::fs::create_dir_all(at).unwrap();
    std::fs::write(at.join("a.wav"), tone_wav_bytes()).unwrap();
    let sfz = format!("<region> sample=a.wav key=60\n{extra}");
    std::fs::write(at.join("x.sfz"), sfz).unwrap();
}

pub fn widget_index(rack: &Rack, part: usize, name: &str) -> usize {
    rack.parts()[part]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .expect("part view")
        .tree()
        .widgets
        .iter()
        .position(|w| w.name == name)
        .unwrap_or_else(|| panic!("missing widget {name} in part {part}"))
}

pub fn widget_text(rack: &Rack, part: usize, name: &str) -> String {
    let idx = widget_index(rack, part, name);
    rack.parts()[part]
        .as_ref()
        .and_then(|p| p.view.as_ref())
        .expect("part view")
        .tree()
        .widgets[idx]
        .text
        .clone()
}

pub fn set_ctrl(rack: &mut Rack, part: usize, idx: usize, value: f64) {
    rack.control(part, idx, None, value, ui::UiModifiers::default());
}

pub fn set_widget(rack: &mut Rack, audio: &mut RackAudio, part: usize, name: &str, value: f64) {
    let idx = widget_index(rack, part, name);
    set_ctrl(rack, part, idx, value);
    pump(rack, audio, 4);
}

// ── Audio metrics & assertions ──────────────────────────────────────────────

pub fn rms_slice(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt()
}

pub fn rms_ch(frames: &[[f32; 2]], ch: usize) -> f32 {
    if frames.is_empty() {
        return 0.0;
    }
    let sum: f32 = frames.iter().map(|f| f[ch] * f[ch]).sum();
    (sum / frames.len() as f32).sqrt()
}

pub fn rms_stereo(frames: &[[f32; 2]]) -> (f64, f64) {
    if frames.is_empty() {
        return (0.0, 0.0);
    }
    let mut sl = 0.0f64;
    let mut sr = 0.0f64;
    for &[l, r] in frames {
        sl += f64::from(l) * f64::from(l);
        sr += f64::from(r) * f64::from(r);
    }
    let n = frames.len() as f64;
    ((sl / n).sqrt(), (sr / n).sqrt())
}

pub fn rms_mono(frames: &[[f32; 2]]) -> f32 {
    let (l, r) = rms_stereo(frames);
    ((l * l + r * r) * 0.5).sqrt() as f32
}

pub fn peak(frames: &[[f32; 2]]) -> f32 {
    frames
        .iter()
        .flat_map(|f| [f[0].abs(), f[1].abs()])
        .fold(0.0f32, f32::max)
}

pub fn max_step(frames: &[[f32; 2]]) -> f32 {
    frames
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs()))
        .fold(0.0f32, f32::max)
}

pub fn diff_rms(a: &[[f32; 2]], b: &[[f32; 2]]) -> f32 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let sum: f32 = a
        .iter()
        .zip(b.iter())
        .map(|(x, y)| {
            let dl = x[0] - y[0];
            let dr = x[1] - y[1];
            0.5 * (dl * dl + dr * dr)
        })
        .sum();
    (sum / n as f32).sqrt()
}

pub fn null_db(got: &[[f32; 2]], want: &[[f32; 2]]) -> f64 {
    let (mut sig, mut err) = (0.0_f64, 0.0_f64);
    for (g, w) in got.iter().zip(want) {
        for ch in 0..2 {
            sig += f64::from(w[ch]).powi(2);
            err += (f64::from(g[ch]) - f64::from(w[ch])).powi(2);
        }
    }
    assert!(sig > 1.0, "the reference is audible");
    10.0 * (err.max(1e-30) / sig).log10()
}

pub fn dft_mag(frames: &[[f32; 2]], ch: usize, hz: f64, rate: f64) -> f64 {
    if frames.is_empty() {
        return 0.0;
    }
    let mut re = 0.0f64;
    let mut im = 0.0f64;
    let w = std::f64::consts::TAU * hz / rate;
    for (i, frame) in frames.iter().enumerate() {
        let s = f64::from(frame[ch]);
        let a = w * i as f64;
        re += s * a.cos();
        im -= s * a.sin();
    }
    2.0 * (re * re + im * im).sqrt() / frames.len() as f64
}

pub fn rms_diff_db(a: &[[f32; 2]], b: &[[f32; 2]]) -> f32 {
    let mut err = 0.0f64;
    let mut ref_e = 0.0f64;
    for (x, y) in a.iter().zip(b.iter()) {
        for c in 0..2 {
            let d = f64::from(x[c] - y[c]);
            err += d * d;
            ref_e += f64::from(y[c]) * f64::from(y[c]);
        }
    }
    if err <= 1e-18 {
        return -180.0;
    }
    10.0 * (err / ref_e.max(1e-18)).log10() as f32
}

pub fn energy_stereo(samples: &[[f32; 2]]) -> f32 {
    samples.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum()
}

pub fn high_freq_energy(buf: &[[f32; 2]]) -> f32 {
    if buf.len() < 2 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for i in 1..buf.len() {
        let dl = buf[i][0] - buf[i - 1][0];
        let dr = buf[i][1] - buf[i - 1][1];
        sum += dl * dl + dr * dr;
    }
    (sum / (2.0 * (buf.len() - 1) as f32)).sqrt()
}

pub fn assert_clean_audio(audio: &[[f32; 2]], label: &str) {
    for (i, &[l, r]) in audio.iter().enumerate() {
        assert!(
            l.is_finite() && r.is_finite(),
            "{label}: non-finite at frame {i}"
        );
        assert!(
            l == 0.0 || l.abs() >= 1e-20,
            "{label}: denormal L={l} at frame {i}"
        );
        assert!(
            r == 0.0 || r.abs() >= 1e-20,
            "{label}: denormal R={r} at frame {i}"
        );
    }
}

pub fn rapid_cc1_drag(engine: &mut Engine, steps: usize) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(steps * 64);
    for i in 0..steps {
        let val = ((i * 127) / (steps.saturating_sub(1).max(1))) as u8;
        let mut blk = [[0.0f32; 2]; 64];
        engine.process(&mut blk, &[timed_cc(1, val)]);
        out.extend_from_slice(&blk);
    }
    out
}

pub fn assert_smooth_cc1_drag(engine: &mut Engine, steps: usize, label: &str) {
    let drag = rapid_cc1_drag(engine, steps);
    assert!(
        drag.iter().all(|f| f[0].is_finite() && f[1].is_finite()),
        "{label}: non-finite sample during rapid CC1 drag"
    );
    assert!(
        max_step(&drag) < 1.5,
        "{label}: click during rapid CC1 drag (max_step={})",
        max_step(&drag)
    );
}

pub fn dft_mag_slice(samples: &[f32], target_hz: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let w = std::f64::consts::TAU * target_hz / f64::from(RATE);
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, &s) in samples.iter().enumerate() {
        let phase = w * i as f64;
        re += f64::from(s) * phase.cos();
        im -= f64::from(s) * phase.sin();
    }
    2.0 * (re * re + im * im).sqrt() / samples.len() as f64
}

pub fn dft_mag_hann_mono(buf: &[[f32; 2]], freq_hz: f64) -> f64 {
    let n = buf.len() as f64;
    let w = std::f64::consts::TAU * freq_hz / f64::from(RATE);
    let mut re = 0.0f64;
    let mut im = 0.0f64;
    for (i, &[l, r]) in buf.iter().enumerate() {
        let win = 0.5 * (1.0 - (std::f64::consts::TAU * i as f64 / n).cos());
        let x = 0.5 * (f64::from(l) + f64::from(r)) * win;
        let ang = w * i as f64;
        re += x * ang.cos();
        im -= x * ang.sin();
    }
    (re * re + im * im).sqrt() / n
}

pub fn first_peak_index(buf: &[[f32; 2]], from: usize, thresh: f32) -> Option<usize> {
    buf.iter()
        .enumerate()
        .skip(from)
        .find(|&(_, &[l, r])| l.abs().max(r.abs()) >= thresh)
        .map(|(i, _)| i)
}

pub fn estimate_hz(samples: &[f32], rate: f64) -> f64 {
    let mut crossings = 0usize;
    for w in samples.windows(2) {
        if w[0] <= 0.0 && w[1] > 0.0 {
            crossings += 1;
        }
    }
    crossings as f64 * rate / samples.len().max(1) as f64
}

pub fn estimate_freq_hz_interp(buf: &[[f32; 2]], sample_rate: f64) -> f64 {
    let mut crossings = Vec::new();
    for i in 1..buf.len() {
        let prev = buf[i - 1][0];
        let curr = buf[i][0];
        if prev <= 0.0 && curr > 0.0 {
            let frac = f64::from(-prev) / f64::from(curr - prev);
            crossings.push((i - 1) as f64 + frac);
        }
    }
    assert!(
        crossings.len() >= 4,
        "expected >= 4 upward zero crossings, got {}",
        crossings.len()
    );
    let first = crossings[1];
    let last = *crossings.last().unwrap();
    let periods = (crossings.len() - 2) as f64;
    let avg_period_samples = (last - first) / periods;
    sample_rate / avg_period_samples
}

pub fn assert_finite_bounded(frames: &[[f32; 2]], limit: f32, label: &str) {
    let mut max_abs = 0.0f32;
    for (i, &[l, r]) in frames.iter().enumerate() {
        assert!(
            l.is_finite() && r.is_finite(),
            "{label}: non-finite sample at {i}: [{l}, {r}]"
        );
        max_abs = max_abs.max(l.abs()).max(r.abs());
    }
    assert!(
        max_abs <= limit,
        "{label}: peak {max_abs} exceeded limit {limit}"
    );
}
