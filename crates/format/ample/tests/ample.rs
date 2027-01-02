use std::f32::consts::TAU;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use kontra_format::{
    Confidence, EntryRef, Format, LoadCx, LoadOptions, Notes, Registry, ScanCollector,
};
use kontra_format_ample::Ample;
use kontra_format_ample::ascf::{self, BlockStream, SAMPLE_RATE_HZ};
use kontra_format_ample::dbconfig::{self, AttackMap};
use kontra_format_ample::guitar::{self, Articulation, KeyswitchSlot};
use kontra_format_ample::juce_b64;
use kontra_format_ample::preset;
use kontra_ir as ir;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn make_temp_dir(tag: &str) -> Result<PathBuf, std::io::Error> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir =
        std::env::temp_dir().join(format!("kontra-ample-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn encode_aswv_block(channels: u8, frames: &[Vec<i32>]) -> Vec<u8> {
    let frame_count = frames.len() as u32;
    let mut out = Vec::with_capacity(32 + frames.len() * usize::from(channels) * 3);
    out.extend_from_slice(ascf::MAGIC);
    out.extend_from_slice(ascf::SIGNATURE);
    out.push(channels);
    out.push(3);
    out.extend_from_slice(&frame_count.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(ascf::TAG_BOOM);
    for frame in frames {
        for ch_idx in 0..usize::from(channels) {
            let v = frame.get(ch_idx).copied().unwrap_or(0);
            let bytes = v.to_le_bytes();
            out.extend_from_slice(bytes.get(..3).unwrap_or(&[0, 0, 0]));
        }
    }
    out
}

#[test]
fn juce_base64_round_trip_and_error_cases() -> TestResult {
    for len in [0usize, 1, 2, 3, 4, 5, 17, 64, 255] {
        let input: Vec<u8> = (0..len).map(|i| ((i * 37 + 11) & 0xFF) as u8).collect();
        let encoded = juce_b64::encode(&input);
        assert!(juce_b64::looks_like_juce_b64(&encoded) || input.is_empty());
        let decoded = juce_b64::decode(&encoded)?;
        assert_eq!(decoded, input);
    }

    assert!(juce_b64::decode(b"no_dot_here").is_err());
    assert!(juce_b64::decode(b"abc.AAAA").is_err());
    assert!(juce_b64::decode(b"3.AAAA!").is_err());
    assert!(juce_b64::decode(b"99.AAAA").is_err());
    Ok(())
}

#[test]
fn ascf_multi_block_scan_and_streaming_pcm_oracle() -> TestResult {
    let freq = 440.0_f32;
    let n0 = 256usize;
    let mut frames0 = Vec::with_capacity(n0);
    let mut ref0 = Vec::with_capacity(n0);
    for i in 0..n0 {
        let s = (TAU * freq * (i as f32) / (SAMPLE_RATE_HZ as f32)).sin() * 0.5;
        let q = (s * 8_388_608.0).round() as i32;
        frames0.push(vec![q]);
        ref0.push(s);
    }

    let n1 = 128usize;
    let mut frames1 = Vec::with_capacity(n1);
    for i in 0..n1 {
        let l = (((i as f32) / (n1 as f32)) - 0.5) * 0.8;
        let r = -l;
        frames1.push(vec![
            (l * 8_388_608.0).round() as i32,
            (r * 8_388_608.0).round() as i32,
        ]);
    }

    let mut blob = encode_aswv_block(1, &frames0);
    let block1_offset = blob.len() as u64;
    blob.extend_from_slice(&encode_aswv_block(2, &frames1));

    let blocks = ascf::scan_blocks(&blob, blob.len() as u64)?;
    assert_eq!(blocks.len(), 2);
    let b0 = blocks.first().copied().ok_or("missing block 0")?;
    let b1 = blocks.get(1).copied().ok_or("missing block 1")?;
    assert_eq!(b0.offset, 0);
    assert_eq!(b0.channels, 1);
    assert_eq!(b0.frames, n0 as u32);
    assert_eq!(b1.offset, block1_offset);
    assert_eq!(b1.channels, 2);
    assert_eq!(b1.frames, n1 as u32);

    // Stream block 0 in windowed chunks and verify differential accuracy vs sine oracle.
    let stream0 = BlockStream::new(&blob, b0);
    let mut window = vec![[0.0f32; 2]; 100];
    let read_n = stream0.read_stereo_f32(50, &mut window)?;
    assert_eq!(read_n, 100);
    for (idx, (&[l, r], &expected)) in window.iter().zip(ref0.iter().skip(50)).enumerate() {
        assert!((l - r).abs() < 1e-7, "mono duplication mismatch at {idx}");
        assert!(
            (l - expected).abs() < 2e-6,
            "PCM decode error at {idx}: got {l}, expected {expected}"
        );
    }

    // Stream past EOF of block 1 and verify tail zero-fill.
    let stream1 = BlockStream::new(&blob, b1);
    let mut tail = vec![[1.0f32; 2]; 32];
    let read_tail = stream1.read_stereo_f32((n1 - 16) as u64, &mut tail)?;
    assert_eq!(read_tail, 16);
    for &[l, r] in tail.get(16..).unwrap_or(&[]) {
        assert_eq!([l, r], [0.0, 0.0]);
    }

    // Truncated block must error.
    let short_len = (blob.len() - 4) as u64;
    assert!(ascf::scan_blocks(&blob, short_len).is_err());
    Ok(())
}

#[test]
fn guitar_classification_and_keyswitch_rules() {
    let sus = guitar::classify_group("Sus1");
    assert_eq!(sus.articulation, Articulation::Sustain);
    assert_eq!(sus.string, Some(1));
    assert_eq!(sus.articulation.keyswitch(), Some(KeyswitchSlot::Sustain));

    let hom = guitar::classify_group("HOM8");
    assert_eq!(hom.articulation, Articulation::HammerMute);
    assert_eq!(hom.string, Some(8));

    let rel = guitar::classify_group("Rel6");
    assert_eq!(rel.articulation, Articulation::ReleaseNoise);
    assert_eq!(rel.string, Some(6));
    assert!(rel.articulation.is_release_trigger());

    let mute = guitar::classify_group("StrM1");
    assert!(mute.articulation.is_choke_gesture());
    assert_eq!(mute.string, None);

    assert_eq!(guitar::keyswitch_base_note(40), 24);
    assert_eq!(guitar::keyswitch_base_note(25), 12);
    for low in [23, 24] {
        assert!(guitar::keyswitch_base_note(low) + KeyswitchSlot::LegatoMute.offset() < low);
    }
}

#[test]
fn synthetic_library_and_preset_translate_and_validate() -> TestResult {
    let dir = make_temp_dir("synth")?;
    let frames: Vec<Vec<i32>> = (0..4096)
        .map(|i| {
            let s = (TAU * 329.63 * (i as f32) / (SAMPLE_RATE_HZ as f32)).sin() * 0.4;
            vec![(s * 8_388_608.0).round() as i32]
        })
        .collect();
    let mut ascf_bytes = encode_aswv_block(1, &frames);
    let off1 = ascf_bytes.len() as u64;
    ascf_bytes.extend_from_slice(&encode_aswv_block(1, &frames));
    let off2 = ascf_bytes.len() as u64;
    ascf_bytes.extend_from_slice(&encode_aswv_block(1, &frames));

    let ascf_path = dir.join("TestLib-1.ascf");
    fs::write(&ascf_path, &ascf_bytes)?;

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<DBConfigs DBName="TestBg">
  <SampleConfigs>
    <sample SampleID="1" GroupName="Sus1" RootNote="64" NoteRangeLeft="64" NoteRangeRight="84" VelBottom="65" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="1" LoopStartPos="1000" LoopEndPos="3500" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="0" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0" CompactFileName="TestLib-1.ascf" Offset="0"/>
    <sample SampleID="2" GroupName="Sus1" RootNote="64" NoteRangeLeft="64" NoteRangeRight="84" VelBottom="65" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="0" Cycle="2" IsDounblingEnabled="0" IsTuningEnabled="0" CompactFileName="TestLib-1.ascf" Offset="{off1}"/>
    <sample SampleID="3" GroupName="PM1" RootNote="64" NoteRangeLeft="64" NoteRangeRight="84" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="1" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0" CompactFileName="TestLib-1.ascf" Offset="{off2}"/>
    <sample SampleID="4" GroupName="Rel1" RootNote="64" NoteRangeLeft="64" NoteRangeRight="84" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="0.5" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="2" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0" CompactFileName="TestLib-1.ascf" Offset="{off2}"/>
  </SampleConfigs>
  <GroupConfigs>
    <group GroupID="0" Name="Sus1" Attack="0.005" Decay="0.5" Sustain="0" Release="0.05"/>
    <group GroupID="1" Name="PM1" Attack="0.005" Decay="0.5" Sustain="0" Release="0.05"/>
    <group GroupID="2" Name="Rel1" Attack="0.005" Decay="0.5" Sustain="0" Release="20"/>
  </GroupConfigs>
  <CycleConfigs>
    <cycle CycleGroupID="0" NumCycles="2" OwnerGroupID="0" RootNote="64" NoteRangeL="64" NoteRangeR="84" VelBottom="65" VelTop="127" VelLayer="0"/>
    <cycle CycleGroupID="1" NumCycles="1" OwnerGroupID="1" RootNote="64" NoteRangeL="64" NoteRangeR="84" VelBottom="1" VelTop="127" VelLayer="0"/>
    <cycle CycleGroupID="2" NumCycles="1" OwnerGroupID="2" RootNote="64" NoteRangeL="64" NoteRangeR="84" VelBottom="1" VelTop="127" VelLayer="0"/>
  </CycleConfigs>
  <CompactConfigs CompactFileName1="TestLib-1.ascf"/>
</DBConfigs>"#
    );
    let cf_path = dir.join("TestBg_DBConfig.cf");
    fs::write(&cf_path, juce_b64::encode(xml.as_bytes()))?;
    fs::write(
        dir.join("attack-TestBg.dat"),
        "Sus1-64-1-1|512\nSus1-64-1-2|520\n",
    )?;

    let preset_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<AmplePreset Name="Lead Crunch" Library="TestBg">
  <Param id="M-Master Vol" value="-1.5"/>
  <Param id="M-Capo" value="2"/>
  <Param id="AMP-Enabled" value="1"/>
  <Param id="AMP-Rock800-Preamp" value="1"/>
  <Param id="AMP-Gain" value="0.7"/>
  <Param id="AMP-PreODEnabled" value="1"/>
  <Param id="AMP-Cabinet Type Index" value="2"/>
  <Param id="FX-Comp-Toggle" value="1"/>
  <Param id="FX-Comp-Thres" value="-16"/>
  <Param id="FX-Comp-Ratio" value="4"/>
  <Param id="EQ-Point1-Activated" value="1"/>
  <Param id="EQ-Point1-Freq" value="1200"/>
  <Param id="EQ-Point1-Gain" value="3.5"/>
  <Param id="FX-Delay-Toggle" value="1"/>
  <Param id="FX-Delay-Send" value="0.3"/>
  <Param id="FX-Reverb-Enabled" value="1"/>
  <Param id="FX-Reverb-Send" value="0.25"/>
</AmplePreset>"#;
    let preset_path = dir.join("LeadCrunch.aspreset");
    fs::write(&preset_path, preset_xml)?;

    // Registry sniff + scan + load checks.
    let mut reg = Registry::new();
    reg.register(Ample);

    let (_, conf_cf) = reg.sniff_file(&cf_path)?.ok_or("cf sniff failed")?;
    assert_eq!(conf_cf, Confidence::Exact);
    let (_, conf_ascf) = reg.sniff_file(&ascf_path)?.ok_or("ascf sniff failed")?;
    assert_eq!(conf_ascf, Confidence::Exact);
    let (_, conf_pre) = reg.sniff_file(&preset_path)?.ok_or("preset sniff failed")?;
    assert_eq!(conf_pre, Confidence::Exact);

    let mut collector = ScanCollector::default();
    reg.scan(&dir, &mut collector)?;
    // DBConfig + preset surfaced; raw .ascf suppressed inside DBConfig directory.
    assert_eq!(collector.entries.len(), 2);

    let mut notes = Notes::default();
    let opts = LoadOptions::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Ample.load(&EntryRef::new(&preset_path), &mut cx)?;
    let val_errors = ir::validate(&inst);
    assert!(
        val_errors.is_empty(),
        "IR validation failed: {val_errors:?}"
    );
    assert_eq!(inst.name, "Lead Crunch");
    assert_eq!(inst.default_keyswitch, Some(24));
    assert_eq!(inst.buses.len(), 1);
    assert!(!inst.inserts.is_empty());
    assert_eq!(inst.sends.len(), 2);

    // Check capo +2 shifted Sus1 root from 64 -> 66, and attack.dat populated start_mod.
    let sus_group = inst
        .groups
        .iter()
        .find(|g| g.name.contains("Sus1#1"))
        .ok_or("missing Sus1#1 group")?;
    let sus_zone = sus_group.zones.first().ok_or("missing Sus1#1 zone")?;
    assert_eq!(sus_zone.root, 66);
    assert_eq!(sus_zone.start + sus_zone.start_mod, 512);
    assert!(
        sus_zone.start > 0,
        "default M-Start Time should trim dead preroll"
    );
    assert_eq!(sus_zone.loops.len(), 1);

    let rel_group = inst
        .groups
        .iter()
        .find(|g| g.name.contains("Rel1"))
        .ok_or("missing Rel1 group")?;
    assert_eq!(rel_group.trigger, ir::Trigger::Release);

    // Also test standalone dbconfig load + preset unit helper.
    let parsed_cf = dbconfig::load_file(&cf_path)?;
    let attacks = AttackMap::load_for_db(&dir, "TestBg");
    assert_eq!(parsed_cf.samples.len(), 4);
    assert_eq!(attacks.entries.len(), 2);
    let parsed_preset = preset::load_file(&preset_path)?;
    assert_eq!(parsed_preset.capo_semitones, 2);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn installed_ample_corpus_loads_validates_and_streams_pcm() -> TestResult {
    let Some(corpus_root) = std::env::var_os("KONTRA_AMPLE_DIR").map(PathBuf::from) else {
        return Ok(());
    };
    if !corpus_root.exists() {
        return Ok(());
    }

    // 1. Scan corpus root & verify sniff_file confidence on real files.
    let mut reg = Registry::new();
    reg.register(Ample);
    let (_, agm_conf) = reg
        .sniff_file(&corpus_root.join("AGM_Library/AGMCm_DBConfig.cf"))?
        .ok_or("AGMCm_DBConfig.cf sniff failed")?;
    assert_eq!(agm_conf, Confidence::Exact);

    let mut collector = ScanCollector::default();
    Ample.scan(&corpus_root, &mut collector)?;
    assert_eq!(
        collector.entries.len(),
        3,
        "expected 3 unified library entries (AGM/AGVC/AMH, suppressing raw AGMCm_DBConfig), got {:?}",
        collector.entries
    );
    assert!(
        collector
            .entries
            .iter()
            .all(|e| !e.path.to_string_lossy().contains("AGMCm_DBConfig")),
        "raw noise-only AGMCm_DBConfig must not be surfaced as a standalone instrument"
    );

    // The ninth string starts at MIDI 25. Dropping it two semitones
    // must not turn its low notes into Pop and LegatoMute switches.
    let mut opts = LoadOptions::default();
    opts.overrides.insert("str_9_tuner".into(), "-2".into());
    let mut notes = Notes::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let dropped = Ample.load(
        &EntryRef::new(corpus_root.join("AMH_Library/AMHBg_DBConfig.cf")),
        &mut cx,
    )?;
    assert!(dropped.groups.iter().any(|g| g.name.contains(":Sus9")
        && g.zones.iter().any(|z| z.keys.contains(&23) && z.root == 25)));
    assert!(
        dropped
            .groups
            .iter()
            .flat_map(|g| &g.start)
            .all(|(_, rule)| !matches!(rule,ir::StartRule::Keyswitch{range} if *range.end()>=23))
    );

    // 2. Load each of the 3 full library directories + all 7 individual DBConfigs.
    let libraries = [
        ("AGM_Library", 24u8, 6usize),
        ("AGVC_Library", 24u8, 6usize),
        ("AMH_Library", 12u8, 9usize),
    ];

    for (lib_name, expected_ks, expected_strings) in libraries {
        let lib_dir = corpus_root.join(lib_name);
        let inst = kontra_format_ample::load(&lib_dir)?;
        let errors = ir::validate(&inst);
        assert!(
            errors.is_empty(),
            "{lib_name} IR validation errors: {errors:?}"
        );
        assert!(!inst.samples.is_empty(), "{lib_name} has no samples");
        assert!(!inst.groups.is_empty(), "{lib_name} has no groups");
        assert_eq!(inst.default_keyswitch, Some(expected_ks), "{lib_name} ks");
        assert!(
            inst.voice_groups.len() > inst.buses.len() * expected_strings,
            "{lib_name} voice_groups {} < {} perspectives * {expected_strings} strings + 1 choke",
            inst.voice_groups.len(),
            inst.buses.len(),
        );
        // Verify no ancillary FA/Rel/Res group shares a string monophonic voice_group.
        for g in &inst.groups {
            if g.name.contains(":FA") || g.name.contains(":Rel") || g.name.contains(":Res") {
                assert_eq!(
                    g.voice_group, None,
                    "{lib_name} ancillary group {} must not occupy a string VoiceGroup",
                    g.name
                );
            }
        }
        for s in &inst.samples {
            assert_eq!(s.rate, SAMPLE_RATE_HZ);
            assert!(s.frames > 0);
            assert!(matches!(s.channels, 1 | 2));
        }

        // Verify streaming PCM decode from real Sus* blocks has valid finite non-silent waveform.
        let mut tested_blocks = 0usize;
        for g in inst.groups.iter().filter(|g| g.name.contains(":Sus")) {
            let Some(z) = g.zones.first() else { continue };
            let Some(sample) = inst.samples.get(z.sample) else {
                continue;
            };
            let file = File::open(&sample.file)?;
            let hdr = ascf::read_header_at(&file, sample.offset)?;
            let stream = BlockStream::new(&file, hdr);
            let probe_frames = 4096usize.min(hdr.frames as usize);
            let mut pcm = vec![[0.0f32; 2]; probe_frames];
            let got = stream.read_stereo_f32(0, &mut pcm)?;
            assert_eq!(got, probe_frames);
            let mut sum_sq = 0.0f64;
            for &[l, r] in &pcm {
                assert!(l.is_finite() && r.is_finite());
                assert!((-1.0..=1.0).contains(&l) && (-1.0..=1.0).contains(&r));
                sum_sq += f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r);
            }
            let rms = (sum_sq / ((probe_frames * 2) as f64)).sqrt();
            assert!(rms > 1e-4, "{lib_name} {} RMS too low ({rms})", sample.name);
            tested_blocks += 1;
            if tested_blocks >= 3 {
                break;
            }
        }
        assert!(
            tested_blocks >= 3,
            "{lib_name} tested_blocks={tested_blocks}"
        );
    }

    // 3. Load every individual `*_DBConfig.cf` entry via Format::load.
    let opts = LoadOptions::default();
    for entry in &collector.entries {
        let mut notes = Notes::default();
        let mut cx = LoadCx::new(&mut notes, &opts);
        let inst = Ample.load(&EntryRef::new(&entry.path), &mut cx)?;
        let errors = ir::validate(&inst);
        assert!(
            errors.is_empty(),
            "{} IR validation errors: {errors:?}",
            entry.path.display()
        );
        assert!(!inst.groups.is_empty());
        assert!(!inst.samples.is_empty());
    }

    // 4. Verify real `.agmstate` / `.agvcstate` / `.amhstate` presets on disk if configured.
    if let Some(presets_root) = std::env::var_os("KONTRA_AMPLE_PRESETS_DIR").map(PathBuf::from)
        && presets_root.exists()
    {
        let preset_opts = LoadOptions::default();
        let cases = [
            ("AGM/Presets4/Default.agmstate", "Finger", 6usize),
            ("AGVC/Presets/Back In Black.agvcstate", "Bridge", 6usize),
            ("AMH/Presets/Wind.amhstate", "Bridge", 9usize),
        ];
        for (rel, expected_bus_sub, expected_strings) in cases {
            let p = presets_root.join(rel);
            if !p.exists() {
                continue;
            }
            let (_, conf) = reg.sniff_file(&p)?.ok_or("real .a*state sniff failed")?;
            assert_eq!(conf, Confidence::Exact, "sniff {}", p.display());
            let mut notes = Notes::default();
            let mut cx =
                LoadCx::new(&mut notes, &preset_opts).with_library_roots(vec![corpus_root.clone()]);
            let inst = Ample.load(&EntryRef::new(&p), &mut cx)?;
            let errors = ir::validate(&inst);
            assert!(
                errors.is_empty(),
                "{} IR validation errors: {errors:?}",
                p.display()
            );
            assert!(!inst.samples.is_empty(), "{} missing samples", p.display());
            assert!(
                inst.buses
                    .iter()
                    .any(|b| !b.muted && b.name.contains(expected_bus_sub)),
                "{} expected active {expected_bus_sub} bus, got {:?}",
                p.display(),
                inst.buses
                    .iter()
                    .map(|b| (&b.name, b.muted))
                    .collect::<Vec<_>>()
            );
            assert!(
                inst.voice_groups.len() > inst.buses.len() * expected_strings,
                "{} voice_groups too small for {expected_strings} strings",
                p.display()
            );
        }
    }

    Ok(())
}

#[test]
fn multi_perspective_and_layered_articulations_do_not_steal_voices() -> TestResult {
    let dir = make_temp_dir("vg_isolation")?;
    let ascf_path = dir.join("AG_Sus1.ascf");
    let block = encode_aswv_block(1, &[vec![100_000], vec![200_000], vec![300_000], vec![0]]);
    fs::write(&ascf_path, &block)?;

    let make_xml = |db_name: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<DBConfigs DBName="{db_name}">
  <SampleConfigs>
    <sample SampleID="1" GroupName="Sus1" CompactFileName="AG_Sus1.ascf" Offset="0" RootNote="64" NoteRangeLeft="64" NoteRangeRight="64" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="0" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
    <sample SampleID="2" GroupName="FA1" CompactFileName="AG_Sus1.ascf" Offset="0" RootNote="64" NoteRangeLeft="64" NoteRangeRight="64" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="1" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
    <sample SampleID="3" GroupName="Rel1" CompactFileName="AG_Sus1.ascf" Offset="0" RootNote="64" NoteRangeLeft="64" NoteRangeRight="64" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="2" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
    <sample SampleID="4" GroupName="Res1" CompactFileName="AG_Sus1.ascf" Offset="0" RootNote="64" NoteRangeLeft="64" NoteRangeRight="64" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="3" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
    <sample SampleID="5" GroupName="PM1" CompactFileName="AG_Sus1.ascf" Offset="0" RootNote="64" NoteRangeLeft="64" NoteRangeRight="64" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="4" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
  </SampleConfigs>
  <GroupConfigs>
    <group GroupID="0" Name="Sus1" Attack="0" Decay="0" Sustain="0" Release="0.08"/>
    <group GroupID="1" Name="FA1" Attack="0" Decay="0" Sustain="0" Release="0.04"/>
    <group GroupID="2" Name="Rel1" Attack="0" Decay="0" Sustain="0" Release="0.06"/>
    <group GroupID="3" Name="Res1" Attack="0" Decay="0" Sustain="0" Release="0.12"/>
    <group GroupID="4" Name="PM1" Attack="0" Decay="0" Sustain="0" Release="0.06"/>
  </GroupConfigs>
  <CycleConfigs/>
  <CompactConfigs CompactFileName1="AG_Sus1.ascf"/>
</DBConfigs>"#
        )
    };

    fs::write(
        dir.join("AGMCm_DBConfig.cf"),
        juce_b64::encode(make_xml("AGMCm").as_bytes()),
    )?;
    fs::write(
        dir.join("AGMSm_DBConfig.cf"),
        juce_b64::encode(make_xml("AGMSm").as_bytes()),
    )?;

    let inst = kontra_format_ample::load(&dir)?;
    assert!(ir::validate(&inst).is_empty());
    assert_eq!(inst.buses.len(), 2, "expected 2 mic perspective buses");

    let vg_of = |name: &str| {
        inst.groups
            .iter()
            .find(|g| g.name == name)
            .and_then(|g| g.voice_group)
    };

    let cm_sus1 = vg_of("AGMCm:Sus1").ok_or("missing AGMCm:Sus1 voice_group")?;
    let sm_sus1 = vg_of("AGMSm:Sus1").ok_or("missing AGMSm:Sus1 voice_group")?;
    let cm_pm1 = vg_of("AGMCm:PM1").ok_or("missing AGMCm:PM1 voice_group")?;

    // 1. Multi-perspective layers MUST NOT share a monophonic VoiceGroup on the same string.
    assert_ne!(
        cm_sus1, sm_sus1,
        "multi-mic perspectives on string 1 must have distinct VoiceGroups (cm={cm_sus1}, sm={sm_sus1})"
    );
    // 2. Same perspective, same string, competing pitched articulations MUST share the monophonic VoiceGroup.
    assert_eq!(
        cm_sus1, cm_pm1,
        "Sus1 and PM1 on same perspective + string must share monophonic VoiceGroup"
    );
    // 3. Layered/ancillary articulations (FA, Rel, Res) MUST NOT steal Sus1's monophonic VoiceGroup.
    for ancillary in [
        "AGMCm:FA1",
        "AGMCm:Rel1",
        "AGMCm:Res1",
        "AGMSm:FA1",
        "AGMSm:Rel1",
        "AGMSm:Res1",
    ] {
        assert_eq!(
            vg_of(ancillary),
            None,
            "{ancillary} must not enter the monophonic string VoiceGroup and steal Sustain"
        );
    }

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn acpf_plain_and_juce_base64_presets_sniff_scan_and_load() -> TestResult {
    let dir = make_temp_dir("acpf_roundtrip")?;
    let ascf_path = dir.join("AG_Sus1.ascf");
    let block = encode_aswv_block(2, &[vec![100_000, -100_000], vec![50_000, -50_000]]);
    fs::write(&ascf_path, &block)?;

    let db_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<DBConfigs DBName="AGMCm">
  <SampleConfigs>
    <sample SampleID="1" GroupName="Sus1" CompactFileName="AG_Sus1.ascf" Offset="0" RootNote="64" NoteRangeLeft="64" NoteRangeRight="64" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="0" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
  </SampleConfigs>
  <GroupConfigs><group GroupID="0" Name="Sus1" Attack="0" Decay="0" Sustain="0" Release="0.08"/></GroupConfigs>
  <CycleConfigs/>
  <CompactConfigs CompactFileName1="AG_Sus1.ascf"/>
</DBConfigs>"#;
    fs::write(
        dir.join("AGMCm_DBConfig.cf"),
        juce_b64::encode(db_xml.as_bytes()),
    )?;

    let preset_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<AmplePreset Name="Bright Lead" Library="AGMCm">
  <Param id="M-Capo" value="2"/>
  <Param id="AMP-Enabled" value="1"/>
  <Param id="AMP-Gain" value="0.7"/>
  <Param id="FX-Comp-Toggle" value="1"/>
  <Param id="FX-Reverb-Toggle" value="1"/>
</AmplePreset>"#;

    let plain_acpf = dir.join("bright_plain.acpf");
    fs::write(&plain_acpf, preset_xml)?;

    let b64_acpf = dir.join("bright_b64.acpf");
    fs::write(&b64_acpf, juce_b64::encode(preset_xml.as_bytes()))?;

    let mut reg = Registry::new();
    reg.register(Ample);
    let (_, c_plain) = reg
        .sniff_file(&plain_acpf)?
        .ok_or("plain .acpf failed sniff")?;
    assert_eq!(c_plain, Confidence::Exact);
    let (_, c_b64) = reg
        .sniff_file(&b64_acpf)?
        .ok_or("juce-b64 .acpf failed sniff")?;
    assert_eq!(c_b64, Confidence::Exact);

    let mut collector = ScanCollector::default();
    Ample.scan(&dir, &mut collector)?;
    let scanned_paths: Vec<&Path> = collector.entries.iter().map(|e| e.path.as_path()).collect();
    assert!(
        scanned_paths.contains(&plain_acpf.as_path()),
        "scan() must discover plain .acpf: {scanned_paths:?}"
    );
    assert!(
        scanned_paths.contains(&b64_acpf.as_path()),
        "scan() must discover juce-b64 .acpf: {scanned_paths:?}"
    );

    let opts = LoadOptions::default();
    for p in [&plain_acpf, &b64_acpf] {
        let mut notes = Notes::default();
        let mut cx = LoadCx::new(&mut notes, &opts);
        let inst = Ample.load(&EntryRef::new(p), &mut cx)?;
        assert!(ir::validate(&inst).is_empty());
        assert!(
            inst.inserts.iter().any(Option::is_some),
            "{} must translate FX chain into IR inserts",
            p.display()
        );
        // Capo +2 shifts root 64 -> 66
        assert_eq!(inst.groups[0].zones[0].root, 66);
    }

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn six_string_fretboard_single_string_selection_and_fx_isolation() -> TestResult {
    let dir = make_temp_dir("fretboard_isolation")?;
    let ascf_path = dir.join("AG_Multi.ascf");
    let block = encode_aswv_block(1, &[vec![100_000], vec![200_000], vec![300_000], vec![0]]);
    fs::write(&ascf_path, &block)?;

    // Build a 6-string guitar whose strings all overlap heavily at MIDI 60 (strings 2..6),
    // plus PH/Pop articulations, 6 FretNoise groups (FR1..FR6), BodyHit, StrumNoise,
    // and 2-cycle round-robin on Sus2.
    let mut samples_xml = String::new();
    let mut groups_xml = String::new();
    let mut cycles_xml = String::new();
    let mut sample_id = 1u32;
    let mut group_id = 0u32;
    let mut cycle_id = 0u32;

    let open_notes = [64u8, 59, 55, 50, 45, 40];
    for (idx, &open) in open_notes.iter().enumerate() {
        let s = idx + 1;
        // Sus1..Sus6 (each covers open..=open+20; Sus2 has 2 RR cycles)
        let sus_name = format!("Sus{s}");
        groups_xml.push_str(&format!(
            r#"<group GroupID="{group_id}" Name="{sus_name}" Attack="0.005" Decay="0.5" Sustain="0" Release="0.05"/>"#
        ));
        let num_cyc = if s == 2 { 2u32 } else { 1u32 };
        for note in open..=(open + 20) {
            cycles_xml.push_str(&format!(
                r#"<cycle CycleGroupID="{cycle_id}" NumCycles="{num_cyc}" OwnerGroupID="{group_id}" RootNote="{note}" NoteRangeL="{note}" NoteRangeR="{note}" VelBottom="1" VelTop="127" VelLayer="0"/>"#
            ));
            for cyc in 1..=num_cyc {
                samples_xml.push_str(&format!(
                    r#"<sample SampleID="{sample_id}" GroupName="{sus_name}" CompactFileName="AG_Multi.ascf" Offset="0" RootNote="{note}" NoteRangeLeft="{note}" NoteRangeRight="{note}" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="{cycle_id}" Cycle="{cyc}" IsDounblingEnabled="0" IsTuningEnabled="0"/>"#
                ));
                sample_id += 1;
            }
            cycle_id += 1;
        }
        group_id += 1;

        // PH1..PH6 and Pop1..Pop6 at MIDI 60 if covered
        for prefix in ["PH", "Pop"] {
            let gname = format!("{prefix}{s}");
            groups_xml.push_str(&format!(
                r#"<group GroupID="{group_id}" Name="{gname}" Attack="0.005" Decay="0.5" Sustain="0" Release="0.05"/>"#
            ));
            if (open..=(open + 20)).contains(&60) {
                cycles_xml.push_str(&format!(
                    r#"<cycle CycleGroupID="{cycle_id}" NumCycles="1" OwnerGroupID="{group_id}" RootNote="60" NoteRangeL="60" NoteRangeR="60" VelBottom="1" VelTop="127" VelLayer="0"/>"#
                ));
                samples_xml.push_str(&format!(
                    r#"<sample SampleID="{sample_id}" GroupName="{gname}" CompactFileName="AG_Multi.ascf" Offset="0" RootNote="60" NoteRangeLeft="60" NoteRangeRight="60" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="{cycle_id}" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>"#
                ));
                sample_id += 1;
                cycle_id += 1;
            }
            group_id += 1;
        }

        // FR1..FR6 (wildcard 0..127 with 8 RR cycles in real AGM)
        let fr_name = format!("FR{s}");
        groups_xml.push_str(&format!(
            r#"<group GroupID="{group_id}" Name="{fr_name}" Attack="0" Decay="0.5" Sustain="0" Release="20"/>"#
        ));
        cycles_xml.push_str(&format!(
            r#"<cycle CycleGroupID="{cycle_id}" NumCycles="4" OwnerGroupID="{group_id}" RootNote="0" NoteRangeL="0" NoteRangeR="127" VelBottom="1" VelTop="127" VelLayer="0"/>"#
        ));
        for cyc in 1..=4u32 {
            samples_xml.push_str(&format!(
                r#"<sample SampleID="{sample_id}" GroupName="{fr_name}" CompactFileName="AG_Multi.ascf" Offset="0" RootNote="0" NoteRangeLeft="0" NoteRangeRight="127" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="{cycle_id}" Cycle="{cyc}" IsDounblingEnabled="0" IsTuningEnabled="0"/>"#
            ));
            sample_id += 1;
        }
        cycle_id += 1;
        group_id += 1;
    }

    // Add unpitched FX / percussion / strum noise wildcard 0..127 groups
    for fx_name in ["HitTopOpen", "HitTopMute", "Pre", "StrD1", "StrM1", "ScrD"] {
        groups_xml.push_str(&format!(
            r#"<group GroupID="{group_id}" Name="{fx_name}" Attack="0" Decay="0.5" Sustain="0" Release="20"/>"#
        ));
        cycles_xml.push_str(&format!(
            r#"<cycle CycleGroupID="{cycle_id}" NumCycles="2" OwnerGroupID="{group_id}" RootNote="0" NoteRangeL="0" NoteRangeR="127" VelBottom="1" VelTop="127" VelLayer="0"/>"#
        ));
        for cyc in 1..=2u32 {
            samples_xml.push_str(&format!(
                r#"<sample SampleID="{sample_id}" GroupName="{fx_name}" CompactFileName="AG_Multi.ascf" Offset="0" RootNote="0" NoteRangeLeft="0" NoteRangeRight="127" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="{cycle_id}" Cycle="{cyc}" IsDounblingEnabled="0" IsTuningEnabled="0"/>"#
            ));
            sample_id += 1;
        }
        cycle_id += 1;
        group_id += 1;
    }

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<DBConfigs DBName="AGTest">
  <SampleConfigs>{samples_xml}</SampleConfigs>
  <GroupConfigs>{groups_xml}</GroupConfigs>
  <CycleConfigs>{cycles_xml}</CycleConfigs>
  <CompactConfigs CompactFileName1="AG_Multi.ascf"/>
</DBConfigs>"#
    );
    let cf_path = dir.join("AGTest_DBConfig.cf");
    fs::write(&cf_path, juce_b64::encode(xml.as_bytes()))?;

    let inst = kontra_format_ample::load(&cf_path)?;
    assert!(ir::validate(&inst).is_empty());
    let default_ks = inst.default_keyswitch.ok_or("missing default_keyswitch")?;
    assert_eq!(default_ks, 24);

    // Helper: count active attack zones matching `(key, vel=100, ks=default_ks, rr_step=0)`.
    let matching_groups = |key: u8, ks: u8, rr_step: u8| -> Vec<&str> {
        inst.groups
            .iter()
            .filter(|g| !g.muted && g.trigger == ir::Trigger::Attack)
            .filter(|g| {
                g.start.iter().all(|(_, rule)| match rule {
                    ir::StartRule::Keyswitch { range } => range.contains(&ks),
                    ir::StartRule::RoundRobin {
                        scope,
                        position,
                        length,
                        ..
                    } => {
                        assert_eq!(
                            *scope,
                            ir::RrScope::Key,
                            "RR must use RrScope::Key so ZoneRules::apply preserves position"
                        );
                        (rr_step % (*length).max(1)) == *position
                    }
                    _ => true,
                })
            })
            .filter(|g| {
                g.zones
                    .iter()
                    .any(|z| z.keys.contains(&key) && z.velocities.contains(&100))
            })
            .map(|g| g.name.as_str())
            .collect()
    };

    // 1. Every playable note 40..=84 fires EXACTLY ONE Sus string under default Sustain keyswitch,
    //    and ZERO FR1..FR6, Hit*, Pre, Str*, Scr*, PH*, or Pop* groups!
    for key in 40u8..=84 {
        let hits = matching_groups(key, default_ks, 0);
        assert_eq!(
            hits.len(),
            1,
            "note {key} under default Sustain must trigger exactly 1 voice, got {hits:?}"
        );
        let expected_string = if key >= 64 {
            "Sus1"
        } else if key >= 59 {
            "Sus2"
        } else if key >= 55 {
            "Sus3"
        } else if key >= 50 {
            "Sus4"
        } else if key >= 45 {
            "Sus5"
        } else {
            "Sus6"
        };
        let first_hit = hits.first().copied().ok_or("missing expected hit")?;
        assert!(
            first_hit.contains(expected_string),
            "note {key} expected {expected_string}, got {first_hit:?}"
        );
    }

    // 2. Round-robin on Sus2 (note 60) alternates cleanly between Sus2#1 and Sus2#2.
    assert_eq!(matching_groups(60, default_ks, 0), vec!["AGTest:Sus2#1"]);
    assert_eq!(matching_groups(60, default_ks, 1), vec!["AGTest:Sus2#2"]);

    // 3. PinchHarmonic and Pop only fire when their dedicated keyswitches are selected,
    //    and each still selects only a single string (string 2 for MIDI 60).
    let ph_ks = default_ks + KeyswitchSlot::PinchHarmonic.offset();
    let pop_ks = default_ks + KeyswitchSlot::Pop.offset();
    assert_eq!(matching_groups(60, ph_ks, 0), vec!["AGTest:PH2"]);
    assert_eq!(matching_groups(60, pop_ks, 0), vec!["AGTest:Pop2"]);

    // 4. FR1..FR6 and all other FX groups sit strictly above the playable range (>= 89)
    //    and FR1..FR6 occupy 6 distinct non-stacking keys.
    let mut fr_keys = std::collections::BTreeSet::new();
    for g in &inst.groups {
        if g.name.contains(":FR") {
            for z in &g.zones {
                assert!(
                    *z.keys.start() >= 89,
                    "{} must be mapped >= 89, got {:?}",
                    g.name,
                    z.keys
                );
                assert_eq!(z.keys.start(), z.keys.end());
                fr_keys.insert(*z.keys.start());
            }
        }
    }
    assert_eq!(
        fr_keys.len(),
        6,
        "FR1..FR6 must map to 6 distinct high-octave FX keys, got {fr_keys:?}"
    );

    // 5. No FX/noise keyswitch expands the low keyswitch span into the playable fretboard.
    for g in &inst.groups {
        for (_, rule) in &g.start {
            if let ir::StartRule::Keyswitch { range } = rule {
                assert!(
                    *range.end() < 40,
                    "keyswitch {:?} in {} collides with playable guitar range",
                    range,
                    g.name
                );
            }
        }
    }

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn exclusive_playing_mode_libraries_mute_siblings_and_balance_multi_pickups() -> TestResult {
    let dir_modes = make_temp_dir("playing_modes")?;
    let ascf_path = dir_modes.join("AG_Sus1.ascf");
    let block = encode_aswv_block(1, &[vec![100_000], vec![200_000]]);
    fs::write(&ascf_path, &block)?;

    let make_xml = |db_name: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<DBConfigs DBName="{db_name}">
  <SampleConfigs>
    <sample SampleID="1" GroupName="Sus1" CompactFileName="AG_Sus1.ascf" Offset="0" RootNote="64" NoteRangeLeft="64" NoteRangeRight="64" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="0" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
  </SampleConfigs>
  <GroupConfigs><group GroupID="75" Name="Sus1" Attack="0" Decay="0" Sustain="0" Release="0.05"/></GroupConfigs>
  <CycleConfigs/>
  <CompactConfigs CompactFileName1="AG_Sus1.ascf"/>
</DBConfigs>"#
        )
    };

    for db in ["AGMFg", "AGMPk", "AGMSt"] {
        fs::write(
            dir_modes.join(format!("{db}_DBConfig.cf")),
            juce_b64::encode(make_xml(db).as_bytes()),
        )?;
    }

    let inst_modes = kontra_format_ample::load(&dir_modes)?;
    assert_eq!(inst_modes.buses.len(), 3);
    let active_buses: Vec<&str> = inst_modes
        .buses
        .iter()
        .filter(|b| !b.muted)
        .map(|b| b.name.as_str())
        .collect();
    assert_eq!(
        active_buses.len(),
        1,
        "only one playing-mode library (Pick/Finger/Strum) should be unmuted, got {active_buses:?}"
    );
    let first_bus = active_buses
        .first()
        .copied()
        .ok_or("missing active playing-mode bus")?;
    assert!(first_bus.contains("AGMPk"));
    let active_groups: Vec<&str> = inst_modes
        .groups
        .iter()
        .filter(|g| !g.muted)
        .map(|g| g.name.as_str())
        .collect();
    assert_eq!(active_groups, vec!["AGMPk:Sus1"]);
    let _ = fs::remove_dir_all(&dir_modes);

    // Multi-pickup directory (Bridge + Neck) activates Bridge by default and mutes Neck
    // to prevent phasey dual-DI summation on dry loads while exposing both buses in mixer.
    let dir_pickups = make_temp_dir("multi_pickups")?;
    fs::write(dir_pickups.join("AG_Sus1.ascf"), &block)?;
    for db in ["AGVCBg", "AGVCNk"] {
        fs::write(
            dir_pickups.join(format!("{db}_DBConfig.cf")),
            juce_b64::encode(make_xml(db).as_bytes()),
        )?;
    }
    let inst_pickups = kontra_format_ample::load(&dir_pickups)?;
    assert_eq!(inst_pickups.buses.len(), 2);
    let bg = inst_pickups
        .buses
        .iter()
        .find(|b| b.name.contains("AGVCBg"))
        .ok_or("missing AGVCBg bus")?;
    let nk = inst_pickups
        .buses
        .iter()
        .find(|b| b.name.contains("AGVCNk"))
        .ok_or("missing AGVCNk bus")?;
    assert!(!bg.muted, "Bridge pickup must be active by default");
    assert!(nk.muted, "Neck pickup must default to muted on dry load");
    assert!(bg.volume_db.abs() < 0.05);
    for (clicked, pickup, muted) in [
        ("Bg", None, [false, true]),
        ("Nk", None, [true, false]),
        ("Nk", Some("bridge"), [false, true]),
        ("Bg", Some("neck"), [true, false]),
        ("Nk", Some("both"), [false, false]),
    ] {
        let opts = kontra_format_ample::translate::TranslateOptions {
            pickup: pickup.map(str::to_owned),
            ..Default::default()
        };
        let inst = kontra_format_ample::load_dbconfig(
            &dir_pickups.join(format!("AGVC{clicked}_DBConfig.cf")),
            &opts,
            &mut Notes::default(),
        )?;
        for (name, expected) in ["AGVCBg", "AGVCNk"].into_iter().zip(muted) {
            let bus = inst
                .buses
                .iter()
                .find(|b| b.name.contains(name))
                .ok_or("missing pickup")?;
            assert_eq!(bus.muted, expected, "{clicked} {pickup:?} {name}");
        }
    }
    let _ = fs::remove_dir_all(&dir_pickups);
    Ok(())
}

