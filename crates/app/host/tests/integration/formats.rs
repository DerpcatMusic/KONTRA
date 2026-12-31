//! End-to-end format loading, library browsing, drum kit swapping, and
//! Kontakt 8 host runtime tests across all supported sampler formats.
#![cfg(test)]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use crate::support;

mod instruments {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use kontra_engine::{Engine, Event, Timed};
    use kontra_format_ample::{ascf, juce_b64};
    use kontra_host::rack::{Rack, Store, StoreConfig};
    use kontra_protocol::{LoadProgress, LoadStage};

    use super::support::{
        RATE, TempDir, new_offline_rack, note_off_midi, note_on_midi, pump, pump_events, rms_mono,
        timed_off, timed_on_vel, wav_mono_i16_bytes, write_sine_wav,
    };

    const AREIA_REL: &str = "Areia 1.2.0 [Audio Imperia]/Instruments/01 Core Technique Patches/01 Areia - 16 Violins - Core Techniques.nki";

    fn note(key: u8, on: bool) -> Timed<Event> {
        if on {
            timed_on_vel(0, key, 0.8)
        } else {
            timed_off(key)
        }
    }

    #[test]
    fn areia_violins_sound_on_the_fresh_engine() {
        let Some(path) = std::env::var_os("KONTRA_AREIA_NKI")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("KONTRA_KONTAKT_DIR").map(|d| PathBuf::from(d).join(AREIA_REL))
            })
        else {
            return;
        };
        if !path.exists() {
            return;
        }
        let path = path.as_path();
        if !path.exists() {
            return;
        }
        let t = std::time::Instant::now();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let loaded = kontra_host::instrument::load(path, RATE, &mut store).unwrap();
        let load = t.elapsed();
        eprintln!(
            "{}: {} active zones, {} saved zones in ZoneTable ({} bytes = {:.2} MiB, {} loops, {} custom names, {} user zones), {} scripts, loaded in {load:?}",
            loaded.name,
            loaded.plan.zones.len(),
            loaded.plan.zone_table.len(),
            loaded.plan.zone_table.heap_bytes(),
            loaded.plan.zone_table.heap_bytes() as f64 / (1024.0 * 1024.0),
            loaded.plan.zone_table.loops.len(),
            loaded.plan.zone_table.custom_names.len(),
            loaded.plan.user_zones.len(),
            loaded.plan.scripts.len(),
        );
        assert!(
            loaded.plan.user_zones.is_empty(),
            "saved-only instrument allocates 0 user zones"
        );
        assert!(
            loaded.plan.zone_table.heap_bytes() < 4_000_000,
            "Areia ZoneTable metadata exceeded 4 MB: {} bytes",
            loaded.plan.zone_table.heap_bytes()
        );
        for d in &loaded.diagnostics {
            eprintln!("  {:?} {}: {}", d.impact, d.feature, d.detail);
        }
        let mut e = Engine::new(Arc::new(loaded.plan), store.client(), RATE);
        let mut peak = 0f32;
        let mut out = vec![[0.0; 2]; 512];
        e.process(&mut out, &[note(60, true)]);
        for _ in 0..(RATE as usize / 512) {
            e.process(&mut out, &[]);
            peak = out
                .iter()
                .fold(peak, |p, f| p.max(f[0].abs()).max(f[1].abs()));
        }
        e.process(&mut out, &[note(60, false)]);
        eprintln!(
            "peak {peak}, stats {:?}, faults {:?}",
            e.stats(),
            e.script_faults()
        );
        assert!(peak > 1e-3, "a held C4 sounds");
    }

    #[test]
    fn a_dspreset_loads_and_sounds() {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("dspreset_e2e");
        std::fs::create_dir_all(&dir).unwrap();
        write_sine_wav(
            &dir.join("tone.wav"),
            440.0,
            20_000.0 / 32_767.0,
            (24_000u32) as usize,
            &[],
        );
        let preset = dir.join("Tone.dspreset");
        std::fs::write(
            &preset,
            r#"<DecentSampler><groups><group attack="0.001" release="0.05">
  <sample path="tone.wav" rootNote="A4" loNote="0" hiNote="127"/>
</group></groups></DecentSampler>"#,
        )
        .unwrap();

        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let loaded = kontra_host::instrument::load(&preset, RATE, &mut store).unwrap();
        assert_eq!(loaded.name, "Tone");
        let mut e = Engine::new(Arc::new(loaded.plan), store.client(), RATE);
        let mut out = vec![[0.0; 2]; 512];
        let mut peak = 0f32;
        e.process(&mut out, &[note(69, true)]);
        for _ in 0..8 {
            e.process(&mut out, &[]);
            peak = out
                .iter()
                .fold(peak, |p, f| p.max(f[0].abs()).max(f[1].abs()));
        }
        assert!(peak > 1e-3, "a held A4 sounds, peak {peak}");
    }

    #[test]
    fn a_native_kontra_instrument_loads_and_sounds() {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_native_e2e");
        std::fs::create_dir_all(&dir).unwrap();
        write_sine_wav(
            &dir.join("tone.wav"),
            440.0,
            20_000.0 / 32_767.0,
            (24_000u32) as usize,
            &[],
        );
        let preset = dir.join("NativeTone.kontra");
        std::fs::write(
            &preset,
            r#"version = 1
name = "Native Tone"
[[groups]]
name = "Main"
[groups.envelope]
attack = 0.001
release = 0.05
[[groups.zones]]
sample = "tone.wav"
keys = [0, 127]
root = 69
"#,
        )
        .unwrap();

        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let loaded = kontra_host::instrument::load(&preset, RATE, &mut store).unwrap();
        assert_eq!(loaded.name, "Native Tone");
        assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
        let mut e = Engine::new(Arc::new(loaded.plan), store.client(), RATE);
        let mut out = vec![[0.0; 2]; 512];
        let mut peak = 0f32;
        e.process(&mut out, &[note(69, true)]);
        for _ in 0..8 {
            e.process(&mut out, &[]);
            peak = out
                .iter()
                .fold(peak, |p, f| p.max(f[0].abs()).max(f[1].abs()));
        }
        assert!(peak > 1e-3, "a held A4 sounds, peak {peak}");
    }

    fn write_sf2_bank(path: &Path, multi: bool) {
        fn chunk(id: &[u8], body: &[u8]) -> Vec<u8> {
            let mut out = id.to_vec();
            out.extend((body.len() as u32).to_le_bytes());
            out.extend(body);
            out
        }
        fn list(kind: &[u8], chunks: &[Vec<u8>]) -> Vec<u8> {
            chunk(b"LIST", &[kind.to_vec(), chunks.concat()].concat())
        }
        fn name(s: &str) -> Vec<u8> {
            let mut b = s.as_bytes().to_vec();
            b.resize(20, 0);
            b
        }
        fn words(ws: &[u16]) -> Vec<u8> {
            ws.iter().flat_map(|w| w.to_le_bytes()).collect()
        }
        const FRAMES: u32 = 4_800;
        let mut smpl: Vec<u8> = (0..FRAMES)
            .flat_map(|i| {
                let s = (std::f32::consts::TAU * 480.0 * i as f32 / RATE as f32).sin();
                ((s * 16_384.0) as i16).to_le_bytes()
            })
            .collect();
        smpl.resize(smpl.len() + 2 * 46, 0);
        let header = |n: &str, start: u32, end: u32, loop_: (u32, u32), rate: u32, kind: u16| {
            let mut h = name(n);
            for v in [start, end, loop_.0, loop_.1, rate] {
                h.extend(v.to_le_bytes());
            }
            h.extend([69, 0, 0, 0]);
            h.extend(kind.to_le_bytes());
            h
        };
        let (phdr, pbag, pgen, bank_name): (Vec<u8>, Vec<u16>, Vec<u16>, &[u8]) = if multi {
            (
                [
                    [name("Base"), words(&[0, 0, 0]), vec![0; 12]].concat(),
                    [name("OctaveUp"), words(&[1, 0, 1]), vec![0; 12]].concat(),
                    [name("EOP"), words(&[0, 0, 2]), vec![0; 12]].concat(),
                ]
                .concat(),
                vec![0, 0, 1, 0, 3, 0],
                vec![41, 0, 51, 12, 41, 0, 0, 0],
                b"Multi\0",
            )
        } else {
            (
                [
                    [name("Sine"), words(&[0, 0, 0]), vec![0; 12]].concat(),
                    [name("EOP"), words(&[0, 0, 1]), vec![0; 12]].concat(),
                ]
                .concat(),
                vec![0, 0, 1, 0],
                vec![41, 0, 0, 0],
                b"Test\0\0",
            )
        };
        let pdta = list(
            b"pdta",
            &[
                chunk(b"phdr", &phdr),
                chunk(b"pbag", &words(&pbag)),
                chunk(b"pmod", &[0; 10]),
                chunk(b"pgen", &words(&pgen)),
                chunk(
                    b"inst",
                    &[name("Sine"), words(&[0]), name("EOI"), words(&[1])].concat(),
                ),
                chunk(b"ibag", &words(&[0, 0, 2, 0])),
                chunk(b"imod", &[0; 10]),
                chunk(b"igen", &words(&[54, 1, 53, 0, 0, 0])),
                chunk(
                    b"shdr",
                    &[
                        header("sine", 0, FRAMES, (100, 4_700), RATE, 1),
                        header("EOS", 0, 0, (0, 0), 0, 0),
                    ]
                    .concat(),
                ),
            ],
        );
        let body = [
            b"sfbk".to_vec(),
            list(
                b"INFO",
                &[chunk(b"ifil", &words(&[2, 1])), chunk(b"INAM", bank_name)],
            ),
            list(b"sdta", &[chunk(b"smpl", &smpl)]),
            pdta,
        ]
        .concat();
        std::fs::write(path, chunk(b"RIFF", &body)).unwrap();
    }

    /// SoundFont banks (single-preset default load and virtual slot path `Bank.sf2/000:001 OctaveUp.sf2p`)
    /// load the requested preset and sound at expected pitch and amplitude.
    #[test]
    fn sf2_presets_and_slot_paths_load_at_expected_pitch() {
        let cases = [
            (
                "Sine.sf2",
                false,
                None,
                None,
                470.0..490.0,
                Some(0.30..0.34),
            ),
            (
                "Multi.sf2",
                true,
                Some(("000:001 OctaveUp.sf2p", 0u16, 1u16)),
                Some("OctaveUp"),
                940.0..980.0,
                None,
            ),
        ];
        let dir = TempDir::new("sf2_e2e");
        for (file, multi, slot, want_name, hz_range, peak_range) in cases {
            let bank = dir.join(file);
            write_sf2_bank(&bank, multi);
            if !multi {
                crate::support::script_transform::check_script_transform(&bank, 60, 12);
            }
            let load_path = if let Some((sub, b, p)) = slot {
                let sp = bank.join(sub);
                assert_eq!(
                    kontra_host::instrument::sf2_slot(&sp),
                    Some((bank.as_path(), b, p))
                );
                sp
            } else {
                bank.clone()
            };
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let loaded = kontra_host::instrument::load(&load_path, RATE, &mut store).unwrap();
            if let Some(n) = want_name {
                assert_eq!(loaded.name, n);
            }
            let mut e = Engine::new(Arc::new(loaded.plan), store.client(), RATE);
            let mut out = vec![[0.0; 2]; 512];
            e.process(&mut out, &[note(69, true)]);
            let mut held = vec![];
            for block in 0..(RATE as usize / 512) {
                e.process(&mut out, &[]);
                if block >= 20 {
                    held.extend(out.iter().map(|f| f[0]));
                }
            }
            let peak = held.iter().fold(0f32, |p, s| p.max(s.abs()));
            let rises = held
                .windows(2)
                .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
                .count();
            let hz = rises as f32 * RATE as f32 / held.len() as f32;
            assert!(
                hz_range.contains(&hz),
                "{file}: expected {hz_range:?} Hz, got {hz} Hz"
            );
            if let Some(pr) = peak_range {
                assert!(
                    pr.contains(&peak),
                    "{file}: expected peak {pr:?}, got {peak}"
                );
            }
        }
    }

    #[test]
    fn sfz_builtin_saw_oscillator_loads_and_sounds_at_concert_pitch() {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("sfz_osc_e2e");
        std::fs::create_dir_all(&dir).unwrap();
        let sfz = dir.join("SawSynth.sfz");
        std::fs::write(
            &sfz,
            "<region> sample=*saw ampeg_attack=0.001 ampeg_release=0.05\n",
        )
        .unwrap();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let loaded = kontra_host::instrument::load(&sfz, RATE, &mut store).unwrap();
        assert!(
            loaded.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            loaded.diagnostics
        );
        let mut e = Engine::new(Arc::new(loaded.plan), store.client(), RATE);
        let mut out = vec![[0.0; 2]; 512];
        e.process(&mut out, &[note(69, true)]);
        let mut held = Vec::new();
        for block in 0..16 {
            e.process(&mut out, &[]);
            if block >= 2 {
                held.extend(out.iter().map(|f| f[0]));
            }
        }
        let peak = held.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            peak > 0.2,
            "saw oscillator should sound loudly, peak {peak}"
        );
        let rises = held
            .windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count();
        let hz = rises as f32 * RATE as f32 / held.len() as f32;
        assert!(
            (430.0..450.0).contains(&hz),
            "MIDI 69 should sound at ~440 Hz, got {hz} Hz"
        );
    }

    #[test]
    fn native_kontra_oscillator_and_multi_stem_audio_graph_render() {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_phase3_e2e");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("SplitSynth.kontra");
        let toml = r#"
version = 1
name = "SplitSynth"
voices = 8

[[graph.effects]]
kind = "gain"
gain = 0.5

[[graph.effects]]
kind = "gain"
gain = 0.5

[[graph.nodes]]
kind = "group_input"
group = 0

[[graph.nodes]]
kind = "split"
pre_amp = [0]
post_amp = [1]
amp_gain = 0.5
amp_pan = 0.0

[[graph.nodes]]
kind = "output"
bus_index = 0

[[graph.nodes]]
kind = "output"
bus_index = 1

[[graph.edges]]
from = 0
to = 1
gain = 1.0
post_fader = true

[[graph.edges]]
from = 1
to = 2
gain = 1.0
post_fader = true

[[graph.edges]]
from = 1
to = 3
gain = 1.0
post_fader = false

[[groups]]
name = "SineLead"

[groups.generator]
kind = "oscillator"
wave = "sine"

[groups.envelope]
attack = 0.0
sustain = 1.0
release = 0.05

[[groups.zones]]
keys = [0, 127]
velocities = [1, 127]
"#;
        std::fs::write(&path, toml).unwrap();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let loaded = kontra_host::instrument::load(&path, RATE, &mut store).unwrap();
        assert!(
            loaded.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            loaded.diagnostics
        );
        let mut e = Engine::new(Arc::new(loaded.plan), store.client(), RATE);
        let mut main_out = vec![[0.0; 2]; 512];
        let mut aux_out = vec![[0.0; 2]; 512];
        let mut outs: [&mut [[f32; 2]]; 2] = [&mut main_out, &mut aux_out];
        e.process_multi(&mut outs, &[note(69, true)]);
        for _ in 0..8 {
            let mut outs: [&mut [[f32; 2]]; 2] = [&mut main_out, &mut aux_out];
            e.process_multi(&mut outs, &[]);
        }
        let main_peak = main_out.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        let aux_peak = aux_out.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        assert!(
            main_peak > 0.05 && aux_peak > 0.2,
            "main {main_peak} aux {aux_peak}"
        );
        // Main passes pre (0.5) * amp (0.5) * post (0.5) = 0.125; Aux taps pre-fader after pre (0.5).
        // Expected aux / main ratio is 4.0.
        let ratio = aux_peak / main_peak;
        assert!(
            (ratio - 4.0).abs() < 0.05,
            "expected aux/main ratio ~4.0, got {ratio} (aux={aux_peak}, main={main_peak})"
        );
    }

    #[test]
    fn native_kontra_granular_cloud_and_sidechain_ducking_render() {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_granular_sidechain_e2e");
        std::fs::create_dir_all(&dir).unwrap();
        write_sine_wav(
            &dir.join("pad.wav"),
            440.0,
            20_000.0 / 32_767.0,
            (RATE / 2) as usize,
            &[],
        );
        let path = dir.join("GranularDuck.kontra");
        let toml = r#"
version = 1
name = "GranularDuck"
voices = 16

[[graph.effects]]
kind = "compressor"
threshold_db = -24.0
ratio = 10.0
attack_ms = 0.5
release_ms = 50.0

[[graph.nodes]]
kind = "group_input"
group = 0

[[graph.nodes]]
kind = "group_input"
group = 1

[[graph.nodes]]
kind = "rack"
effects = [0]

[[graph.nodes]]
kind = "output"
bus_index = 0

[[graph.edges]]
from = 0
to = 2
gain = 1.0
post_fader = true

[[graph.edges]]
from = 1
to = 2
gain = 1.0
post_fader = true
sidechain = true

[[graph.edges]]
from = 2
to = 3
gain = 1.0
post_fader = true

[[groups]]
name = "Cloud"

[groups.generator]
kind = "granular"
sample = "pad.wav"
grain_ms = 40.0
density = 30.0
position = 0.25
spread = 0.7

[[groups.zones]]
sample = "pad.wav"
keys = [60, 60]
velocities = [1, 127]

[[groups]]
name = "Key"

[groups.generator]
kind = "oscillator"
wave = "saw"

[[groups.zones]]
keys = [62, 62]
velocities = [1, 127]
"#;
        std::fs::write(&path, toml).unwrap();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let loaded = kontra_host::instrument::load(&path, RATE, &mut store).unwrap();
        assert!(
            loaded.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            loaded.diagnostics
        );

        let mut e = Engine::new(Arc::new(loaded.plan), store.client(), RATE);
        let mut main_out = vec![[0.0; 2]; 512];
        {
            let mut outs: [&mut [[f32; 2]]; 1] = [&mut main_out];
            e.process_multi(&mut outs, &[note(60, true)]);
        }
        for _ in 0..4 {
            let mut outs: [&mut [[f32; 2]]; 1] = [&mut main_out];
            e.process_multi(&mut outs, &[]);
        }
        let unducked = main_out.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        assert!(unducked > 0.1, "granular cloud must sound: {unducked}");

        // Trigger key group (MIDI 62) into sidechain detector -> program ducks cleanly.
        {
            let mut outs: [&mut [[f32; 2]]; 1] = [&mut main_out];
            e.process_multi(&mut outs, &[note(62, true)]);
        }
        for _ in 0..4 {
            let mut outs: [&mut [[f32; 2]]; 1] = [&mut main_out];
            e.process_multi(&mut outs, &[]);
        }
        let ducked = main_out.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        assert!(
            ducked < unducked * 0.4,
            "sidechain key must duck granular pad: unducked={unducked}, ducked={ducked}"
        );
    }

    #[test]
    fn sfz_loads_a_sample_and_reports_its_preloaded_bytes() {
        let root = TempDir::new("sfz-load");
        let frames = 4096usize;
        let bytes = (frames * 2) as u64;
        let wav = wav_mono_i16_bytes(RATE, &vec![0i16; frames], &[]);
        std::fs::write(root.join("tone.wav"), &wav).unwrap();
        let sfz = root.join("instrument.sfz");
        std::fs::write(
            &sfz,
            "<region> sample=tone.wav
",
        )
        .unwrap();

        let progress = Arc::new(LoadProgress::default());
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        store.set_progress(Arc::new(kontra_host::ProtocolProgress(Arc::clone(
            &progress,
        ))));
        let (mut rack, _audio) = Rack::new(RATE, store, 512);
        rack.load(0, &sfz).unwrap();

        let part = rack.parts()[0].as_ref().unwrap();
        assert_eq!(part.name, "instrument");
        assert_eq!(part.plan.as_ref().unwrap().zones.len(), 1);
        let snapshot = progress.snapshot();
        assert_eq!(snapshot.stage, LoadStage::Interface);
        assert_eq!(snapshot.bytes, bytes);
    }

    #[test]
    fn uvi_loads_use_the_same_progress_path() {
        let Some(path) = std::env::var_os("KONTRA_UVI_TEST_PRESET").map(PathBuf::from) else {
            return;
        };
        if !path.ancestors().any(Path::is_file) {
            return;
        }
        let progress = Arc::new(LoadProgress::default());
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        store.set_progress(Arc::new(kontra_host::ProtocolProgress(Arc::clone(
            &progress,
        ))));
        let (mut rack, _audio) = Rack::new(RATE, store, 512);
        rack.load(0, &path).unwrap();
        let snapshot = progress.snapshot();
        assert_eq!(snapshot.stage, LoadStage::Interface);
        assert!(snapshot.bytes > 0, "the program preloads its samples");
    }

    /// Item 5b: Multi-format real-`Rack` `L2` behavioral proofs for Hydrogen
    /// (`drumkit.xml`) and Ample Guitar (`.acpf` + `DBConfig.cf` + `.ascf`) so all
    /// 9 built-in sampler formats have end-to-end real-Engine audio proofs.
    #[test]
    fn w3_hydrogen_and_ample_formats_load_and_render_audio_in_real_rack() {
        // 1. Hydrogen loose `drumkit.xml` loaded and rendered in real `Rack`
        let h2_dir = TempDir::new("hydrogen_rack");
        write_sine_wav(&h2_dir.join("kick.wav"), 110.0, 0.8, 24_000, &[]);
        let drumkit_xml = h2_dir.join("drumkit.xml");
        std::fs::write(
            &drumkit_xml,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<drumkit_info xmlns="http://www.hydrogen-music.org/drumkit">
  <name>W3HydrogenKit</name>
  <instrumentList>
    <instrument>
      <id>0</id>
      <name>Kick</name>
      <volume>1.0</volume>
      <isMuted>false</isMuted>
      <midiOutNote>36</midiOutNote>
      <layer>
        <filename>kick.wav</filename>
        <min>0.0</min>
        <max>1.0</max>
        <gain>1.0</gain>
        <pitch>0.0</pitch>
      </layer>
    </instrument>
  </instrumentList>
</drumkit_info>"#,
        )
        .expect("write drumkit.xml");

        let (mut rack, mut audio) = new_offline_rack();
        rack.load(0, &drumkit_xml).expect("load hydrogen drumkit");
        let _ = pump(&mut rack, &mut audio, 2);
        let h2_frames = pump_events(&mut rack, &mut audio, &[(0, note_on_midi(0, 36, 115))], 6);
        let h2_rms = rms_mono(&h2_frames);
        assert!(
            h2_rms > 0.05,
            "Hydrogen drumkit.xml GM kick note 36 must render audible audio in Rack: {h2_rms}"
        );
        let _ = pump_events(&mut rack, &mut audio, &[(0, note_off_midi(-1, 36))], 4);

        // 2. Ample Guitar `.acpf` + JUCE-base64 `DBConfig.cf` + 24-bit `.ascf` in real `Rack`
        let ample_dir = TempDir::new("ample_rack");
        let n_frames = 4096u32;
        let mut ascf_bytes = Vec::with_capacity(32 + (n_frames as usize) * 6);
        ascf_bytes.extend_from_slice(ascf::MAGIC);
        ascf_bytes.extend_from_slice(ascf::SIGNATURE);
        ascf_bytes.push(2); // stereo
        ascf_bytes.push(3); // 24-bit
        ascf_bytes.extend_from_slice(&n_frames.to_le_bytes());
        ascf_bytes.extend_from_slice(&0u32.to_le_bytes());
        ascf_bytes.extend_from_slice(ascf::TAG_BOOM);
        for i in 0..n_frames {
            let s = (std::f64::consts::TAU * 220.0 * f64::from(i)
                / f64::from(ascf::SAMPLE_RATE_HZ))
            .sin()
                * 0.7;
            let q = (s * 8_388_607.0).round() as i32;
            let le = q.to_le_bytes();
            ascf_bytes.extend_from_slice(&le[..3]);
            ascf_bytes.extend_from_slice(&le[..3]);
        }
        std::fs::write(ample_dir.join("AG_Sus1.ascf"), &ascf_bytes).expect("write ascf");

        let db_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<DBConfigs DBName="AGMCm">
  <SampleConfigs>
    <sample SampleID="1" GroupName="Sus1" CompactFileName="AG_Sus1.ascf" Offset="0" RootNote="64" NoteRangeLeft="40" NoteRangeRight="88" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="4096" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="0" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
  </SampleConfigs>
  <GroupConfigs><group GroupID="0" Name="Sus1" Attack="0" Decay="0" Sustain="1" Release="0.05"/></GroupConfigs>
  <CycleConfigs/>
  <CompactConfigs CompactFileName1="AG_Sus1.ascf"/>
</DBConfigs>"#;
        std::fs::write(
            ample_dir.join("AGMCm_DBConfig.cf"),
            juce_b64::encode(db_xml.as_bytes()),
        )
        .expect("write DBConfig");

        let acpf_path = ample_dir.join("lead.acpf");
        std::fs::write(
            &acpf_path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<AmplePreset Name="Lead" Library="AGMCm">
  <Param id="M-Capo" value="0"/>
</AmplePreset>"#,
        )
        .expect("write acpf");

        crate::support::script_transform::check_script_transform(&acpf_path, 60, 12);
        rack.load(0, &acpf_path).expect("load ample acpf");
        let _ = pump(&mut rack, &mut audio, 2);
        let ample_frames = pump_events(&mut rack, &mut audio, &[(0, note_on_midi(0, 64, 110))], 6);
        let ample_rms = rms_mono(&ample_frames);
        assert!(
            ample_rms > 0.05,
            "Ample .acpf + .ascf note 64 must render audible audio in Rack: {ample_rms}"
        );
    }
}

