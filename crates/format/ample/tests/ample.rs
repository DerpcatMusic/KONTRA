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
    assert_eq!(hom.articulation, Articulation::HammerPull);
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
    assert_eq!(sus_zone.start_mod, 512);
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
        7,
        "expected 7 DBConfig entries across AGM/AGVC/AMH, got {:?}",
        collector.entries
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

    // Multi-pickup directory (Bridge + Neck) keeps both pickups active with equal-level trim.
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
    for b in &inst_pickups.buses {
        assert!(!b.muted);
        assert!(
            (b.volume_db - (-6.0206)).abs() < 0.05,
            "dual pickup bus {} expected ~-6.02 dB blend trim, got {}",
            b.name,
            b.volume_db
        );
    }
    let _ = fs::remove_dir_all(&dir_pickups);
    Ok(())
}