#[test]
fn parse_real_agmstate_aag_state_xml_units_eq_delay_reverb_mechanics_and_chords() -> TestResult {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<AAG_STATE Name="Default" Ver="3.7.0" Author="Ample Sound" Category="Folk" Type="Rhythm" Lib="Finger">
  <Parameter Name="M-Mic 1 Vol" Value="1"/>
  <Parameter Name="M-Mic 2 Vol" Value="0.5"/>
  <Parameter Name="M-Master Vol" Value="0.5"/>
  <Parameter Name="M-Pan" Value="20"/>
  <Parameter Name="M-Width" Value="75"/>
  <Parameter Name="M-Doubling Tog" Value="1"/>
  <Parameter Name="M-Doubling Wid" Value="25"/>
  <Parameter Name="M-Rel Gain" Value="0.5"/>
  <Parameter Name="M-Res Gain" Value="1.25"/>
  <Parameter Name="M-FA Gain" Value="0.8"/>
  <Parameter Name="M-FR Gain" Value="0.6"/>
  <Parameter Name="M-Fret Sound" Value="1"/>
  <Parameter Name="M-Capo" Value="2"/>
  <Parameter Name="M-Vibrato" Value="0.04"/>
  <Parameter Name="S-Strum Toggle" Value="1"/>
  <Parameter Name="S-Strum Time" Value="29"/>
  <Parameter Name="S-Stroke Vol" Value="0.9"/>
  <Parameter Name="FX-Bypassed" Value="1"/>
  <Parameter Name="FX-Comp-Toggle" Value="-1"/>
  <Parameter Name="FX-EQ-Toggle" Value="1"/>
  <Parameter Name="FX-EQ-Activated1" Value="1"/>
  <Parameter Name="FX-EQ-Enabled1" Value="1"/>
  <Parameter Name="FX-EQ-FilterType1" Value="0"/>
  <Parameter Name="FX-EQ-Freq1" Value="120"/>
  <Parameter Name="FX-EQ-Q1" Value="1"/>
  <Parameter Name="FX-EQ-Gain1" Value="0"/>
  <Parameter Name="FX-EQ-Activated2" Value="1"/>
  <Parameter Name="FX-EQ-Enabled2" Value="1"/>
  <Parameter Name="FX-EQ-FilterType2" Value="2"/>
  <Parameter Name="FX-EQ-Freq2" Value="180"/>
  <Parameter Name="FX-EQ-Q2" Value="1.5"/>
  <Parameter Name="FX-EQ-Gain2" Value="-3"/>
  <Parameter Name="FX-EQ-Activated3" Value="1"/>
  <Parameter Name="FX-EQ-Enabled3" Value="1"/>
  <Parameter Name="FX-EQ-FilterType3" Value="4"/>
  <Parameter Name="FX-EQ-Freq3" Value="6000"/>
  <Parameter Name="FX-EQ-Q3" Value="1"/>
  <Parameter Name="FX-EQ-Gain3" Value="0"/>
  <Parameter Name="FX-EQ-Activated4" Value="-1"/>
  <Parameter Name="FX-Delay-Toggle" Value="1"/>
  <Parameter Name="FX-Delay-Grid" Value="4"/>
  <Parameter Name="FX-Delay-BPM" Value="120"/>
  <Parameter Name="FX-Delay-BPMSync" Value="1"/>
  <Parameter Name="FX-Delay-Send" Value="-12"/>
  <Parameter Name="FX-Delay-Activated1" Value="1"/>
  <Parameter Name="FX-Delay-Enabled1" Value="1"/>
  <Parameter Name="FX-Delay-Time1" Value="2"/>
  <Parameter Name="FX-Delay-Feedback1" Value="30"/>
  <Parameter Name="FX-Delay-Pan1" Value="-30"/>
  <Parameter Name="FX-Delay-Activated2" Value="1"/>
  <Parameter Name="FX-Delay-Enabled2" Value="1"/>
  <Parameter Name="FX-Delay-Time2" Value="3"/>
  <Parameter Name="FX-Delay-Feedback2" Value="25"/>
  <Parameter Name="FX-Delay-Pan2" Value="30"/>
  <Parameter Name="FX-Reverb-Toggle" Value="1"/>
  <Parameter Name="FX-Reverb-Size" Value="80"/>
  <Parameter Name="FX-Reverb-Send" Value="-6"/>
  <Parameter Name="FX-Reverb-IRType" Value="3"/>
  <Chords Name="Default">
    <Chord ID="1" Root="C" Type="Maj" Pos="1">
      <String ID="6" Fret="-1"/>
      <String ID="5" Fret="3"/>
      <String ID="4" Fret="2"/>
      <String ID="3" Fret="0"/>
      <String ID="2" Fret="1"/>
      <String ID="1" Fret="0"/>
    </Chord>
  </Chords>
</AAG_STATE>"#;

    assert!(preset::looks_like_preset(xml.as_bytes()));
    let p = preset::parse_xml(xml)?;
    assert_eq!(p.name, "Default");
    assert_eq!(p.lib_mode.as_deref(), Some("Finger"));
    // Linear gain 0.5 -> ~ -6.0206 dB (NOT +0.5 dB!).
    assert!((p.master_volume_db - (-6.0206)).abs() < 0.05);
    assert!((p.mic1_gain - 1.0).abs() < 1e-4);
    assert!((p.mic2_gain - 0.5).abs() < 1e-4);
    assert!((p.mic_gains_db["M-Mic 2 Vol"] - (-6.0206)).abs() < 0.05);
    assert!((p.master_pan - 0.2).abs() < 1e-4);
    assert!((p.stereo_width - 0.75).abs() < 1e-4);
    assert!(p.doubling_enabled);
    assert!((p.doubling_width - 0.5).abs() < 1e-4);
    assert_eq!(p.capo_semitones, 2);
    assert!((p.release_gain - 0.5).abs() < 1e-4);
    assert!((p.resonance_gain - 1.25).abs() < 1e-4);
    assert!((p.attack_gain - 0.8).abs() < 1e-4);
    assert!((p.fret_noise_gain - 0.6).abs() < 1e-4);
    assert!(p.fret_sound_enabled);
    assert!((p.vibrato_depth - 0.04).abs() < 1e-4);
    assert!(p.strum_enabled);
    assert!((p.strum_time_ms - 29.0).abs() < 1e-4);
    assert!((p.stroke_vol - 0.9).abs() < 1e-4);
    assert!(p.fx_enabled);

    // 8-band EQ: 3 active bands (HP, Peak, LP), band 4 inactive (-1).
    assert!(p.eq_enabled);
    assert_eq!(p.eq_bands.len(), 3);
    assert_eq!(p.eq_bands[0].shape, ir::Shape::HighPass);
    assert_eq!(p.eq_bands[1].shape, ir::Shape::Peak);
    assert!((p.eq_bands[1].gain_db - (-3.0)).abs() < 1e-4);
    assert_eq!(p.eq_bands[2].shape, ir::Shape::LowPass);

    // 6-tap Delay with dB send (-12 dB -> ~0.2512).
    let dly = p.delay.as_ref().ok_or("missing delay")?;
    assert!(dly.enabled);
    assert!(dly.bpm_sync);
    assert!((dly.beats - 0.5).abs() < 1e-4);
    assert!((dly.feedback - 0.3).abs() < 1e-4);
    assert!((dly.send - 0.2512).abs() < 0.01);
    assert_eq!(dly.taps.len(), 2);

    // Reverb with % size and dB send (-6 dB -> ~0.5012).
    let rev = p.reverb.as_ref().ok_or("missing reverb")?;
    assert!(rev.enabled);
    assert!((rev.size - 0.8).abs() < 1e-4);
    assert!((rev.send - 0.5012).abs() < 0.01);

    // `<Chords>` voicing parsed cleanly.
    assert_eq!(p.chords.len(), 1);
    assert_eq!(p.chords[0].root, "C");
    assert_eq!(p.chords[0].chord_type, "Maj");
    assert_eq!(&p.chords[0].frets[..6], &[0, 1, 0, 2, 3, -1]);

    // `FX-Bypassed = -1` must suppress FX inserts/sends.
    let bypassed_xml = xml.replace(
        r#"<Parameter Name="FX-Bypassed" Value="1"/>"#,
        r#"<Parameter Name="FX-Bypassed" Value="-1"/>"#,
    );
    let bp = preset::parse_xml(&bypassed_xml)?;
    assert!(!bp.fx_enabled);
    let mut inst = ir::Instrument::DEFAULT;
    preset::apply_fx(&bp, &mut inst);
    assert!(inst.inserts.is_empty());
    assert!(inst.sends.is_empty());
    Ok(())
}