mod toontrack_kit {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::Instant;

    use kontra_engine::ir::{ParamAddr, Scope};
    use kontra_format_toontrack::bank::fixture::{TakeBytes, bank, ttpw};
    use kontra_host::rack::{Rack, Store, StoreConfig};
    use kontra_host::state::Saved;
    use kontra_ui_model as ui;

    // Serialize tests in this binary so process-global `kontra_stream::pinned_bytes_read()`
    // deltas measure one test at a time cleanly.
    static IO_METER_LOCK: Mutex<()> = Mutex::new(());

    fn tiny_png(w: u32, h: u32) -> Vec<u8> {
        // Minimal uncompressed valid RGBA PNG built directly (no extra dev-dep needed).
        fn crc32(bytes: &[u8]) -> u32 {
            let mut c = 0xffff_ffffu32;
            for &b in bytes {
                c ^= u32::from(b);
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        (c >> 1) ^ 0xedb8_8320
                    } else {
                        c >> 1
                    };
                }
            }
            !c
        }
        fn chunk(tag: &[u8; 4], data: &[u8], out: &mut Vec<u8>) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(tag);
            out.extend_from_slice(data);
            let crc = crc32(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        }
        fn adler32(data: &[u8]) -> u32 {
            let (mut a, mut b) = (1u32, 0u32);
            for &x in data {
                a = (a + u32::from(x)) % 65521;
                b = (b + a) % 65521;
            }
            (b << 16) | a
        }
        // Each scanline is a filter-none byte followed by `w` opaque pixels.
        let scanline: Vec<u8> = std::iter::once(0)
            .chain([180, 140, 90, 255].repeat(w as usize))
            .collect();
        let raw = scanline.repeat(h as usize);
        let mut zlib = vec![0x78, 0x01, 0x01];
        let len = raw.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(&raw);
        zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
        chunk(b"IHDR", &ihdr, &mut out);
        chunk(b"IDAT", &zlib, &mut out);
        chunk(b"IEND", &[], &mut out);
        out
    }

    fn write_synthetic_sdx(root: &Path) -> PathBuf {
        write_sdx_at_level(root, 1)
    }

    fn write_sdx_at_level(root: &Path, level: i32) -> PathBuf {
        let lib = root.join("SL-SwapTest");
        std::fs::create_dir_all(lib.join("Sounds")).unwrap();
        std::fs::create_dir_all(lib.join("SampleProjs")).unwrap();
        std::fs::create_dir_all(lib.join("GraphicsV3/Kick")).unwrap();
        std::fs::create_dir_all(lib.join("GraphicsV3/Snare")).unwrap();

        std::fs::write(lib.join("Name"), "\"Swap Test\" SL-SWAPTEST\n").unwrap();
        std::fs::write(
            lib.join("uberconf"),
            r#"
sticks {
    Drumsticks DS
}
kicktools {
    Felt FK
}
padconfigs {
    SDX GM-padconf
}
positions {
    Kick 01 {
        kicktool
        close Kick
        22K KD01 "22x18 Kick"
        pads {
            kickR FH_R Hit
        }
    }
    Snare 01 {
        close Snare
        S1 SD01 "Black Beauty"
        S2 SD02 "Rogers Wood"
        pads {
            snareR FH_R Center
        }
    }
}
"#,
        )
        .unwrap();
        std::fs::write(
            lib.join("micconf"),
            "mic {\nname Kick\nvolume 1\npan 0.5\n}\nmic {\nname Snare\nvolume 1\npan 0.5\n}\n",
        )
        .unwrap();
        std::fs::write(
        lib.join("GM-padconf"),
        "mastervolume 0.5\ndefaultpad {\nmaxpoly 4\nvelvol\n}\nalias kickR 36\nalias snareR 38\n",
    )
    .unwrap();
        std::fs::write(
            lib.join("instrumentgroups"),
            "name \"Kick\" {\nmainkey 36\nnote 36\n}\nname \"Snare\" {\nmainkey 38\nnote 38\n}\n",
        )
        .unwrap();

        // Three hits in soundb1.obw: Kick (KD01), Snare 1 (SD01), Snare 2 (SD02) with distinct waveforms/offsets.
        let mut stats = String::from("\"Kick\" \"Snare\" \"_intensity\" \"_pack0\" \"_loop\"\n");
        let mut groups = Vec::new();
        for (hit, mic, frames, seed) in [
            ("KD01_01_FK_FH_R", 0u8, 2048u32, 10i32),
            ("SD01_01_DS_FH_R", 1u8, 128u32, 50i32),
            ("SD02_01_DS_FH_R", 1u8, 256u32, 120i32),
        ] {
            stats.push_str(&format!("\"{hit}_A\"\n1 0.5 {frames} 0 0 0 0 0\n"));
            let takes = vec![TakeBytes {
                layer: b'A',
                rr: 1,
                riff: ttpw(1, frames, seed * level),
            }];
            groups.push((hit, vec![(mic, takes)]));
        }
        std::fs::write(lib.join("Sounds/soundstats"), stats).unwrap();
        std::fs::write(
            lib.join("Sounds/soundb1.obw"),
            bank(&["Kick", "Snare"], &groups, 0, 8),
        )
        .unwrap();

        // GraphicsV3 KitLayout + PNGs.
        std::fs::write(lib.join("GraphicsV3/Background.png"), tiny_png(1200, 800)).unwrap();
        std::fs::write(lib.join("GraphicsV3/Kick/Kick1_C.png"), tiny_png(80, 60)).unwrap();
        std::fs::write(lib.join("GraphicsV3/Snare/Snare1.png"), tiny_png(64, 48)).unwrap();
        std::fs::write(lib.join("GraphicsV3/Snare/Snare2.png"), tiny_png(64, 48)).unwrap();
        std::fs::write(
            lib.join("GraphicsV3/KitLayout"),
            r#"
Position "Kick" 0 {
    Type Kick
    Coords 0 -40
    Angle 2
    BackgroundZ 50
    StandZ -1
    Drum 22K 0 {
        Background "Kick1"
        EdgeDetection 220 8
        Art kickR { GenerateHilite 1 Velocity 1 }
    }
}
Position "Snare" 1 {
    Type Snare
    Coords -80 20
    Angle 3
    BackgroundZ 150
    StandZ -1
    Drum S1 0 {
        Background "Snare1"
        EdgeDetection 240 10
        Art snareR { GenerateHilite 1 Velocity 1 }
    }
    Drum S2 1 {
        Background "Snare2"
        EdgeDetection 240 10
        Art snareR { GenerateHilite 1 Velocity 1 }
    }
}
"#,
        )
        .unwrap();

        let preset = lib.join("SampleProjs/SwapKit.s20");
        std::fs::write(
            &preset,
            "#V 2.0\nversion 3\nHQ {\nsoundlib \"SL-SWAPTEST\"\nmastervol 0.6\n}\n\
         drums {\nsticks \"Drumsticks\"\nkicktool \"Felt\"\n\"Kick\" \"22K\"\n\"Snare\" \"S1\"\n}\n\
         mixer {\nKick {\nvolume 1\npan 0.5\n}\nSnare {\nvolume 1\npan 0.5\n}\n}\n",
        )
        .unwrap();
        preset
    }

    fn zone_lengths_for_key(rack: &Rack, part: usize, key: u8) -> BTreeSet<u64> {
        let p = rack.parts()[part].as_ref().unwrap();
        let plan = p.plan.as_deref().unwrap();
        plan.zones
            .iter()
            .filter(|z| z.keys.contains(&key))
            .map(|z| z.region.end)
            .collect()
    }

    #[test]
    fn cross_format_script_edit_on_drum_preset() {
        let _guard = IO_METER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = crate::support::TempDir::new("script-drum");
        // 20-bit source. Use clearly audible peaks for both kit pieces.
        let preset = write_sdx_at_level(&root.join("kit"), 4000);
        crate::support::script_transform::check_script_transform(&preset, 36, 2);
    }

    #[test]
    fn drum_swap_retranslates_only_swapped_position_keeps_mixer_edits_and_refreshes_kit_view() {
        let _guard = IO_METER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("kontra-swap-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let preset = write_synthetic_sdx(&root);

        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(48_000, store, 512);
        let read0 = kontra_stream::pinned_bytes_read();
        rack.load(0, &preset).expect("synthetic SDX loads");
        let load_bytes = kontra_stream::pinned_bytes_read().saturating_sub(read0);
        assert!(load_bytes > 0, "initial load must pin Kick + S1 pages");

        // 1. Kit view attached automatically with Note triggers and Rebuild menus.
        {
            let p = rack.parts()[0].as_ref().unwrap();
            let tree = p.view.as_ref().expect("Toontrack kit view attached").tree();
            assert_eq!(tree.source, ui::Source::Kit);
            let snare = tree
                .widgets
                .iter()
                .find(|w| w.name == "drum_Snare")
                .unwrap();
            assert_eq!(
                snare.binding,
                ui::Binding::Note {
                    key: 38,
                    velocity: ui::VelocityFrom::Center,
                }
            );
            assert!(snare.tooltip.contains("Black Beauty"));
            let swap = tree
                .widgets
                .iter()
                .find(|w| w.name == "swap_Snare")
                .unwrap();
            assert_eq!(
                swap.binding,
                ui::Binding::Rebuild {
                    option: "drum.Snare".into(),
                    value: "S1".into(),
                }
            );
        }

        let kick_before = zone_lengths_for_key(&rack, 0, 36);
        let snare_before = zone_lengths_for_key(&rack, 0, 38);
        assert_eq!(kick_before, BTreeSet::from([2048]));
        assert_eq!(snare_before, BTreeSet::from([128]));

        // 2. Edit mixer on the Snare bus (bus 1: volume -> 0.25 linear, pan -> -0.5, muted = true).
        let snare_bus = {
            let p = rack.parts()[0].as_ref().unwrap();
            p.mixer
                .model()
                .strips
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case("Snare"))
                .and_then(|s| s.bus)
                .expect("Snare bus exists")
        };
        rack.set_param(0, Scope::Bus(snare_bus), ParamAddr::Volume, 0.25);
        rack.set_param(0, Scope::Bus(snare_bus), ParamAddr::Pan, -0.5);
        rack.set_bus_mute(0, snare_bus, true);

        // 3. Swap Snare from S1 -> S2 via Binding::Rebuild path.
        let read1 = kontra_stream::pinned_bytes_read();
        rack.rebuild_option(0, "drum.Snare".into(), "S2".into())
            .expect("drum swap succeeds");
        let swap_bytes = kontra_stream::pinned_bytes_read().saturating_sub(read1);

        let kick_after = zone_lengths_for_key(&rack, 0, 36);
        let snare_after = zone_lengths_for_key(&rack, 0, 38);
        assert_eq!(
            kick_after, kick_before,
            "unchanged Kick zones stay identical"
        );
        assert_eq!(
            snare_after,
            BTreeSet::from([256]),
            "swapped Snare must load S2's 256-frame sample"
        );
        assert!(
            swap_bytes > 0 && swap_bytes < load_bytes / 2,
            "swap must only read S2 ({swap_bytes} B) and keep Kick resident (initial load was {load_bytes} B)"
        );

        // Rebuilding with the same option must reuse 100% of resident pages (0 bytes read).
        let read2 = kontra_stream::pinned_bytes_read();
        rack.rebuild_option(0, "drum.Snare".into(), "S2".into())
            .expect("no-op rebuild succeeds");
        let noop_bytes = kontra_stream::pinned_bytes_read().saturating_sub(read2);
        assert_eq!(
            noop_bytes, 0,
            "rebuilding an unchanged kit must read 0 pinned bytes from disk"
        );

        // 4. Verify mixer edits survived the swap!
        let p = rack.parts()[0].as_ref().unwrap();
        let strip = p
            .mixer
            .model()
            .strips
            .iter()
            .find(|s| s.bus == Some(snare_bus))
            .expect("Snare bus still exists");
        let expected_db = 20.0 * 0.25_f32.log10();
        assert!(
            (strip.volume_db - expected_db).abs() < 0.05,
            "bus volume edit must survive swap (got {} dB, want {expected_db} dB)",
            strip.volume_db
        );
        assert!(
            (strip.pan - -0.5).abs() < 1e-3,
            "bus pan edit must survive swap"
        );
        assert!(strip.mute, "bus mute edit must survive swap");

        // 5. Verify kit view refreshed to S2 ("Rogers Wood").
        let tree = p.view.as_ref().unwrap().tree();
        let snare_w = tree
            .widgets
            .iter()
            .find(|w| w.name == "drum_Snare")
            .unwrap();
        assert!(
            snare_w.tooltip.contains("Rogers Wood"),
            "got {}",
            snare_w.tooltip
        );
        let swap_w = tree
            .widgets
            .iter()
            .find(|w| w.name == "swap_Snare")
            .unwrap();
        assert_eq!(
            swap_w.binding,
            ui::Binding::Rebuild {
                option: "drum.Snare".into(),
                value: "S2".into(),
            }
        );

        // 6. Verify SavedPart serializes load_overrides cleanly.
        let saved = rack.save();
        let rt = Saved::parse(&saved.write()).unwrap();
        assert_eq!(
            rt.parts[0]
                .load_overrides
                .get("drum.Snare")
                .map(String::as_str),
            Some("S2")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A user preset keeps the kit's drum swaps, as a project's part does: the
    /// file carries them, and loading it into a part that plays the other piece
    /// loads the saved one (it does not recall over the part's kit). A swap
    /// keeps the bus list, so mixer edits keyed by bus index stay on their bus.
    #[test]
    fn a_user_preset_keeps_drum_swaps() {
        let _guard = IO_METER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("kontra-swap-preset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let kit = write_synthetic_sdx(&root);
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(48_000, store, 512);
        rack.load(0, &kit).unwrap();
        let buses = |rack: &Rack| {
            let p = rack.parts()[0].as_ref().unwrap();
            let plan = p.plan.as_deref().unwrap();
            plan.buses
                .iter()
                .map(|b| b.name.clone())
                .collect::<Vec<_>>()
        };
        let first = zone_lengths_for_key(&rack, 0, 38);
        let before = buses(&rack);
        rack.rebuild_option(0, "drum.Snare".into(), "S2".into())
            .unwrap();
        let swapped = zone_lengths_for_key(&rack, 0, 38);
        assert_ne!(first, swapped, "the swap changes the snare");
        assert_eq!(buses(&rack), before, "a drum swap keeps the bus list");
        let swaps = rack.parts()[0].as_ref().unwrap().load_overrides.clone();
        assert!(!swaps.is_empty());

        let folder = root.join("presets");
        let path = rack
            .save_preset(
                0,
                &folder,
                "Swap Test",
                "Mine",
                kontra_host::presets::Overwrite::Create,
            )
            .unwrap();
        let file = kontra_host::presets::read(&path).unwrap();
        assert_eq!(file.load_overrides, swaps, "the file carries the swaps");

        // Back to the first piece, then the preset: it loads the saved swap.
        rack.rebuild_option(0, "drum.Snare".into(), "S1".into())
            .unwrap();
        assert_eq!(zone_lengths_for_key(&rack, 0, 38), first);
        rack.load(0, &path).unwrap();
        assert_eq!(zone_lengths_for_key(&rack, 0, 38), swapped);
        let p = rack.parts()[0].as_ref().unwrap();
        assert_eq!(p.load_overrides, swaps, "the part keeps the swaps");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn real_avatar_drum_swap_timing_and_mixer_preservation() {
        let _guard = IO_METER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(preset) = kontra_format_toontrack::format::installed_library("SL-Avatar")
            .map(|dir| dir.join("SampleProjs/EZDrummer.s20"))
            .filter(|p| p.is_file())
        else {
            // silent-skip-ok: installed SL-Avatar SDX library is not in CI
            return;
        };
        let preset = preset.as_path();

        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(48_000, store, 512);
        let read0 = kontra_stream::pinned_bytes_read();
        let t0 = Instant::now();
        rack.load(0, preset).expect("EZDrummer.s20 loads");
        let load_ms = t0.elapsed().as_secs_f64() * 1e3;
        let load_bytes = kontra_stream::pinned_bytes_read().saturating_sub(read0);

        let kick_before = zone_lengths_for_key(&rack, 0, 36);
        let snare_before = zone_lengths_for_key(&rack, 0, 38);
        assert!(!kick_before.is_empty() && !snare_before.is_empty());

        // Edit mixer on Snare bus before swapping Snare.
        let snare_bus = rack.parts()[0]
            .as_ref()
            .unwrap()
            .mixer
            .model()
            .strips
            .iter()
            .find(|s| s.name.to_ascii_lowercase().contains("snare"))
            .and_then(|s| s.bus)
            .unwrap_or(1);
        rack.set_param(0, Scope::Bus(snare_bus), ParamAddr::Volume, 0.5);
        rack.set_bus_mute(0, snare_bus, true);

        // Swap Snare from 14ROG -> 14LBB1 (Ludwig Black Beauty).
        let read1 = kontra_stream::pinned_bytes_read();
        let t1 = Instant::now();
        rack.rebuild_option(0, "drum.Snare".into(), "14LBB1".into())
            .expect("Avatar Snare swap succeeds");
        let swap1_ms = t1.elapsed().as_secs_f64() * 1e3;
        let swap1_bytes = kontra_stream::pinned_bytes_read().saturating_sub(read1);

        let kick_after = zone_lengths_for_key(&rack, 0, 36);
        let snare_after = zone_lengths_for_key(&rack, 0, 38);
        assert_eq!(kick_after, kick_before, "Kick zones must stay unchanged");
        assert_ne!(snare_after, snare_before, "Snare zones must change on swap");
        assert!(
            swap1_bytes < load_bytes / 4,
            "swap1 must reuse resident samples (read {swap1_bytes} B vs initial {load_bytes} B)"
        );

        // Second swap (14LBB1 -> 14SLL) to measure warm swap latency.
        let read2 = kontra_stream::pinned_bytes_read();
        let t2 = Instant::now();
        rack.rebuild_option(0, "drum.Snare".into(), "14SLL".into())
            .expect("Second Avatar Snare swap succeeds");
        let swap2_ms = t2.elapsed().as_secs_f64() * 1e3;
        let swap2_bytes = kontra_stream::pinned_bytes_read().saturating_sub(read2);
        assert!(
            swap2_bytes < load_bytes / 4,
            "swap2 must reuse resident samples (read {swap2_bytes} B vs initial {load_bytes} B)"
        );

        let p = rack.parts()[0].as_ref().unwrap();
        let strip = p
            .mixer
            .model()
            .strips
            .iter()
            .find(|s| s.bus == Some(snare_bus))
            .expect("Snare bus still exists");
        let expected_db = 20.0 * 0.5_f32.log10();
        assert!((strip.volume_db - expected_db).abs() < 0.05);
        assert!(strip.mute);

        // Every loaded drum widget in refreshed kit view maps to a sounding zone.
        let tree = p.view.as_ref().unwrap().tree();
        let plan = p.plan.as_deref().unwrap();
        for w in tree.widgets.iter().filter(|w| w.name.starts_with("drum_")) {
            let ui::Binding::Note { key, .. } = w.binding else {
                panic!("drum {} missing Note binding", w.name);
            };
            assert!(
                plan.zones.iter().any(|z| z.keys.contains(&key)),
                "drum {} key {key} has no sounding zone after swap",
                w.name
            );
        }

        eprintln!(
            "avatar_swap_metrics: initial_load_ms={load_ms:.1} ({:.1} MiB) swap1_ms={swap1_ms:.1} ({:.1} MiB) swap2_ms={swap2_ms:.1} ({:.1} MiB)",
            load_bytes as f64 / (1024.0 * 1024.0),
            swap1_bytes as f64 / (1024.0 * 1024.0),
            swap2_bytes as f64 / (1024.0 * 1024.0),
        );
    }

    #[test]
    fn external_toontrack_preset_threads_configured_library_roots_end_to_end() {
        let root =
            std::env::temp_dir().join(format!("kontra-host-sdx-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let libs_dir = root.join("SettingsLibraries");
        let _lib_preset = write_synthetic_sdx(&libs_dir);

        // Move the preset outside the library directory tree (user preset folder).
        let external_dir = root.join("ExternalPresets");
        std::fs::create_dir_all(&external_dir).unwrap();
        let external_preset = external_dir.join("ExternalKit.s3p");
        std::fs::write(
        &external_preset,
        "#V 2.0\nHQ {\nsoundlib \"SL-SWAPTEST\"\n}\ndrums {\nsticks \"Drumsticks\"\n\"Kick\" \"22K\"\n\"Snare\" \"S1\"\n}\n",
    )
    .unwrap();

        // Without configured roots, loading fails with NotFound.
        let err = kontra_host::instrument::read_saved_with_roots(
            &external_preset,
            &[],
            &[],
            &[],
            &Default::default(),
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("SL-SWAPTEST"),
            "expected missing SL-SWAPTEST error without roots, got {err}"
        );

        // With configured roots threaded into LoadCx::with_library_roots, load succeeds!
        let inst = kontra_host::instrument::read_saved_with_roots(
            &external_preset,
            &[],
            &[],
            std::slice::from_ref(&libs_dir),
            &Default::default(),
        )
        .expect("external preset resolves through configured library roots");
        assert_eq!(inst.samples.len(), 2);

        // And Rack::know(browser) threads Browser settings roots into Rack::load + kit face.
        let mut browser = kontra_host::browser::Browser::open(None, None);
        browser.add_root(libs_dir.clone());
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(48_000, store, 512);
        rack.know(&browser);
        rack.load(0, &external_preset)
            .expect("Rack::load resolves external preset via browser roots");
        let part = rack.parts()[0].as_ref().unwrap();
        let tree = part
            .view
            .as_ref()
            .expect("Toontrack kit view attached")
            .tree();
        assert_eq!(tree.source, ui::Source::Kit);

        std::fs::remove_dir_all(&root).unwrap();
    }
}

mod uvi_browser {
    use std::path::Path;

    use kontra_engine::{Event, HostNote};
    use kontra_host::browser::Browser;
    use kontra_host::rack::Rack;
    use kontra_library::{Format, ProtectionSystem};
    use kontra_stream::{Store, StoreConfig};

    use super::support::{BLOCK, RATE, TempDir, settle_browser as wait_for_scan, sine_wav_bytes};

    const DIRECTORY_TAG: u32 = 0x2fba_3632;
    const FILE_TAG: u32 = 0x6758_50e4;
    const DESCRIPTOR_TAG: u32 = 0x1847_b398;
    const TABLE_TAG: u32 = 0x3ca8_6aaf;

    fn build_clear_or_locked_ufs(path: &Path, bank_name: &str, members: &[(&str, &[u8], u8)]) {
        let mut bytes = vec![0u8; 320];
        bytes[..4].copy_from_slice(b"UFS2");
        bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
        bytes[8..24].fill(7);
        bytes[48..48 + bank_name.len()].copy_from_slice(bank_name.as_bytes());
        bytes[304] = 0;

        let push_rec = |buf: &mut Vec<u8>, payload: &[u8]| -> u64 {
            buf.extend_from_slice(&(payload.len() as u64).to_le_bytes());
            let off = buf.len() as u64;
            buf.extend_from_slice(payload);
            off
        };

        let mut file_recs = Vec::with_capacity(members.len());
        for &(name, body, mode) in members {
            let data_off = push_rec(&mut bytes, body);
            let mut rec = vec![0u8; 289];
            rec[..4].copy_from_slice(&FILE_TAG.to_le_bytes());
            rec[4..4 + name.len()].copy_from_slice(name.as_bytes());
            rec[260..268].copy_from_slice(&(body.len() as u64).to_le_bytes());
            rec[268..276].copy_from_slice(&data_off.to_le_bytes());
            rec[276] = mode;
            let rec_off = push_rec(&mut bytes, &rec);
            file_recs.push((name, rec_off));
        }

        let mut tbl = vec![0u8; 24 + file_recs.len() * 264];
        tbl[..4].copy_from_slice(&TABLE_TAG.to_le_bytes());
        tbl[4..8].copy_from_slice(&(file_recs.len() as u32).to_le_bytes());
        for (i, &(name, child)) in file_recs.iter().enumerate() {
            let at = 8 + i * 264;
            tbl[at..at + name.len()].copy_from_slice(name.as_bytes());
            tbl[at + 256..at + 264].copy_from_slice(&child.to_le_bytes());
        }
        let link_at = 8 + file_recs.len() * 264;
        tbl[link_at..link_at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        tbl[link_at + 8..link_at + 16].copy_from_slice(&u64::MAX.to_le_bytes());
        let tbl_off = push_rec(&mut bytes, &tbl);

        let mut desc = vec![0u8; 28];
        desc[..4].copy_from_slice(&DESCRIPTOR_TAG.to_le_bytes());
        desc[4..12].copy_from_slice(&tbl_off.to_le_bytes());
        desc[12..20].copy_from_slice(&tbl_off.to_le_bytes());
        desc[20..28].copy_from_slice(&tbl_off.to_le_bytes());
        let desc_off = push_rec(&mut bytes, &desc);

        let mut root_rec = vec![0u8; 272];
        root_rec[..4].copy_from_slice(&DIRECTORY_TAG.to_le_bytes());
        root_rec[4..8].copy_from_slice(b"Root");
        root_rec[260..268].copy_from_slice(&desc_off.to_le_bytes());
        let root_off = push_rec(&mut bytes, &root_rec);

        let phys = bytes.len() as u64;
        bytes[32..40].copy_from_slice(&phys.to_le_bytes());
        bytes[40..48].copy_from_slice(&root_off.to_le_bytes());
        std::fs::write(path, &bytes).unwrap();
    }

    #[test]
    fn fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio() {
        let tmp = TempDir::new("fresh-e2e");
        let config = tmp.path().join("config");
        let cache = tmp.path().join("cache");
        let banks_root = tmp.path().join("Libraries");
        let uvi_dir = banks_root.join("UVISoundBanks");
        let loose_dir = banks_root.join("Loose UVI");
        std::fs::create_dir_all(&uvi_dir).unwrap();
        std::fs::create_dir_all(loose_dir.join("Samples")).unwrap();

        let wav = sine_wav_bytes(RATE, 440.0, 0.4, 4096, &[]);
        let uvip = br#"<UVI4>
    <Program Name="Fresh Sine">
        <Layers><Layer><Keygroups><Keygroup LowKey="0" HighKey="127">
            <Oscillators><SamplePlayer SamplePath="tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup></Keygroups></Layer></Layers>
    </Program>
</UVI4>"#;
        let uvim = br#"<UVI4>
    <Multi Name="Fresh Multi"><Parts>
        <Part Name="P1" LowKey="0" HighKey="127" ProgramPath="Lead.uvip"/>
    </Parts></Multi>
</UVI4>"#;

        // 1. Open UFS bank + 2. Hardware iLok-locked UFS bank in the same UVISoundBanks folder.
        build_clear_or_locked_ufs(
            &uvi_dir.join("FreshSynth.ufs"),
            "FreshSynth",
            &[
                ("tone.wav", &wav, 0),
                ("Lead.uvip", uvip, 0),
                ("Combo.uvim", uvim, 0),
            ],
        );
        build_clear_or_locked_ufs(
            &uvi_dir.join("IlokBank.ufs"),
            "IlokBank",
            &[("locked.wav", &wav, 3), ("Patch.uvip", uvip, 0)],
        );

        // 3. Loose `.uvip` + `.uvim` folder on disk.
        std::fs::write(loose_dir.join("Samples/tone.wav"), &wav).unwrap();
        std::fs::write(loose_dir.join("Lead.uvip"), uvip).unwrap();
        std::fs::write(loose_dir.join("Combo.uvim"), uvim).unwrap();

        // Brand-new machine: empty config + empty cache.
        let mut browser = Browser::open(Some(&config), Some(&cache));
        browser.add_root(banks_root.clone());
        wait_for_scan(&mut browser);

        let libs = &browser.catalog.libraries;
        assert_eq!(libs.len(), 3, "{libs:?}");

        let synth = libs.iter().find(|l| l.name == "FreshSynth").unwrap();
        assert_eq!(synth.format, Format::Uvi);
        assert!(synth.protection.is_open());
        assert_eq!(synth.presets.len(), 2);
        assert_eq!(synth.multis, 1);

        let ilok = libs.iter().find(|l| l.name == "IlokBank").unwrap();
        assert_eq!(ilok.format, Format::Uvi);
        assert!(ilok.protection.is_protected());
        assert_eq!(ilok.protection.system(), Some(&ProtectionSystem::PaceIlok));

        let loose = libs.iter().find(|l| l.name == "Loose UVI").unwrap();
        assert_eq!(loose.format, Format::Uvi);
        assert!(loose.protection.is_open());
        assert_eq!(loose.presets.len(), 2);

        // Load a preset from the scanned `.ufs` bank into Rack and verify real audio output!
        let preset_path = synth
            .presets
            .iter()
            .find(|p| {
                p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("uvip"))
            })
            .unwrap()
            .clone();
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        rack.know(&browser);
        rack.load(0, &preset_path).unwrap();
        let note_on = Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        };
        audio.process(BLOCK, &[(0, note_on)]);
        let mut peak = 0.0f32;
        for _ in 0..8 {
            audio.process(BLOCK, &[]);
            for frame in audio.output(0, BLOCK) {
                peak = peak.max(frame[0].abs()).max(frame[1].abs());
            }
        }
        assert!(
            peak > 0.01,
            "expected audible render from scanned UFS preset, got peak={peak}"
        );

        // Second launch reloads persisted index & prefs cleanly.
        drop(browser);
        let mut relaunched = Browser::open(Some(&config), Some(&cache));
        wait_for_scan(&mut relaunched);
        assert_eq!(relaunched.catalog.libraries.len(), 3);
        assert!(
            relaunched
                .catalog
                .libraries
                .iter()
                .find(|l| l.name == "FreshSynth")
                .unwrap()
                .protection
                .is_open()
        );
    }
}

mod kontakt8_runtimes {
    use std::sync::Arc;

    use kontra_engine::{ArpDirection, ArpTool, Engine, MidiToolKind, Plan, ToolsChain, Zone};
    use kontra_face::{Face, Live, Looks, NksParamStyle, NksParamType};
    use kontra_host::k8_tools::{
        install_leap_on_engine, install_tools_on_engine, load_nkl_bytes, load_tools_preset_json,
    };
    use kontra_host::komplete_ui::{
        face_control_ids, load_komplete_ui_file, load_komplete_ui_request, load_native_ui_request,
    };
    use kontra_host::microtuning::{clear_microtuning_on_engine, install_scala_on_engine};
    use kontra_host::nks::NksHostBridge;
    use kontra_stream::{Store, StoreConfig};
    use kontra_ui_model as ui;

    use super::support::{
        self, RATE, diff_rms, estimate_freq_hz_interp as estimate_freq_hz, rms_mono as rms,
        timed_off_at as note_off, timed_on_vel as note_on,
    };

    const C4_HZ: f64 = 261.625_565_300_598_6;

    fn sine_zone(store: &mut Store, freq_hz: f64, root: u8) -> Zone {
        support::sine_zone(
            store,
            &format!("sine_{freq_hz:.1}_{root}"),
            freq_hz as f32,
            0.5,
            RATE as usize * 2,
            0,
            root,
            true,
        )
    }

    fn saw_zone(store: &mut Store, freq_hz: f64, root: u8) -> Zone {
        support::saw_zone(
            store,
            &format!("saw_{freq_hz:.1}_{root}"),
            freq_hz as f32,
            0.4,
            RATE as usize * 2,
            0,
            root,
            true,
        )
    }

    fn build_engine(
        zone: Zone,
        store: &Store,
        scripts: &[&str],
    ) -> (Engine, Vec<kontra_ksp::Script>) {
        let compiled: Vec<_> = scripts
            .iter()
            .map(|s| kontra_ksp::compile(s, &[]).unwrap())
            .collect();
        let mut plan = Plan::new(vec![zone], 32);
        plan.scripts = compiled
            .iter()
            .map(|sc| kontra_host::script::plan(sc, &[], &[]))
            .collect();
        (Engine::new(Arc::new(plan), store.client(), RATE), compiled)
    }

    #[test]
    fn nks2_nav_ksp_and_control_par_live_mapping() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zone = sine_zone(&mut store, C4_HZ, 60);
        let src = r#"
        on init
            make_perfview
            declare ui_knob $cutoff (0, 1000, 1)
            set_control_par_str(get_ui_id($cutoff), $CONTROL_PAR_AUTOMATION_NAME, "Filter Cutoff")
            set_control_par(get_ui_id($cutoff), $CONTROL_PAR_NKS_TYPE, $NI_NKS_TYPE_CONTINUOUS_UNI)
            set_control_par(get_ui_id($cutoff), $CONTROL_PAR_NKS_STYLE, $NI_NKS_STYLE_KNOB)

            declare ui_switch $power
            set_control_par_str(get_ui_id($power), $CONTROL_PAR_AUTOMATION_NAME, "FX Power")
            set_control_par(get_ui_id($power), $CONTROL_PAR_NKS_TYPE, $NI_NKS_TYPE_TOGGLE)
            set_control_par(get_ui_id($power), $CONTROL_PAR_NKS_STYLE, $NI_NKS_STYLE_POWER)
            set_control_par(get_ui_id($power), $CONTROL_PAR_NKS_NUM_VALUES, 2)
            set_control_par_str(get_ui_id($power), $CONTROL_PAR_NKS_STR_VALUES, "Off|On")

            declare ui_menu $mode
            add_menu_item($mode, "LP24", 0)
            add_menu_item($mode, "BP12", 1)
            add_menu_item($mode, "HP12", 2)
            set_control_par_str(get_ui_id($mode), $CONTROL_PAR_AUTOMATION_NAME, "Filter Mode")
            set_control_par(get_ui_id($mode), $CONTROL_PAR_NKS_TYPE, $NI_NKS_TYPE_DISCRETE_UNI)
            set_control_par(get_ui_id($mode), $CONTROL_PAR_NKS_STYLE, $NI_NKS_STYLE_FILTERTYPE)
            set_control_par(get_ui_id($mode), $CONTROL_PAR_NKS_NUM_VALUES, 3)
            set_control_par_str(get_ui_id($mode), $CONTROL_PAR_NKS_STR_VALUES, "LP24|BP12|HP12")

            declare $last_cutoff := 0
            declare ui_button $reset_btn

            set_nks_nav_name(0, -1, "Main Synth")
            set_nks_nav_name(0, -2, "Filter")
            set_nks_nav_par(0, -1, 1)
            set_nks_nav_par(0, 0, get_ui_id($cutoff))
            set_nks_nav_name(0, 0, "Cutoff")
            set_nks_nav_par(0, 1, get_ui_id($mode))
            set_nks_nav_name(0, 1, "Mode")

            set_nks_nav_name(1, -1, "Effects")
            set_nks_nav_par(1, 0, get_ui_id($power))
            set_nks_nav_name(1, 0, "Power")
        end on

        on ui_control ($cutoff)
            $last_cutoff := $cutoff
            message("cutoff_updated")
        end on

        on ui_control ($reset_btn)
            reset_nks_nav()
        end on
    "#;
        let (mut engine, scripts) = build_engine(zone, &store, &[src]);
        let face = Face::of(&scripts[0], &[]);
        let live = Live::new(&face, 0, &engine, &|_| None).unwrap();

        // 1. Verify live $CONTROL_PAR_NKS_* consumption on Face/Live
        let mode_ref = ui::WidgetRef(
            live.tree
                .widgets
                .iter()
                .position(|w| w.name == "$mode")
                .unwrap(),
        );
        let mode_meta = live
            .nks_control(mode_ref)
            .expect("$mode must have live NksControlMeta");
        assert_eq!(mode_meta.nks_type, NksParamType::DiscreteUni);
        assert_eq!(mode_meta.nks_style, NksParamStyle::FilterType);
        assert_eq!(mode_meta.num_values, Some(3));
        assert_eq!(mode_meta.str_values, vec!["LP24", "BP12", "HP12"]);
        assert_eq!(mode_meta.format_value_label(1.0), Some("BP12"));
        assert_eq!(mode_meta.step_count(), Some(3));

        // 2. Verify live NksHostBridge snapshot joins Engine NksNavState + Face NksControlMeta
        let snap = NksHostBridge::snapshot(&engine, &live);
        assert_eq!(snap.pages.len(), 2);
        assert_eq!(snap.pages[0].name, "Main Synth");
        assert_eq!(snap.pages[0].section, "Filter");
        assert_eq!(snap.pages[0].bank_id, 1);
        assert_eq!(snap.pages[0].slots.len(), 2);
        assert_eq!(snap.pages[0].slots[0].name, "Cutoff");
        assert_eq!(snap.pages[0].slots[0].nks_type, NksParamType::ContinuousUni);
        assert_eq!(snap.pages[0].slots[0].nks_style, NksParamStyle::Knob);
        assert_eq!(snap.pages[0].slots[1].name, "Mode");
        assert_eq!(snap.pages[0].slots[1].nks_type, NksParamType::DiscreteUni);
        assert_eq!(snap.pages[0].slots[1].nks_style, NksParamStyle::FilterType);
        assert_eq!(snap.pages[0].slots[1].num_values, Some(3));
        assert_eq!(
            snap.pages[0].slots[1].str_values,
            vec!["LP24", "BP12", "HP12"]
        );

        // 3. Step pages and write hardware encoder value -> triggers live KSP on ui_control!
        assert_eq!(NksHostBridge::next_page(&mut engine), 1);
        let p1 = NksHostBridge::active_page(&engine, &live).unwrap();
        assert_eq!(p1.name, "Effects");
        assert_eq!(p1.slots[0].name, "Power");
        assert_eq!(p1.slots[0].nks_type, NksParamType::Toggle);
        assert_eq!(p1.slots[0].nks_style, NksParamStyle::Power);
        assert_eq!(p1.slots[0].str_values, vec!["Off", "On"]);

        assert_eq!(NksHostBridge::prev_page(&mut engine), 0);
        assert!(NksHostBridge::write_active_slot_value(
            &mut engine,
            &live,
            0,
            0,
            742
        ));
        assert_eq!(engine.message(), "cutoff_updated");

        // 4. Trigger reset_nks_nav() from KSP callback -> clears all pages cleanly
        let reset_id = live
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "$reset_btn")
            .unwrap()
            .source_id
            .unwrap();
        let gen_before = engine.nks_nav().generation();
        engine.set_control(0, reset_id, 1);
        assert!(engine.nks_nav().generation() > gen_before);
        assert_eq!(engine.nks_nav().active_page_count(), 0);
        let after_reset = NksHostBridge::snapshot(&engine, &live);
        assert!(after_reset.pages.is_empty());
    }

    #[test]
    fn komplete_ui_kscript_and_native_ui_live_session() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zone = sine_zone(&mut store, C4_HZ, 60);
        let ksp = r#"
        on init
            make_perfview
            declare ui_knob $cutoff (20, 20000, 1)
            declare ui_switch $drive_on
            load_komplete_ui("synth_face")
            load_native_ui("nui/main")
        end on

        on ui_control ($cutoff)
            message("kui_cutoff_moved")
        end on
    "#;
        let (mut engine, scripts) = build_engine(zone, &store, &[ksp]);
        let face = Face::of(&scripts[0], &[]);

        // 1. Verify load_komplete_ui & load_native_ui recorded real requests on Engine
        assert_eq!(engine.komplete_ui_request(), Some("synth_face"));
        assert_eq!(engine.komplete_ui_generation(), 1);
        assert_eq!(engine.native_ui_request(), Some("nui/main"));
        assert_eq!(engine.native_ui_generation(), 1);

        // 2. Resolve .kscript from resource container and build live interactive ui::Interface
        let kscript_src = r#"
        View {
            title: "Komplete Synth"
            width: 720
            height: 360
            Row {
                id: "main_row"
                spacing: 16
                padding: 12
                Knob {
                    id: "cutoff"
                    label: "Cutoff"
                    min: 20
                    max: 20000
                    default: 1000
                    value: 1000
                    unit: "Hz"
                    bind: "$cutoff"
                }
                Toggle {
                    id: "drive_on"
                    label: "Drive"
                    value: 0
                    bind: "$drive_on"
                }
                Slider {
                    id: "cc_macro"
                    label: "Macro CC74"
                    min: 0
                    max: 127
                    value: 0
                    bind: "cc:74"
                }
                Label {
                    id: "header"
                    text: "Kontakt 8 Komplete UI"
                }
            }
        }
    "#;
        let resources = vec![
            (
                "Resources/komplete_ui/synth_face.kscript".to_owned(),
                kscript_src.as_bytes().to_vec(),
            ),
            (
                "native_ui/nui/main.lua".to_owned(),
                b"return function() return {} end".to_vec(),
            ),
        ];

        let control_ids = face_control_ids(&face);
        let mut session =
            load_komplete_ui_request(&engine, 0, &control_ids, &resources, &[]).unwrap();
        assert_eq!(session.tree.pages[0].name, "Komplete Synth");
        assert_eq!(session.tree.pages[0].size.width, 720.0);
        session.tree.validate().unwrap();

        // Verify widgets & non-overlapping Row layout
        let cutoff_w = &session.tree.widgets[session.find_widget("cutoff").unwrap().0];
        let drive_w = &session.tree.widgets[session.find_widget("drive_on").unwrap().0];
        assert!(
            drive_w.rect.x >= cutoff_w.rect.x + cutoff_w.rect.width,
            "Row children must not overlap: cutoff={:?}, drive={:?}",
            cutoff_w.rect,
            drive_w.rect
        );
        assert!(cutoff_w.source_id.is_some());

        // 3. Interact with Komplete UI widgets -> drives real Engine KSP callback + live CC74!
        assert!(session.apply_widget_value("cutoff", 4200.0, &mut engine));
        assert_eq!(engine.message(), "kui_cutoff_moved");
        let cutoff_after = &session.tree.widgets[session.find_widget("cutoff").unwrap().0];
        assert_eq!(cutoff_after.value, Some(ui::Value::Real(4200.0)));

        assert!(session.apply_widget_value("cc_macro", 100.0, &mut engine));
        assert_eq!(engine.controller(74), Some(100));

        // 4. Verify disk `.kscript` file loader + `load_native_ui_request`
        let tmp_dir = std::env::temp_dir().join(format!("kontra_w5_kui_{}", std::process::id()));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let disk_path = tmp_dir.join("disk_view.kscript");
        std::fs::write(&disk_path, kscript_src).unwrap();
        let disk_session = load_komplete_ui_file(&disk_path, 0, &control_ids).unwrap();
        assert_eq!(disk_session.tree.pages[0].name, "Komplete Synth");
        let _ = std::fs::remove_file(&disk_path);
        let _ = std::fs::remove_dir(&tmp_dir);

        let native_manifest = load_native_ui_request(&engine, &resources, &[]).unwrap();
        assert_eq!(native_manifest.requested, "nui/main");
        assert!(native_manifest.source.contains("return function"));
    }

    #[test]
    fn k8_midi_tools_chords_and_arp_render_richer_audio() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zone = sine_zone(&mut store, C4_HZ, 60);

        // 1. Baseline: single C4 note with no MIDI tools
        let (mut dry_engine, _) = build_engine(zone.clone(), &store, &[]);
        let mut dry_out = vec![[0.0f32; 2]; 2048];
        dry_engine.process(&mut dry_out, &[note_on(0, 60, 0.8)]);
        let dry_rms = rms(&dry_out);
        assert!(dry_rms > 0.1, "baseline C4 must sound (rms={dry_rms})");

        // 2. Chords Tool: single C4 note -> C Major triad (C4 + E4 + G4)
        let (mut chord_engine, _) = build_engine(zone.clone(), &store, &[]);
        let preset_json = r#"{
        "slots": [
            { "type": "chords", "mode": "triad", "velocity_scale": 0.9, "follow_global_scale": true }
        ]
    }"#;
        let chain = load_tools_preset_json(preset_json).unwrap();
        install_tools_on_engine(&mut chord_engine, chain);

        let mut chord_out = vec![[0.0f32; 2]; 2048];
        chord_engine.process(&mut chord_out, &[note_on(0, 60, 0.8)]);
        let chord_rms = rms(&chord_out);
        let chord_diff = diff_rms(&dry_out, &chord_out);
        assert!(
            chord_diff > 0.1,
            "Chords tool must audibly enrich single C4 note (diff_rms={chord_diff})"
        );
        assert!(
            chord_rms > dry_rms * 1.25,
            "3-note chord RMS ({chord_rms}) must significantly exceed 1-note RMS ({dry_rms})"
        );

        // Releasing C4 must cleanly release all generated chord notes (zero stuck voices)
        let mut tail = vec![[0.0f32; 2]; 2048];
        chord_engine.process(&mut tail, &[note_off(2048, 60)]);
        for _ in 0..8 {
            chord_engine.process(&mut tail, &[]);
        }
        assert!(
            rms(&tail) < 1e-4,
            "Releasing root key must release all generated chord tones cleanly (tail_rms={})",
            rms(&tail)
        );

        // 3. Phrases / Arp Tool: single held C4 produces rhythmic multi-pitch phrase across blocks
        let (mut arp_engine, _) = build_engine(zone, &store, &[]);
        arp_engine.set_tempo(120.0);
        let mut arp = ArpTool::new(ArpDirection::Pattern, 0.25); // 16th note = 6000 samples @ 48kHz/120BPM
        arp.set_phrase_pattern(&[0, 7, 12, 7]);
        let mut arp_chain = ToolsChain::new();
        arp_chain.set_slot(0, MidiToolKind::PhrasesArp(arp));
        install_tools_on_engine(&mut arp_engine, arp_chain);

        // Step 0 (root C4 = 261.63 Hz) in first 4096 frames
        let mut step0 = vec![[0.0f32; 2]; 4096];
        arp_engine.process(&mut step0, &[note_on(0, 60, 0.8)]);
        let f0 = estimate_freq_hz(&step0[512..3500], f64::from(RATE));

        // Advance past 16th-note boundary (6000 samples) -> Step 1 (+7 semitones = G4 ~ 392 Hz)
        let mut bridge = vec![[0.0f32; 2]; 2500];
        arp_engine.process(&mut bridge, &[]);
        let mut step1 = vec![[0.0f32; 2]; 4096];
        arp_engine.process(&mut step1, &[]);
        let f1 = estimate_freq_hz(&step1[512..3500], f64::from(RATE));
        assert!(
            (f0 - C4_HZ).abs() < 4.0,
            "Arp step 0 should be C4 (~261.6 Hz), got {f0:.2} Hz"
        );
        assert!(
            (f1 - 392.0).abs() < 6.0,
            "Arp step 1 (+7st) should be G4 (~392.0 Hz), got {f1:.2} Hz"
        );
    }

    #[test]
    fn k8_leap_nkl_kit_loads_and_renders_distinct_fx_audio() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        // Sawtooth wave has rich harmonics so FilterSweep + HalfSpeed + Gate produce strong measurable deltas.
        let zone = saw_zone(&mut store, C4_HZ, 60);

        // 1. Parse JSON, XML, and NI binary container `.nkl` formats
        let nkl_json = br#"{
        "name": "Cyber Breaks",
        "bpm": 128,
        "loops": [
            { "slot": 0, "name": "Main Beat", "key": 48, "target_note": 60, "transpose": 0, "gain": 1.0 },
            { "slot": 1, "name": "Bass Loop", "key": 50, "target_note": 64, "transpose": 0, "gain": 0.9 }
        ],
        "fx": [
            { "key": 49, "type": "filter_sweep", "cutoff_hz": 280.0 },
            { "key": 51, "type": "half_speed" },
            { "key": 54, "type": "gate", "duty": 0.25, "rate_hz": 12.0 }
        ]
    }"#;
        let kit = load_nkl_bytes(nkl_json).unwrap();
        assert_eq!(kit.name, "Cyber Breaks");
        assert_eq!(kit.loops.len(), 2);
        assert_eq!(kit.fx.len(), 3);

        let nkl_xml = br#"<LeapKit name="LoFi Tape" bpm="92">
        <Loop slot="0" name="Drums" key="48" target_note="60" gain="1.0"/>
        <PerfFx key="49" type="stutter" division="0.25"/>
    </LeapKit>"#;
        let xml_kit = load_nkl_bytes(nkl_xml).unwrap();
        assert_eq!(xml_kit.name, "LoFi Tape");
        assert_eq!(xml_kit.loops[0].name, "Drums");

        let mut ni_bin = b"NKL\x00\x01\x00".to_vec();
        ni_bin.extend_from_slice(b"Analog Kit\x00KickLoop\x00SnareLoop\x00");
        let bin_kit = load_nkl_bytes(&ni_bin).unwrap();
        assert_eq!(bin_kit.name, "Analog Kit");
        assert_eq!(bin_kit.loops.len(), 2);

        // 2. Render dry Leap white-key trigger (C3=48 -> mapped target_note 60)
        let (mut dry_engine, _) = build_engine(zone.clone(), &store, &[]);
        install_leap_on_engine(&mut dry_engine, &kit);
        let mut dry_out = vec![[0.0f32; 2]; 4096];
        dry_engine.process(&mut dry_out, &[note_on(0, 48, 0.9)]);
        assert!(rms(&dry_out) > 0.1, "Leap white-key loop slot must sound");

        // 3. Hold black-key FilterSweep FX (C#3=49) + white-key loop (C3=48) -> distinct filtered audio
        let (mut fx_engine, _) = build_engine(zone.clone(), &store, &[]);
        install_leap_on_engine(&mut fx_engine, &kit);
        let mut fx_out = vec![[0.0f32; 2]; 4096];
        fx_engine.process(&mut fx_out, &[note_on(0, 49, 1.0), note_on(0, 48, 0.9)]);
        let fx_diff = diff_rms(&dry_out, &fx_out);
        assert!(
            fx_diff > 0.05,
            "Leap FilterSweep black key must audibly transform audio (diff_rms={fx_diff})"
        );

        // 4. Hold black-key HalfSpeed FX (D#3=51) -> octave down (-12st) pitch shift!
        let (mut half_engine, _) = build_engine(zone, &store, &[]);
        install_leap_on_engine(&mut half_engine, &kit);
        let mut half_out = vec![[0.0f32; 2]; 4096];
        half_engine.process(&mut half_out, &[note_on(0, 51, 1.0), note_on(0, 48, 0.9)]);
        let half_diff = diff_rms(&dry_out, &half_out);
        assert!(
            half_diff > 0.1,
            "Leap HalfSpeed black key must audibly shift pitch (diff_rms={half_diff})"
        );
    }

    #[test]
    fn microtuning_scala_19tet_and_just_intonation_shift_audio_pitch() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let zone = sine_zone(&mut store, C4_HZ, 60);

        // 1. Baseline 12-TET render of E4 (MIDI 64 -> 329.63 Hz)
        let (mut ref_engine, _) = build_engine(zone.clone(), &store, &[]);
        let mut out_12tet = vec![[0.0f32; 2]; 4096];
        ref_engine.process(&mut out_12tet, &[note_on(0, 64, 0.9)]);
        let f_12tet = estimate_freq_hz(&out_12tet[256..3800], f64::from(RATE));
        assert!(
            (f_12tet - 329.63).abs() < 1.5,
            "12-TET E4 expected ~329.63 Hz, got {f_12tet:.2} Hz"
        );

        // 2. 19-TET Scala .scl + .kbm anchored at C4 = 261.6256 Hz
        let scl_19tet = "\
! 19-TET
19-tone equal temperament
 19
!
 63.15789
 126.31579
 189.47368
 252.63158
 315.78947
 378.94737
 442.10526
 505.26316
 568.42105
 631.57895
 694.73684
 757.89474
 821.05263
 884.21053
 947.36842
 1010.52632
 1073.68421
 1136.84211
 2/1
";
        let kbm_c4 = "\
! Linear mapping anchored at C4
0
0
127
60
60
261.6255653
19
";
        let (mut tet19_engine, _) = build_engine(zone.clone(), &store, &[]);
        install_scala_on_engine(&mut tet19_engine, scl_19tet, Some(kbm_c4)).unwrap();
        let mut out_19tet = vec![[0.0f32; 2]; 4096];
        tet19_engine.process(&mut out_19tet, &[note_on(0, 64, 0.9)]);
        let f_19tet = estimate_freq_hz(&out_19tet[256..3800], f64::from(RATE));
        let expected_19tet = C4_HZ * 2.0_f64.powf(4.0 / 19.0); // ~302.75 Hz
        let d19 = diff_rms(&out_12tet, &out_19tet);
        assert!(
            d19 > 0.05,
            "19-TET E4 must audibly diverge from 12-TET (diff_rms={d19})"
        );
        assert!(
            (f_19tet - expected_19tet).abs() < 2.0,
            "19-TET E4 expected ~{expected_19tet:.2} Hz, got {f_19tet:.2} Hz"
        );

        // 3. 5-limit Just Intonation .scl + .kbm with unmapped key `x` at C#4 (61)
        let scl_ji = "\
! 5-limit JI
5-limit Just Intonation
 12