#[test]
fn parse_real_agvcstate_and_amhstate_amps_pedals_cabinet_and_nine_string_tuning() -> TestResult {
    let agvc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<AEG_STATE Name="Children of the Sea" Lib="Neck">
  <Parameter Name="M-Master Vol" Value="0.8"/>
  <Parameter Name="FX-Bypassed" Value="1"/>
  <Parameter Name="AMP-Enabled" Value="1"/>
  <Parameter Name="AMP-Type-Index" Value="Metal Treble"/>
  <Parameter Name="AMP-Triple-ChannelIndex" Value="2"/>
  <Parameter Name="AMP-Triple-Ch3-Gain" Value="9"/>
  <Parameter Name="AMP-Triple-Ch3-Master" Value="6"/>
  <Parameter Name="AMP-Triple-Ch3-Bass" Value="6"/>
  <Parameter Name="AMP-Triple-Ch3-Mid" Value="3.5"/>
  <Parameter Name="AMP-Triple-Ch3-Treble" Value="7.5"/>
  <Parameter Name="AMP-Triple-Ch3-Presence" Value="8"/>
  <Parameter Name="AMP-Triple-PreODEnabled" Value="1"/>
  <Parameter Name="AMP-Triple-PreODType" Value="bossHm2"/>
  <Parameter Name="Pedal-HM2-Dist" Value="10"/>
  <Parameter Name="Pedal-HM2-Level" Value="6"/>
  <Parameter Name="AMP-Cabinet Type Index" Value="4x12-60B"/>
  <Parameter Name="AMP-Cabinet Mute" Value="-1"/>
  <Parameter Name="AMP-Cabinet Master" Value="0.9"/>
  <Parameter Name="AMP-Cabinet Mic1 Index" Value="Dyn57"/>
  <Parameter Name="AMP-Cabinet Mic1 Gain" Value="1"/>
  <Parameter Name="AMP-Cabinet Mic1 Mute" Value="-1"/>
  <Parameter Name="AMP-Cabinet Mic2 Index" Value="Con414s"/>
  <Parameter Name="AMP-Cabinet Mic2 Gain" Value="0.5"/>
  <Parameter Name="AMP-Cabinet Mic2 Mute" Value="-1"/>
  <Parameter Name="AMP-Cabinet Room Gain" Value="0.75"/>
  <Parameter Name="AMP-Cabinet Room Mute" Value="1"/>
  <Parameter Name="AMP-Cabinet DI Gain" Value="0.5"/>
  <Parameter Name="AMP-Cabinet DI Mute" Value="1"/>
  <Parameter Name="Str 1 Tuner" Value="-2"/>
  <Parameter Name="Str 2 Tuner" Value="-2"/>
  <Parameter Name="Str 3 Tuner" Value="-2"/>
  <Parameter Name="Str 4 Tuner" Value="-2"/>
  <Parameter Name="Str 5 Tuner" Value="-2"/>
  <Parameter Name="Str 6 Tuner" Value="-2"/>
</AEG_STATE>"#;

    let agvc = preset::parse_xml(agvc_xml)?;
    let amp = agvc.amp.as_ref().ok_or("missing AGVC amp")?;
    assert!(amp.enabled);
    assert_eq!(amp.voicing, preset::AmpModel::Lead);
    assert_eq!(amp.model_name, "Metal Treble");
    assert_eq!(amp.channel, 2);
    assert!((amp.gain - 0.9).abs() < 1e-4);
    assert!(amp.overdrive);
    let pedal = amp.pedal.as_ref().ok_or("missing HM2 pedal")?;
    assert_eq!(pedal.kind, "HM2");
    assert!((pedal.drive - 1.0).abs() < 1e-4);
    let cab = agvc.cabinet.as_ref().ok_or("missing cabinet")?;
    assert!(cab.enabled);
    assert_eq!(cab.model_name, "4x12-60B");
    assert_eq!(cab.mic1.model_name, "Dyn57");
    assert!(cab.room.mute);
    assert!(cab.di.mute);
    assert_eq!(&agvc.string_tuners[..6], &[-2, -2, -2, -2, -2, -2]);

    let amh_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<AMG_STATE Name="Wind" Lib="Bridge">
  <Parameter Name="M-Master Vol" Value="0.9"/>
  <Parameter Name="FX-Bypassed" Value="1"/>
  <Parameter Name="AMP-Enabled" Value="1"/>
  <Parameter Name="AMP-Type-Index" Value="Mesa Double"/>
  <Parameter Name="AMP-Double-ChannelIndex" Value="1"/>
  <Parameter Name="AMP-Double-Ch2-Gain" Value="8"/>
  <Parameter Name="AMP-Double-Ch2-Master" Value="5"/>
  <Parameter Name="AMP-Double-PreODEnabled" Value="1"/>
  <Parameter Name="AMP-Double-PreODType" Value="3"/>
  <Parameter Name="Pedal-MT2-Dist" Value="8.5"/>
  <Parameter Name="Pedal-MT2-Level" Value="5"/>
  <Parameter Name="AMP-Cabinet Type Index" Value="4x12-Ri"/>
  <Parameter Name="AMP-Cabinet Mute" Value="-1"/>
  <Parameter Name="Str 7 Tuner" Value="-2"/>
  <Parameter Name="Str 8 Tuner" Value="-1"/>
  <Parameter Name="Str 9 Tuner" Value="-2"/>
  <Parameter Name="Open String 7" Value="1"/>
  <Parameter Name="Open String 8" Value="0"/>
  <Parameter Name="Open String 9" Value="1"/>
</AMG_STATE>"#;

    let amh = preset::parse_xml(amh_xml)?;
    let amh_amp = amh.amp.as_ref().ok_or("missing AMH amp")?;
    assert_eq!(amh_amp.voicing, preset::AmpModel::Modern);
    assert_eq!(amh_amp.channel, 1);
    assert!((amh_amp.gain - 0.8).abs() < 1e-4);
    assert_eq!(amh_amp.pedal.as_ref().map(|p| p.kind.as_str()), Some("MT2"));
    assert_eq!(
        amh.cabinet.as_ref().map(|c| c.model_name.as_str()),
        Some("4x12-Ri")
    );
    assert_eq!(amh.string_tuners, [0, 0, 0, 0, 0, 0, -2, -1, -2]);
    assert!(amh.open_strings[6]);
    assert!(!amh.open_strings[7]);
    assert!(amh.open_strings[8]);
    Ok(())
}

#[test]
fn unified_discovery_play_mode_fret_pos_tuner_and_inst_xml_resolution() -> TestResult {
    let root = make_temp_dir("unified_w10")?;
    let lib_dir = root.join("Libraries").join("AGM_Library");
    let docs_dir = root.join("Documents").join("Ample Sound").join("AGM");
    fs::create_dir_all(&lib_dir)?;
    fs::create_dir_all(docs_dir.join("Configs"))?;
    fs::create_dir_all(docs_dir.join("Presets4"))?;

    let block = encode_aswv_block(1, &[vec![100_000], vec![200_000], vec![300_000], vec![0]]);
    fs::write(lib_dir.join("AGM.ascf"), &block)?;

    // AGMCm holds common noise/release groups (no Sus*).
    let cm_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<DBConfigs DBName="AGMCm">
  <SampleConfigs>
    <sample SampleID="1" GroupName="Rel6" CompactFileName="AGM.ascf" Offset="0" RootNote="40" NoteRangeLeft="40" NoteRangeRight="60" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="0" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
    <sample SampleID="2" GroupName="FR1" CompactFileName="AGM.ascf" Offset="0" RootNote="0" NoteRangeLeft="0" NoteRangeRight="127" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="1" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
  </SampleConfigs>
  <GroupConfigs>
    <group GroupID="0" Name="Rel6" Attack="0" Decay="0" Sustain="0" Release="0.05"/>
    <group GroupID="1" Name="FR1" Attack="0" Decay="0" Sustain="0" Release="0.05"/>
  </GroupConfigs>
  <CycleConfigs/>
  <CompactConfigs CompactFileName1="AGM.ascf"/>
</DBConfigs>"#;
    fs::write(
        lib_dir.join("AGMCm_DBConfig.cf"),
        juce_b64::encode(cm_xml.as_bytes()),
    )?;

    // Playing-mode siblings (Fg/Pk/St) with overlapping 6-string ranges covering MIDI 60.
    let mode_xml = |db: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<DBConfigs DBName="{db}">
  <SampleConfigs>
    <sample SampleID="1" GroupName="Sus2" CompactFileName="AGM.ascf" Offset="0" RootNote="59" NoteRangeLeft="59" NoteRangeRight="79" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="0" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
    <sample SampleID="2" GroupName="Sus3" CompactFileName="AGM.ascf" Offset="0" RootNote="55" NoteRangeLeft="55" NoteRangeRight="75" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="1" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
    <sample SampleID="3" GroupName="Sus6" CompactFileName="AGM.ascf" Offset="0" RootNote="40" NoteRangeLeft="40" NoteRangeRight="60" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="2" Cycle="1" IsDounblingEnabled="0" IsTuningEnabled="0"/>
  </SampleConfigs>
  <GroupConfigs>
    <group GroupID="75" Name="Sus2" Attack="0" Decay="0" Sustain="0" Release="0.05"/>
    <group GroupID="76" Name="Sus3" Attack="0" Decay="0" Sustain="0" Release="0.05"/>
    <group GroupID="77" Name="Sus6" Attack="0" Decay="0" Sustain="0" Release="0.05"/>
  </GroupConfigs>
  <CycleConfigs/>
  <CompactConfigs CompactFileName1="AGM.ascf"/>
</DBConfigs>"#
        )
    };
    for db in ["AGMFg", "AGMPk", "AGMSt"] {
        fs::write(
            lib_dir.join(format!("{db}_DBConfig.cf")),
            juce_b64::encode(mode_xml(db).as_bytes()),
        )?;
    }

    // 1. Scan emits ONE unified entry for AGM_Library (never exposing AGMCm_DBConfig).
    let mut collector = ScanCollector::default();
    Ample.scan(&root.join("Libraries"), &mut collector)?;
    assert_eq!(collector.entries.len(), 1);
    assert_eq!(collector.entries[0].name, "AGM");
    assert!(
        !collector.entries[0]
            .path
            .to_string_lossy()
            .contains("AGMCm")
    );

    // 2. Loading AGMCm_DBConfig directly still yields a playable unified instrument (not noise-only).
    let cm_inst = kontra_format_ample::load(&lib_dir.join("AGMCm_DBConfig.cf"))?;
    assert!(
        cm_inst
            .groups
            .iter()
            .any(|g| !g.muted && g.name.contains(":Sus"))
    );

    // 3. `play_mode`, `fret_pos`, `str_6_tuner`, `rel_gain`, `fret_sound` overrides work!
    let mut opts = LoadOptions::default();
    opts.overrides.insert("play_mode".into(), "st".into());
    opts.overrides.insert("fret_pos".into(), "5".into());
    opts.overrides.insert("str_6_tuner".into(), "-2".into());
    opts.overrides.insert("rel_gain".into(), "0.5".into());
    opts.overrides.insert("fret_sound".into(), "0".into());

    let mut notes = Notes::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Ample.load(&EntryRef::new(&lib_dir), &mut cx)?;
    assert!(ir::validate(&inst).is_empty());

    // `play_mode=st` unmutes AGMSt ("Strum") and mutes AGMFg / AGMPk.
    assert!(
        inst.buses
            .iter()
            .any(|b| !b.muted && b.name.contains("Strum (AGMSt)"))
    );
    assert!(
        inst.buses
            .iter()
            .any(|b| b.muted && b.name.contains("AGMPk"))
    );
    assert!(
        inst.buses
            .iter()
            .any(|b| b.muted && b.name.contains("AGMFg"))
    );

    // `fret_pos=5`: MIDI 60 belongs to Sus3 (fret 5) instead of Sus2 (fret 1)!
    let sus3 = inst
        .groups
        .iter()
        .find(|g| g.name == "AGMSt:Sus3")
        .ok_or("missing AGMSt:Sus3")?;
    assert!(
        sus3.zones.iter().any(|z| z.keys.contains(&60)),
        "fret_pos=5 must assign MIDI 60 to Sus3"
    );

    // `str_6_tuner=-2`: String 6 low key shifts 40 -> 38 while root remains 40 (true Drop D!).
    let sus6 = inst
        .groups
        .iter()
        .find(|g| g.name == "AGMSt:Sus6")
        .ok_or("missing AGMSt:Sus6")?;
    assert!(
        sus6.zones
            .iter()
            .any(|z| *z.keys.start() == 38 && z.root == 40),
        "str_6_tuner=-2 must map key 38 with root 40, got {:?}",
        sus6.zones
    );

    // `rel_gain=0.5` trims Rel6 by ~ -6.02 dB below its -16 dB musical base (`-6 - 10 - 6.02 = -22.02 dB`);
    // `fret_sound=0` mutes FR1!
    let rel6 = inst
        .groups
        .iter()
        .find(|g| g.name == "AGMCm:Rel6")
        .ok_or("missing AGMCm:Rel6")?;
    assert!((rel6.volume_db - (-22.0206)).abs() < 0.05);
    let fr1 = inst
        .groups
        .iter()
        .find(|g| g.name == "AGMCm:FR1")
        .ok_or("missing AGMCm:FR1")?;
    assert!(fr1.muted, "fret_sound=0 must mute FR1");

    // 4. `.agmstate` inside `Documents/Ample Sound/AGM/Presets4/` resolves via sibling `AGM_inst.xml`!
    fs::write(
        docs_dir.join("Configs").join("AGM_inst.xml"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<PROPERTIES><VALUE name="InstDir" val="Z:\FakeDrive\Libraries\Ample\AGM_Library"/></PROPERTIES>"#,
    )?;
    let agmstate_path = docs_dir.join("Presets4").join("Finger Folk.agmstate");
    fs::write(
        &agmstate_path,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<AAG_STATE Name="Finger Folk" Lib="Finger">
  <Parameter Name="M-Master Vol" Value="1"/>
  <Parameter Name="FX-Bypassed" Value="1"/>
  <Parameter Name="FX-Reverb-Toggle" Value="1"/>
  <Parameter Name="FX-Reverb-Send" Value="-12"/>
</AAG_STATE>"#,
    )?;

    assert!(kontra_format_ample::is_ample_preset_ext(&agmstate_path));
    let mut reg = Registry::new();
    reg.register(Ample);
    let (_, conf) = reg
        .sniff_file(&agmstate_path)?
        .ok_or("agmstate sniff failed")?;
    assert_eq!(conf, Confidence::Exact);

    let p_opts = LoadOptions::default();
    let mut p_notes = Notes::default();
    let mut p_cx =
        LoadCx::new(&mut p_notes, &p_opts).with_library_roots(vec![root.join("Libraries")]);
    let p_inst = Ample.load(&EntryRef::new(&agmstate_path), &mut p_cx)?;
    assert!(ir::validate(&p_inst).is_empty());
    assert_eq!(p_inst.name, "Finger Folk");
    assert!(!p_inst.samples.is_empty());
    assert!(
        p_inst
            .buses
            .iter()
            .any(|b| !b.muted && b.name.contains("Finger (AGMFg)")),
        "Lib=Finger in .agmstate must activate Finger bus"
    );

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

/// Builds a minimal real-schema `<DBConfigs>` XML document for unit tests.
fn build_db_xml(
    db_name: &str,
    ascf_file: &str,
    entries: &[(&str, u8, u8, u8, u32, u64)],
) -> String {
    // entries: (group_name, root_note, left, right, cycle_1based, offset)
    let mut group_ids: Vec<&str> = Vec::new();
    for &(g, _, _, _, _, _) in entries {
        if !group_ids.contains(&g) {
            group_ids.push(g);
        }
    }
    let mut samples_xml = String::new();
    for (idx, &(g, root, left, right, cyc, off)) in entries.iter().enumerate() {
        let gid = group_ids.iter().position(|&x| x == g).unwrap_or(0);
        samples_xml.push_str(&format!(
            r#"    <sample SampleID="{sid}" GroupName="{g}" RootNote="{root}" NoteRangeLeft="{left}" NoteRangeRight="{right}" VelBottom="1" VelTop="127" VelLayer="0" StartSamplePos="0" EndSamplePos="0" UseLoop="0" LoopStartPos="0" LoopEndPos="0" CueStartPos="0" Tune="0" Gain="1" UseCue="0" CueOffset="0" CueNumFrames="0" CycleGroupID="{gid}" Cycle="{cyc}" IsDounblingEnabled="0" IsTuningEnabled="0" CompactFileName="{ascf_file}" Offset="{off}"/>
"#,
            sid = idx + 1,
        ));
    }
    let mut groups_xml = String::new();
    let mut cycles_xml = String::new();
    for (gid, &g) in group_ids.iter().enumerate() {
        groups_xml.push_str(&format!(
            r#"    <group GroupID="{gid}" Name="{g}" Attack="0.001" Decay="0.5" Sustain="0" Release="0.05"/>
"#
        ));
        let max_cyc = entries
            .iter()
            .filter(|e| e.0 == g)
            .map(|e| e.4)
            .max()
            .unwrap_or(1);
        let first = entries.iter().find(|e| e.0 == g);
        let (root, left, right) = first.map_or((64, 64, 64), |e| (e.1, e.2, e.3));
        cycles_xml.push_str(&format!(
            r#"    <cycle CycleGroupID="{gid}" NumCycles="{max_cyc}" OwnerGroupID="{gid}" RootNote="{root}" NoteRangeL="{left}" NoteRangeR="{right}" VelBottom="1" VelTop="127" VelLayer="0"/>
"#
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<DBConfigs DBName="{db_name}">
  <SampleConfigs>
{samples_xml}  </SampleConfigs>
  <GroupConfigs>
{groups_xml}  </GroupConfigs>
  <CycleConfigs>
{cycles_xml}  </CycleConfigs>
  <CompactConfigs CompactFileName1="{ascf_file}"/>
</DBConfigs>"#
    )
}

#[test]
fn tune_default_xml_parsing_and_zone_tune_application() -> TestResult {
    let dir = make_temp_dir("tune-default")?;
    let lib_dir = dir.join("AGM_Library");
    let tune_dir = lib_dir.join("Tune");
    fs::create_dir_all(&tune_dir)?;

    let frames = vec![vec![2_000_000i32, 2_000_000i32]; 4096];
    let b0 = encode_aswv_block(2, &frames);
    let off1 = b0.len() as u64;
    let mut blob = b0;
    blob.extend_from_slice(&encode_aswv_block(2, &frames));
    fs::write(lib_dir.join("AGMPk_01.ascf"), &blob)?;

    let db_xml = build_db_xml(
        "AGMPk",
        "AGMPk_01.ascf",
        &[("Sus1", 64, 64, 84, 1, 0), ("Sus1", 64, 64, 84, 2, off1)],
    );
    let cf_path = lib_dir.join("AGMPk_DBConfig.cf");
    fs::write(&cf_path, juce_b64::encode(db_xml.as_bytes()))?;

    // Real Tune_Default XML schema: Cycle is 0-based (0 and 1) while DBConfig is 1-based (1 and 2).
    let tune_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Infos>
  <InstDB DBName="AGMPk"/>
  <SampleInfo>
    <sample ID="0" DBName="AGMPk" Articulation="Sus1" RootNote="64" VelLayer="0" Cycle="0" Tune="-42" Gain="1"/>
    <sample ID="1" DBName="AGMPk" Articulation="Sus1" RootNote="64" VelLayer="0" Cycle="1" Tune="28" Gain="1"/>
  </SampleInfo>
</Infos>"#;
    fs::write(tune_dir.join("Tune_Default.AGMPk"), tune_xml)?;

    let map = dbconfig::TuneMap::load_for_db(&lib_dir, "AGMPk", None);
    assert_eq!(map.len(), 2);
    assert_eq!(
        map.entries.get(&("Sus1".to_owned(), 64, 0, 0)).copied(),
        Some(-42.0)
    );
    assert_eq!(
        map.entries.get(&("Sus1".to_owned(), 64, 0, 1)).copied(),
        Some(28.0)
    );

    let opts = LoadOptions::default();
    let mut notes = Notes::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Ample.load(&EntryRef::new(&cf_path), &mut cx)?;
    assert!(ir::validate(&inst).is_empty());

    let mut tunes: Vec<f64> = inst
        .groups
        .iter()
        .filter(|g| g.name.contains("Sus1"))
        .flat_map(|g| g.zones.iter().map(|z| z.tune))
        .collect();
    tunes.sort_by(|a, b| a.total_cmp(b));
    assert_eq!(tunes.len(), 2);
    assert!(
        (tunes[0] - (-0.42)).abs() < 1e-6,
        "expected -0.42 st, got {}",
        tunes[0]
    );
    assert!(
        (tunes[1] - 0.28).abs() < 1e-6,
        "expected +0.28 st, got {}",
        tunes[1]
    );

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn pre_attack_onset_trim_keeps_fa_at_zero_and_trims_sustain_preroll() -> TestResult {
    let dir = make_temp_dir("onset-trim")?;
    let lib_dir = dir.join("AGM_Library");
    fs::create_dir_all(&lib_dir)?;

    // Long (> 8820 frames) realistic sample without attack-*.dat (matches AGM_Library).
    let frames = vec![vec![2_000_000i32, 2_000_000i32]; 16_384];
    let b0 = encode_aswv_block(2, &frames);
    let off1 = b0.len() as u64;
    let mut blob = b0;
    blob.extend_from_slice(&encode_aswv_block(2, &frames));
    fs::write(lib_dir.join("AGMPk_01.ascf"), &blob)?;

    let db_xml = build_db_xml(
        "AGMPk",
        "AGMPk_01.ascf",
        &[("Sus1", 64, 64, 84, 1, 0), ("FA1", 64, 64, 84, 1, off1)],
    );
    let cf_path = lib_dir.join("AGMPk_DBConfig.cf");
    fs::write(&cf_path, juce_b64::encode(db_xml.as_bytes()))?;

    let opts = LoadOptions::default();
    let mut notes = Notes::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Ample.load(&EntryRef::new(&cf_path), &mut cx)?;

    let sus_zone = inst
        .groups
        .iter()
        .find(|g| g.name.contains("Sus1"))
        .and_then(|g| g.zones.first())
        .ok_or("missing Sus1 zone")?;
    let fa_zone = inst
        .groups
        .iter()
        .find(|g| g.name.contains("FA1"))
        .and_then(|g| g.zones.first())
        .ok_or("missing FA1 zone")?;

    assert!(
        sus_zone.start >= 1400,
        "Sus1 must trim pre-attack silence by default M-Start Time (got start={})",
        sus_zone.start
    );
    assert_eq!(
        fa_zone.start, 0,
        "FA (Finger Attack) must stay at frame 0 so it aligns with trimmed Sus1 without flam"
    );

    // Explicitly setting start_time_ms=0 restores full un-trimmed preroll.
    let mut raw_opts = LoadOptions::default();
    raw_opts
        .overrides
        .insert("start_time_ms".to_owned(), "0".to_owned());
    let mut raw_notes = Notes::default();
    let mut raw_cx = LoadCx::new(&mut raw_notes, &raw_opts);
    let raw_inst = Ample.load(&EntryRef::new(&cf_path), &mut raw_cx)?;
    let raw_sus = raw_inst
        .groups
        .iter()
        .find(|g| g.name.contains("Sus1"))
        .and_then(|g| g.zones.first())
        .ok_or("missing raw Sus1")?;
    assert_eq!(raw_sus.start, 0);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn chord_polyphony_keyboard_mode_default_vs_guitar_mono() -> TestResult {
    let dir = make_temp_dir("chord-poly")?;
    let lib_dir = dir.join("AGM_Library");
    fs::create_dir_all(&lib_dir)?;

    let frames = vec![vec![2_000_000i32, 2_000_000i32]; 4096];
    let b0 = encode_aswv_block(2, &frames);
    let step = b0.len() as u64;
    let mut blob = b0.clone();
    blob.extend_from_slice(&b0);
    blob.extend_from_slice(&b0);
    fs::write(lib_dir.join("AGMPk_01.ascf"), &blob)?;

    let db_xml = build_db_xml(
        "AGMPk",
        "AGMPk_01.ascf",
        &[
            ("Sus1", 64, 64, 66, 1, 0),
            ("Sus1", 67, 67, 84, 1, step),
            ("Sus2", 60, 59, 63, 1, step * 2),
        ],
    );
    let cf_path = lib_dir.join("AGMPk_DBConfig.cf");
    fs::write(&cf_path, juce_b64::encode(db_xml.as_bytes()))?;

    // Default Keyboard Mode: polyphonic per-note voice groups so chords like C4-E4-G4 never steal!
    let opts = LoadOptions::default();
    let mut notes = Notes::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Ample.load(&EntryRef::new(&cf_path), &mut cx)?;
    let sus1 = inst
        .groups
        .iter()
        .find(|g| g.name.contains("Sus1"))
        .ok_or("missing Sus1")?;
    let vg = inst
        .voice_groups
        .get(sus1.voice_group.ok_or("missing voice_group")?)
        .ok_or("missing vg entry")?;
    assert!(
        vg.voices >= 6 && vg.per_note && vg.per_key == Some(1),
        "default Keyboard Mode must allow polyphonic chords on same string: {vg:?}"
    );

    // Explicit `play_style=guitar`: monophonic per-string voice group.
    let mut g_opts = LoadOptions::default();
    g_opts
        .overrides
        .insert("play_style".to_owned(), "guitar".to_owned());
    let mut g_notes = Notes::default();
    let mut g_cx = LoadCx::new(&mut g_notes, &g_opts);
    let g_inst = Ample.load(&EntryRef::new(&cf_path), &mut g_cx)?;
    let g_sus1 = g_inst
        .groups
        .iter()
        .find(|g| g.name.contains("Sus1"))
        .ok_or("missing guitar Sus1")?;
    let g_vg = g_inst
        .voice_groups
        .get(g_sus1.voice_group.ok_or("missing guitar vg")?)
        .ok_or("missing guitar vg entry")?;
    assert_eq!(g_vg.voices, 1);
    assert!(!g_vg.per_note);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn keyswitch_articulations_never_self_steal_and_pop_is_disjoint() -> TestResult {
    let dir = make_temp_dir("ks-disjoint")?;
    let lib_dir = dir.join("AGVC_Library");
    fs::create_dir_all(&lib_dir)?;

    let frames = vec![vec![2_000_000i32]; 4096];
    let block = encode_aswv_block(1, &frames);
    let step = block.len() as u64;
    let arts = [
        "Sus1", "NH1", "PM1", "SI1", "SO1", "SD1", "SU1", "HO1", "PO1", "HOM1", "POM1", "Pop1",
        "SG1", "PH1",
    ];
    let mut blob = Vec::new();
    let mut entries = Vec::new();
    for (idx, &name) in arts.iter().enumerate() {
        blob.extend_from_slice(&block);
        entries.push((name, 64u8, 64u8, 84u8, 1u32, (idx as u64) * step));
    }
    fs::write(lib_dir.join("AGVCBg_01.ascf"), &blob)?;

    let db_xml = build_db_xml("AGVCBg", "AGVCBg_01.ascf", &entries);
    let cf_path = lib_dir.join("AGVCBg_DBConfig.cf");
    fs::write(&cf_path, juce_b64::encode(db_xml.as_bytes()))?;

    let opts = LoadOptions::default();
    let mut notes = Notes::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Ample.load(&EntryRef::new(&cf_path), &mut cx)?;

    // Check every keyswitch + velocity combination (key=64, vel=1..=127) triggers at most 1 group!
    for ks in 24u8..39 {
        for vel in [1u8, 40, 64, 65, 100, 127] {
            let matching: Vec<&str> = inst
                .groups
                .iter()
                .filter(|g| !g.muted && g.trigger == ir::Trigger::Attack)
                .filter(|g| {
                    g.start.iter().any(|(_, rule)| match rule {
                        ir::StartRule::Keyswitch { range } => range.contains(&ks),
                        _ => false,
                    })
                })
                .filter(|g| {
                    g.zones
                        .iter()
                        .any(|z| z.keys.contains(&64) && z.velocities.contains(&vel))
                })
                .map(|g| g.name.as_str())
                .collect();
            assert!(
                matching.len() <= 1,
                "keyswitch {ks} vel {vel} self-steals with multiple competing groups: {matching:?}"
            );
        }
    }

    // Verify SI != SO, SD != SU, HO != PO, and Pop has its own non-colliding keyswitch.
    let ks_of = |suffix: &str| -> u8 {
        inst.groups
            .iter()
            .find(|g| g.name.ends_with(suffix))
            .and_then(|g| {
                g.start.iter().find_map(|(_, r)| match r {
                    ir::StartRule::Keyswitch { range } => Some(*range.start()),
                    _ => None,
                })
            })
            .unwrap_or_else(|| panic!("missing keyswitch for {suffix}"))
    };
    assert_ne!(ks_of(":SI1"), ks_of(":SO1"));
    assert_ne!(ks_of(":SD1"), ks_of(":SU1"));
    assert_ne!(ks_of(":HO1"), ks_of(":PO1"));
    assert_ne!(ks_of(":Pop1"), ks_of(":Sus1"));
    assert_ne!(ks_of(":Pop1"), ks_of(":HO1"));

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn agmcm_common_routing_and_ms_stereo_matrix_balance() -> TestResult {
    let dir = make_temp_dir("agm-ms-matrix")?;
    let lib_dir = dir.join("AGM_Library");
    fs::create_dir_all(&lib_dir)?;

    let frames = vec![vec![2_000_000i32, 0i32]; 4096];
    let blob = encode_aswv_block(2, &frames);
    fs::write(lib_dir.join("AGMCm_01.ascf"), &blob)?;
    fs::write(lib_dir.join("AGMPk_01.ascf"), &blob)?;

    let cm_xml = build_db_xml("AGMCm", "AGMCm_01.ascf", &[("FR1", 64, 64, 84, 1, 0)]);
    let pk_xml = build_db_xml("AGMPk", "AGMPk_01.ascf", &[("Sus1", 64, 64, 84, 1, 0)]);
    fs::write(
        lib_dir.join("AGMCm_DBConfig.cf"),
        juce_b64::encode(cm_xml.as_bytes()),
    )?;
    let pk_cf = lib_dir.join("AGMPk_DBConfig.cf");
    fs::write(&pk_cf, juce_b64::encode(pk_xml.as_bytes()))?;

    let opts = LoadOptions::default();
    let mut notes = Notes::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Ample.load(&EntryRef::new(&pk_cf), &mut cx)?;

    let cm_bus = inst
        .buses
        .iter()
        .find(|b| b.name.contains("AGMCm"))
        .ok_or("missing AGMCm bus")?;
    assert!(
        cm_bus.name.starts_with("Common "),
        "AGMCm must be labeled Common, got {}",
        cm_bus.name
    );

    let pk_bus = inst
        .buses
        .iter()
        .find(|b| b.name.contains("AGMPk"))
        .ok_or("missing AGMPk bus")?;
    let mat = pk_bus
        .inserts
        .iter()
        .flatten()
        .find_map(|fx| match fx.kind {
            ir::EffectKind::Matrix(m) => Some(m),
            _ => None,
        })
        .ok_or("AGMPk bus must carry M/S decoding EffectKind::Matrix")?;

    // Realistic dual-mic acoustic input (Ch0 ~+3.2 dB hotter than Ch1, positively correlated)
    // must decode to balanced L/R within 1 dB, with non-zero stereo separation!
    let ch0 = 1.0_f32;
    let ch1 = 1.0_f32 / 1.45_f32;
    let out_l = mat[0][0] * ch0 + mat[0][1] * ch1;
    let out_r = mat[1][0] * ch0 + mat[1][1] * ch1;
    let lr_db = 20.0 * (out_l.abs() / out_r.abs().max(1e-6)).log10();
    assert!(
        lr_db.abs() < 1.0 && out_l > 0.4,
        "M/S matrix must balance realistic dual-mic L/R within 1 dB (got {lr_db:+.2} dB): {mat:?}"
    );
    // Difference signal (ch0 = +1, ch1 = -1/1.45) must produce opposite-sign stereo width!
    let diff_l = mat[0][0] * ch0 - mat[0][1] * ch1;
    let diff_r = mat[1][0] * ch0 - mat[1][1] * ch1;
    assert!(
        diff_l > 0.1 && diff_r < 0.0 && (diff_l - diff_r) > 0.4,
        "M/S matrix must decode inter-mic difference to stereo width: L={diff_l}, R={diff_r}"
    );

    // Default Stereo insert width must be unity (0.5), NOT 1.0 (which doubled side!).
    let stereo_width = inst
        .inserts
        .iter()
        .flatten()
        .find_map(|fx| match fx.kind {
            ir::EffectKind::Stereo { width, .. } => Some(width),
            _ => None,
        })
        .ok_or("missing master Stereo insert")?;
    assert!(
        (stereo_width - 0.5).abs() < 1e-6,
        "default EffectKind::Stereo width must be unity 0.5, got {stereo_width}"
    );

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn pitch_bend_cc1_vibrato_and_cc11_expression_routes_wired() -> TestResult {
    let dir = make_temp_dir("mod-routes")?;
    let lib_dir = dir.join("AGM_Library");
    fs::create_dir_all(&lib_dir)?;

    let frames = vec![vec![2_000_000i32, 2_000_000i32]; 4096];
    fs::write(lib_dir.join("AGMPk_01.ascf"), encode_aswv_block(2, &frames))?;
    let pk_xml = build_db_xml("AGMPk", "AGMPk_01.ascf", &[("Sus1", 64, 64, 84, 1, 0)]);
    let pk_cf = lib_dir.join("AGMPk_DBConfig.cf");
    fs::write(&pk_cf, juce_b64::encode(pk_xml.as_bytes()))?;

    let mut opts = LoadOptions::default();
    opts.overrides
        .insert("bend_range".to_owned(), "4".to_owned());
    opts.overrides
        .insert("vibrato_depth".to_owned(), "0.5".to_owned());
    let mut notes = Notes::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Ample.load(&EntryRef::new(&pk_cf), &mut cx)?;
    assert!(ir::validate(&inst).is_empty());

    let sus = inst
        .groups
        .iter()
        .find(|g| g.name.contains("Sus1"))
        .ok_or("missing Sus1")?;

    let pb = sus
        .mods
        .iter()
        .find(|m| m.route.source == ir::Source::PitchBend && m.route.target == ir::ParamAddr::Pitch)
        .ok_or("missing PitchBend -> Pitch mod")?;
    assert!(
        (pb.route.span - 4.0).abs() < 1e-6,
        "expected ±4 st PitchBend span, got {}",
        pb.route.span
    );

    assert!(
        !sus.lfos.is_empty(),
        "pitched group must carry a Vibrato LFO"
    );
    let vib = sus
        .mods
        .iter()
        .find(|m| m.route.source == ir::Source::Blend(0) && m.route.target == ir::ParamAddr::Pitch)
        .ok_or("missing Blend(0) -> Pitch vibrato route")?;
    assert!(
        (vib.route.span - 0.5).abs() < 1e-6,
        "vibrato span should be ±0.5 st, got {}",
        vib.route.span
    );
    let has_cc1 = sus.blends.first().is_some_and(|b| {
        b.terms.iter().any(|t| {
            t.input.source == ir::Source::Lfo(0)
                && t.factors
                    .iter()
                    .any(|f| f.input.source == ir::Source::ControllerFrom { cc: 1, start: 0 })
        })
    });
    assert!(
        has_cc1,
        "vibrato blend must multiply Lfo(0) by CC1 Mod Wheel"
    );
    let has_auto_depth = sus.blends.first().is_some_and(|b| {
        b.terms.iter().any(|t| {
            t.input.source == ir::Source::Lfo(0)
                && t.factors.is_empty()
                && (t.amount - 0.5).abs() < 1e-6
        })
    });
    assert!(
        has_auto_depth,
        "vibrato blend must include preset vibrato_depth term"
    );

    let cc11 = sus
        .mods
        .iter()
        .find(|m| {
            m.route.source == ir::Source::ControllerFrom { cc: 11, start: 127 }
                && m.route.target == ir::ParamAddr::Volume
        })
        .ok_or("missing CC11 Expression -> Volume mod")?;
    assert!(!cc11.bypass);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn ram_bloat_skips_muted_layers_and_envelopes_use_preset_release_times() -> TestResult {
    let dir = make_temp_dir("ram-env")?;
    let lib_dir = dir.join("AGM_Library");
    fs::create_dir_all(&lib_dir)?;

    let frames = vec![vec![2_000_000i32, 2_000_000i32]; 4096];
    let blob = encode_aswv_block(2, &frames);
    fs::write(lib_dir.join("AGMPk_01.ascf"), &blob)?;
    fs::write(lib_dir.join("AGMFg_01.ascf"), &blob)?;
    fs::write(lib_dir.join("AGMSt_01.ascf"), &blob)?;

    for (db, file) in [
        ("AGMPk", "AGMPk_01.ascf"),
        ("AGMFg", "AGMFg_01.ascf"),
        ("AGMSt", "AGMSt_01.ascf"),
    ] {
        let xml = build_db_xml(db, file, &[("Sus1", 64, 64, 84, 1, 0)]);
        fs::write(
            lib_dir.join(format!("{db}_DBConfig.cf")),
            juce_b64::encode(xml.as_bytes()),
        )?;
    }

    let opts = LoadOptions::default();
    let mut notes = Notes::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Ample.load(&EntryRef::new(lib_dir.join("AGMPk_DBConfig.cf")), &mut cx)?;

    // Only active Pick sample should be pushed into inst.samples (muted Finger/Strum skipped!).
    assert_eq!(
        inst.samples.len(),
        1,
        "muted AGMFg/AGMSt layers must not inflate inst.samples (got {})",
        inst.samples.len()
    );
    // Default release time should be musical ~200 ms (not choppy 50 ms).
    let sus = inst
        .groups
        .iter()
        .find(|g| g.name.contains("Sus1"))
        .ok_or("missing Sus1")?;
    assert!(
        sus.envelope.release >= 0.19,
        "default Sustain release should be ~200 ms, got {} s",
        sus.envelope.release
    );

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn preset_play_mode_envelope_decay_sustain_pedal_tone_and_multitap_delay() -> TestResult {
    // 1. Multi-tap Delay emits DualDelay preserving L/R times, feedback, volume_db, and width;
    //    Pedal tone shapes Overdrive smooth_hz and mid/bass/treble emits pre-amp tone EQ.
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<AEG_STATE Name="LeadSolo" Lib="Neck">
  <Parameter Name="Play Mode" Value="2"/>
  <Parameter Name="M-Decay Time" Value="350"/>
  <Parameter Name="M-Sustain DB" Value="-6"/>
  <Parameter Name="FX-Bypassed" Value="1"/>
  <Parameter Name="AMP-Enabled" Value="1"/>
  <Parameter Name="AMP-Type-Index" Value="Metal Treble"/>
  <Parameter Name="AMP-Triple-PreODEnabled" Value="1"/>
  <Parameter Name="AMP-Triple-PreODType" Value="MT2"/>
  <Parameter Name="Pedal-MT2-Dist" Value="8"/>
  <Parameter Name="Pedal-MT2-Level" Value="5"/>
  <Parameter Name="Pedal-MT2-Tone" Value="10"/>
  <Parameter Name="Pedal-MT2-Mid" Value="-6"/>
  <Parameter Name="Pedal-MT2-MidFreq" Value="800"/>
  <Parameter Name="FX-Delay-Toggle" Value="1"/>
  <Parameter Name="FX-Delay-Grid" Value="4"/>
  <Parameter Name="FX-Delay-BPM" Value="120"/>
  <Parameter Name="FX-Delay-BPMSync" Value="1"/>
  <Parameter Name="FX-Delay-Send" Value="-6"/>
  <Parameter Name="FX-Delay-Activated1" Value="1"/>
  <Parameter Name="FX-Delay-Enabled1" Value="1"/>
  <Parameter Name="FX-Delay-Time1" Value="2"/>
  <Parameter Name="FX-Delay-Feedback1" Value="30"/>
  <Parameter Name="FX-Delay-Pan1" Value="-40"/>
  <Parameter Name="FX-Delay-VolumeGain1" Value="0"/>
  <Parameter Name="FX-Delay-Activated2" Value="1"/>
  <Parameter Name="FX-Delay-Enabled2" Value="1"/>
  <Parameter Name="FX-Delay-Time2" Value="3"/>
  <Parameter Name="FX-Delay-Feedback2" Value="45"/>
  <Parameter Name="FX-Delay-Pan2" Value="40"/>
  <Parameter Name="FX-Delay-VolumeGain2" Value="-6"/>
</AEG_STATE>"#;
    let p = preset::parse_xml(xml)?;
    assert!(p.play_mode_explicit);
    assert_eq!(p.play_mode_index, 2);

    let mut inst = ir::Instrument::DEFAULT;
    preset::apply_fx(&p, &mut inst);
    // Pre-amp pedal EQ is emitted right after Overdrive when pedal mid/bass/treble is active,
    // and pedal Tone shapes Overdrive::smooth_hz.
    assert!(
        inst.inserts.iter().flatten().any(|fx| matches!(
            &fx.kind,
            ir::EffectKind::Overdrive(od) if od.smooth_hz[2] > 9000.0
        )),
        "expected Overdrive pedal insert with bright tone smooth_hz"
    );
    assert!(
        inst.inserts.iter().flatten().any(|fx| matches!(
            fx.kind,
            ir::EffectKind::Eq(b) if b[1].gain_db < -1.0 && (b[1].hz - 800.0).abs() < 1.0
        )),
        "expected pre-amp pedal Mid EQ insert: {:?}",
        inst.inserts
    );
    // 2 enabled taps emit DualDelay with L=0.5 beat, R=0.75 beat, feedback L=0.30/R=0.45, width=0.80.
    let ir::EffectKind::DualDelay(dd) = &inst.sends[0].as_ref().ok_or("missing delay send")?.kind
    else {
        return Err(format!("expected DualDelay, got {:?}", inst.sends[0]).into());
    };
    assert_eq!(dd.time_l, ir::DelayTime::Beats(0.5));
    assert_eq!(dd.time_r, ir::DelayTime::Beats(0.75));
    assert!((dd.feedback_l - 0.30).abs() < 1e-4);
    assert!((dd.feedback_r - 0.45).abs() < 1e-4);
    assert!((dd.level_l - 1.0).abs() < 1e-4);
    assert!((dd.level_r - 10f32.powf(-6.0 / 20.0)).abs() < 1e-3);
    assert!((dd.width - 0.80).abs() < 1e-4);

    // 2. Load with preset XML: Solo Play Mode (2) sets exclusive + legato monophonic voice groups,
    //    and M-Decay Time (350 ms) / M-Sustain DB (-6 dB) shape Sustain group envelope.
    let dir = make_temp_dir("play-mode-env-parity")?;
    let lib_dir = dir.join("AGMPk");
    fs::create_dir_all(&lib_dir)?;
    let frames = vec![vec![2_000_000i32, 2_000_000i32]; 4096];
    let b0 = encode_aswv_block(2, &frames);
    fs::write(lib_dir.join("AGMPk_01.ascf"), &b0)?;
    let db_xml = build_db_xml("AGMPk", "AGMPk_01.ascf", &[("Sus1", 64, 64, 84, 1, 0)]);
    let cf_path = lib_dir.join("AGMPk_DBConfig.cf");
    fs::write(&cf_path, juce_b64::encode(db_xml.as_bytes()))?;
    let preset_path = lib_dir.join("LeadSolo.aspreset");
    fs::write(&preset_path, xml)?;

    let opts = LoadOptions::default();
    let mut notes = Notes::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let loaded = Ample.load(&EntryRef::new(&preset_path), &mut cx)?;
    let sus = loaded
        .groups
        .iter()
        .find(|g| g.name.contains("Sus1"))
        .ok_or("missing Sus1")?;
    let vg = loaded
        .voice_groups
        .get(sus.voice_group.ok_or("missing voice_group")?)
        .ok_or("missing vg")?;
    assert_eq!(vg.voices, 1);
    assert!(vg.legato);
    assert!(vg.exclusive.is_some());
    assert!(
        (sus.envelope.decay - 0.35).abs() < 1e-4,
        "{:?}",
        sus.envelope
    );
    assert!(
        (sus.envelope.sustain - 10f32.powf(-6.0 / 20.0)).abs() < 1e-3,
        "{:?}",
        sus.envelope
    );

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}