!
 16/15
 9/8
 6/5
 5/4
 4/3
 45/32
 3/2
 8/5
 5/3
 9/5
 15/8
 2/1
";
        let kbm_ji = "\
12
0
127
60
60
261.6255653
12
0
x
2
3
4
5
6
7
8
9
10
11
";
        let (mut ji_engine, _) = build_engine(zone.clone(), &store, &[]);
        install_scala_on_engine(&mut ji_engine, scl_ji, Some(kbm_ji)).unwrap();

        // Unmapped C#4 (61) must produce silence
        let mut out_unmapped = vec![[0.0f32; 2]; 1024];
        ji_engine.process(&mut out_unmapped, &[note_on(0, 61, 0.9)]);
        assert_eq!(
            rms(&out_unmapped),
            0.0,
            "Unmapped .kbm `x` key must stay silent"
        );

        // Pure major third E4 (5/4 = 327.03 Hz vs 12-TET 329.63 Hz, -13.69 cents)
        let mut out_ji = vec![[0.0f32; 2]; 4096];
        ji_engine.process(&mut out_ji, &[note_on(1024, 64, 0.9)]);
        let f_ji = estimate_freq_hz(&out_ji[256..3800], f64::from(RATE));
        let expected_ji = C4_HZ * 5.0 / 4.0; // 327.032 Hz
        let d_ji = diff_rms(&out_12tet, &out_ji);
        assert!(
            d_ji > 0.05,
            "Just Intonation E4 must audibly beat/shift vs 12-TET (diff_rms={d_ji})"
        );
        assert!(
            (f_ji - expected_ji).abs() < 1.5,
            "Just Intonation E4 expected ~{expected_ji:.2} Hz, got {f_ji:.2} Hz"
        );

        // 4. Integration with KSP set_global_key / set_global_scale + clear_microtuning
        let ksp_scale = "on init\n set_global_key(2)\n set_global_scale(1)\n end on";
        let (mut scale_engine, _) = build_engine(zone, &store, &[ksp_scale]);
        assert_eq!(scale_engine.global_key(), 2);
        assert_eq!(scale_engine.global_scale(), 1);
        scale_engine.apply_global_scale_just_intonation();
        assert!(scale_engine.microtuning().active);
        // Tonic D4 (62) is 0 cents offset; F#4 (66 = D + M3) is -13.686 cents pure 5/4
        assert!(scale_engine.microtuning().cent_offset(62).abs() < 0.05);
        assert!((scale_engine.microtuning().cent_offset(66) - (-13.686)).abs() < 0.1);

        clear_microtuning_on_engine(&mut scale_engine);
        assert!(!scale_engine.microtuning().active);
        let mut out_cleared = vec![[0.0f32; 2]; 4096];
        scale_engine.process(&mut out_cleared, &[note_on(0, 64, 0.9)]);
        assert!(
            diff_rms(&out_12tet, &out_cleared) < 1e-5,
            "clear_microtuning must restore exact 12-TET pitch"
        );
    }
}
