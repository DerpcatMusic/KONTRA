//! Integration tests for `kontra-format-hydrogen` (`.h2drumkit` `tar.gz` and
//! loose `drumkit.xml`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::io::Write;
use std::path::Path;

use flate2::Compression;
use flate2::write::GzEncoder;
use kontra_format::{Confidence, EntryRef, Format, LoadCx, LoadOptions, Notes, ScanCollector};
use kontra_format_hydrogen::{Hydrogen, is_hydrogen};
use kontra_ir as ir;

fn pcm16_wav(frames: u32, rate: u32, channels: u16) -> Vec<u8> {
    let bytes_per_frame = u32::from(channels) * 2;
    let data_len = frames * bytes_per_frame;
    let riff_len = 4 + (8 + 16) + (8 + data_len);
    let mut out = Vec::with_capacity((riff_len + 8) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * bytes_per_frame).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..frames {
        let sample = ((i as i32 * 97) % 16_000) as i16;
        for _ in 0..channels {
            out.extend_from_slice(&sample.to_le_bytes());
        }
    }
    out
}

fn write_tar_typed_entry(tar: &mut Vec<u8>, typeflag: u8, name: &str, data: &[u8]) {
    let mut hdr = [0u8; 512];
    let name_bytes = name.as_bytes();
    let take = name_bytes.len().min(100);
    hdr[..take].copy_from_slice(&name_bytes[..take]);
    hdr[100..107].copy_from_slice(b"0000644");
    hdr[108..115].copy_from_slice(b"0000000");
    hdr[116..123].copy_from_slice(b"0000000");
    let octal_size = format!("{:011o}", data.len());
    hdr[124..135].copy_from_slice(octal_size.as_bytes());
    hdr[136..147].copy_from_slice(b"00000000000");
    hdr[148..156].fill(b' ');
    hdr[156] = typeflag;
    hdr[257..263].copy_from_slice(b"ustar\0");
    hdr[263..265].copy_from_slice(b"00");
    let checksum: u32 = hdr.iter().map(|&b| u32::from(b)).sum();
    let chk = format!("{checksum:06o}\0 ");
    hdr[148..156].copy_from_slice(chk.as_bytes());
    tar.extend_from_slice(&hdr);
    tar.extend_from_slice(data);
    let rem = data.len() % 512;
    if rem != 0 {
        tar.resize(tar.len() + (512 - rem), 0);
    }
}

fn write_tar_entry(tar: &mut Vec<u8>, name: &str, data: &[u8]) {
    write_tar_typed_entry(tar, b'0', name, data);
}

fn pax_record(key: &str, val: &str) -> Vec<u8> {
    let body = format!("{key}={val}\n");
    let mut digits = 1usize;
    loop {
        let total = digits + 1 + body.len();
        let actual_digits = total.to_string().len();
        if actual_digits == digits {
            return format!("{total} {body}").into_bytes();
        }
        digits = actual_digits;
    }
}

fn build_h2drumkit_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = Vec::new();
    for &(name, body) in entries {
        write_tar_entry(&mut tar, name, body);
    }
    tar.resize(tar.len() + 1024, 0);
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(&tar).unwrap();
    enc.finish().unwrap()
}

#[test]
fn sniff_and_scan_recognize_h2drumkit_and_loose_drumkit_xml() {
    assert!(is_hydrogen(Path::new("GMkit.h2drumkit")));
    assert!(is_hydrogen(Path::new("Acoustic/drumkit.xml")));
    assert!(!is_hydrogen(Path::new("preset.dspreset")));

    assert_eq!(
        Hydrogen.sniff(Path::new("GMkit.h2drumkit"), &[0x1F, 0x8B, 0x08, 0x00]),
        Confidence::Exact
    );
    assert_eq!(
        Hydrogen.sniff(Path::new("GMkit.h2drumkit"), b""),
        Confidence::Extension
    );
    assert_eq!(
        Hydrogen.sniff(
            Path::new("Acoustic/drumkit.xml"),
            b"<?xml version=\"1.0\"?><drumkit_info><name>Acoustic</name></drumkit_info>"
        ),
        Confidence::Exact
    );
    assert_eq!(
        Hydrogen.sniff(
            Path::new("custom.xml"),
            b"<drumkit_info xmlns=\"http://www.hydrogen-music.org/drumkit\">"
        ),
        Confidence::Header
    );
    assert_eq!(
        Hydrogen.sniff(Path::new("preset.dspreset"), b"<DecentSampler>"),
        Confidence::None
    );

    let dir = std::env::temp_dir().join(format!("kontra-h2-scan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("LooseKit")).unwrap();
    std::fs::write(dir.join("Packed.h2drumkit"), [0x1F, 0x8B]).unwrap();
    std::fs::write(
        dir.join("LooseKit/drumkit.xml"),
        b"<drumkit_info><name>Loose</name></drumkit_info>",
    )
    .unwrap();

    let mut collector = ScanCollector::default();
    Hydrogen.scan(&dir, &mut collector).unwrap();
    let names: Vec<String> = collector.entries.into_iter().map(|e| e.name).collect();
    assert_eq!(names, vec!["Packed".to_owned(), "LooseKit".to_owned()]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn loads_h2drumkit_tar_gz_and_loose_drumkit_xml_with_layers_chokes_filter_adsr_and_pan() {
    let dir = std::env::temp_dir().join(format!("kontra-h2-load-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Loose")).unwrap();

    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<drumkit_info xmlns="http://www.hydrogen-music.org/drumkit">
  <name>GMRockKit</name>
  <instrumentList>
    <instrument>
      <id>0</id>
      <name>Kick</name>
      <volume>0.8</volume>
      <isMuted>false</isMuted>
      <pan>-0.25</pan>
      <gain>1.0</gain>
      <applyVelocity>true</applyVelocity>
      <filterActive>true</filterActive>
      <filterCutoff>0.5</filterCutoff>
      <filterResonance>0.25</filterResonance>
      <Attack>441</Attack>
      <Decay>2205</Decay>
      <Sustain>0.75</Sustain>
      <Release>4410</Release>
      <randomPitchFactor>0.15</randomPitchFactor>
      <muteGroup>-1</muteGroup>
      <midiOutNote>36</midiOutNote>
      <instrumentComponent>
        <component_id>0</component_id>
        <gain>0.5</gain>
        <layer>
          <filename>kick_soft.wav</filename>
          <min>0.0</min>
          <max>0.5</max>
          <gain>0.9</gain>
          <pitch>-0.5</pitch>
        </layer>
        <layer>
          <filename>kick_hard.wav</filename>
          <min>0.5</min>
          <max>1.0</max>
          <gain>1.0</gain>
          <pitch>0.25</pitch>
        </layer>
      </instrumentComponent>
    </instrument>
    <instrument>
      <id>1</id>
      <name>Closed Hat</name>
      <pan_L>1.0</pan_L>
      <pan_R>0.0</pan_R>
      <muteGroup>0</muteGroup>
      <layer>
        <filename>hat_closed.wav</filename>
        <min>0.0</min>
        <max>1.0</max>
      </layer>
    </instrument>
    <instrument>
      <id>2</id>
      <name>Open Hat</name>
      <pan_L>0.0</pan_L>
      <pan_R>1.0</pan_R>
      <muteGroup>0</muteGroup>
      <midiOutNote>46</midiOutNote>
      <layer>
        <filename>hat_open.wav</filename>
        <min>0.0</min>
        <max>1.0</max>
      </layer>
    </instrument>
  </instrumentList>
</drumkit_info>"#;

    let wav_soft = pcm16_wav(512, 44_100, 1);
    let wav_hard = pcm16_wav(1024, 44_100, 2);
    let wav_ch = pcm16_wav(256, 48_000, 1);
    let wav_oh = pcm16_wav(2048, 48_000, 1);
    let archive_bytes = build_h2drumkit_gz(&[
        ("GMRockKit/drumkit.xml", xml),
        ("GMRockKit/kick_soft.wav", &wav_soft),
        ("GMRockKit/kick_hard.wav", &wav_hard),
        ("GMRockKit/hat_closed.wav", &wav_ch),
        ("GMRockKit/hat_open.wav", &wav_oh),
    ]);
    let kit_path = dir.join("GMRockKit.h2drumkit");
    std::fs::write(&kit_path, archive_bytes).unwrap();

    let mut notes = Notes::default();
    let opts = LoadOptions::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Hydrogen.load(&EntryRef::new(&kit_path), &mut cx).unwrap();

    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
    assert_eq!(inst.name, "GMRockKit");
    assert_eq!(inst.groups.len(), 3);
    assert_eq!(inst.samples.len(), 4);
    assert_eq!((inst.samples[0].frames, inst.samples[0].channels), (512, 1));
    assert_eq!(
        (inst.samples[1].frames, inst.samples[1].channels),
        (1024, 2)
    );
    assert!(inst.samples.iter().all(|s| s.offset > 0 && s.len.is_some()));

    let kick = &inst.groups[0];
    assert_eq!(kick.name, "Kick");
    assert!((kick.pan - (-0.25)).abs() < 1e-5);
    assert_eq!(kick.keytrack, 0.0);
    assert!(!kick.one_shot);
    assert!((kick.envelope.attack - 0.01).abs() < 1e-4);
    assert!((kick.envelope.decay - 0.05).abs() < 1e-4);
    assert!((kick.envelope.sustain - 0.75).abs() < 1e-4);
    assert!((kick.envelope.release - 0.1).abs() < 1e-4);
    assert_eq!(kick.inserts.len(), 1);
    assert!(matches!(
        kick.inserts[0].as_ref().map(|e| &e.kind),
        Some(ir::EffectKind::Filter(f)) if f.pass == ir::Pass::Low && f.stages == 1
    ));
    assert_eq!(kick.zones.len(), 2);
    assert_eq!(kick.zones[0].keys, 36..=36);
    assert_eq!(kick.zones[0].velocities, 1..=64);
    assert!((kick.zones[0].tune - (-0.5)).abs() < 1e-6);
    assert_eq!(kick.zones[1].velocities, 65..=127);
    assert!((kick.zones[1].tune - 0.25).abs() < 1e-6);

    let ch = &inst.groups[1];
    let oh = &inst.groups[2];
    assert_eq!(ch.zones[0].keys, 37..=37);
    assert_eq!(oh.zones[0].keys, 46..=46);
    assert!((ch.pan - (-1.0)).abs() < 1e-5);
    assert!((oh.pan - 1.0).abs() < 1e-5);
    let ch_vg = ch.voice_group.expect("closed hat voice group");
    let oh_vg = oh.voice_group.expect("open hat voice group");
    assert_ne!(ch_vg, oh_vg);
    assert_eq!(ch.off_by, vec![oh_vg]);
    assert_eq!(oh.off_by, vec![ch_vg]);

    // Also verify loose `drumkit.xml` loading with unnamespaced Hydrogen 1.x XML.
    std::fs::write(
        dir.join("Loose/drumkit.xml"),
        b"<drumkit_info><name>Loose1x</name><instrumentList><instrument><id>0</id><name>Snare</name><midiOutNote>38</midiOutNote><layer><filename>snare.wav</filename><min>0.0</min><max>1.0</max></layer></instrument></instrumentList></drumkit_info>",
    )
    .unwrap();
    std::fs::write(dir.join("Loose/snare.wav"), &wav_soft).unwrap();
    let loose_inst = Hydrogen
        .load(&EntryRef::new(dir.join("Loose/drumkit.xml")), &mut cx)
        .unwrap();
    assert_eq!(loose_inst.name, "Loose1x");
    assert_eq!(loose_inst.groups.len(), 1);
    assert_eq!(loose_inst.groups[0].zones[0].keys, 38..=38);
    assert_eq!(loose_inst.samples[0].offset, 0);

    let _ = std::fs::remove_file(&inst.samples[0].file);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn loose_drumkit_rejects_drive_prefixed_paths_prefilters_missing_layers_and_respects_subranges() {
    let dir = std::env::temp_dir().join(format!("kontra-h2-hardening-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Kit")).unwrap();
    let wav = pcm16_wav(128, 44_100, 1);
    std::fs::write(dir.join("Kit/valid_a.wav"), &wav).unwrap();
    std::fs::write(dir.join("Kit/valid_b.wav"), &wav).unwrap();
    // Create a folder named `C:` inside `Kit` on Unix to prove `"C:/valid_a.wav"` is rejected
    // rather than resolved inside `Kit/C:/valid_a.wav` or escaping on Windows.
    let _ = std::fs::create_dir_all(dir.join("Kit/C:"));
    let _ = std::fs::write(dir.join("Kit/C:/valid_a.wav"), &wav);

    let xml = br#"<drumkit_info>
      <name>HardenedKit</name>
      <instrumentList>
        <instrument>
          <id>0</id>
          <name>DriveRejected</name>
          <midiOutNote>36</midiOutNote>
          <layer><filename>C:/valid_a.wav</filename><min>0.0</min><max>0.5</max></layer>
          <layer><filename>missing.wav</filename><min>0.0</min><max>0.5</max></layer>
          <layer><filename>valid_a.wav</filename><min>0.0</min><max>1.0</max></layer>
        </instrument>
        <instrument>
          <id>1</id>
          <name>StackedAndSubrange</name>
          <midiOutNote>38</midiOutNote>
          <layer><filename>valid_a.wav</filename><min>0.25</min><max>0.75</max></layer>
          <layer><filename>valid_b.wav</filename><min>0.25</min><max>0.75</max></layer>
        </instrument>
        <instrument>
          <id>2</id>
          <name>InvertedBounds</name>
          <midiOutNote>40</midiOutNote>
          <layer><filename>valid_a.wav</filename><min>0.5</min><max>0.2</max></layer>
        </instrument>
      </instrumentList>
    </drumkit_info>"#;
    let xml_path = dir.join("Kit/drumkit.xml");
    std::fs::write(&xml_path, xml).unwrap();

    let mut notes = Notes::default();
    let opts = LoadOptions::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Hydrogen.load(&EntryRef::new(&xml_path), &mut cx).unwrap();

    assert_eq!(inst.groups.len(), 3);
    // Drive-prefixed and missing layers were filtered BEFORE velocity range partitioning,
    // so `valid_a.wav` (0.0..=1.0) covers the full 1..=127 range with no dead velocity hole.
    assert_eq!(inst.groups[0].zones.len(), 1);
    assert_eq!(inst.groups[0].zones[0].velocities, 1..=127);
    assert!(
        inst.diagnostics
            .iter()
            .any(|d| d.impact == ir::Impact::Broken && d.feature == "invalid sample path")
    );

    // Stacked identical `(0.25, 0.75)` layers share identical `[32..=95]` sub-range spans.
    assert_eq!(inst.groups[1].zones.len(), 2);
    assert_eq!(inst.groups[1].zones[0].velocities, 32..=95);
    assert_eq!(inst.groups[1].zones[1].velocities, 32..=95);

    // Inverted `max < min` (`min=0.5, max=0.2`) clamps `max = 0.5` (`64..=64`).
    assert_eq!(inst.groups[2].zones.len(), 1);
    assert_eq!(inst.groups[2].zones[0].velocities, 64..=64);

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tar_pax_headers_and_oversized_or_excess_entry_limits_are_enforced() {
    let dir = std::env::temp_dir().join(format!("kontra-h2-tar-pax-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let wav = pcm16_wav(64, 44_100, 1);
    let xml = br#"<drumkit_info><name>PaxKit</name><instrumentList><instrument><id>0</id><name>Kick</name><midiOutNote>36</midiOutNote><layer><filename>deep_kick.wav</filename><min>0.0</min><max>1.0</max></layer></instrument></instrumentList></drumkit_info>"#;

    // 1. Valid tar with `b'g'` global PAX header (carrying a comment & global path that must NOT
    //    clobber subsequent entries) + `b'x'` per-entry PAX `path` override.
    let mut tar = Vec::new();
    let mut global_pax = pax_record("comment", "git archive commit\n20 path=Clobber/bad.xml");
    global_pax.extend_from_slice(&pax_record("path", "Clobber/ignored_global"));
    write_tar_typed_entry(&mut tar, b'g', "pax_global_header", &global_pax);
    write_tar_entry(&mut tar, "PaxKit/drumkit.xml", xml);
    let entry_pax = pax_record("path", "PaxKit/deep_kick.wav");
    write_tar_typed_entry(&mut tar, b'x', "PaxHeaders/short", &entry_pax);
    write_tar_entry(&mut tar, "PaxKit/truncated_ustar_name.wav", &wav);
    tar.resize(tar.len() + 1024, 0);

    let valid_tar_path = dir.join("PaxKit.h2drumkit");
    std::fs::write(&valid_tar_path, &tar).unwrap();

    let mut notes = Notes::default();
    let opts = LoadOptions::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = Hydrogen
        .load(&EntryRef::new(&valid_tar_path), &mut cx)
        .unwrap();
    assert_eq!(inst.name, "PaxKit");
    assert_eq!(inst.groups.len(), 1);
    assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);

    // 2. Oversized `b'L'` (> 4096 bytes) returns a clean malformed error.
    let mut bad_l = Vec::new();
    write_tar_typed_entry(&mut bad_l, b'L', "././@LongLink", &vec![b'a'; 5000]);
    write_tar_entry(&mut bad_l, "drumkit.xml", xml);
    bad_l.resize(bad_l.len() + 1024, 0);
    let bad_l_path = dir.join("OversizedL.h2drumkit");
    std::fs::write(&bad_l_path, &bad_l).unwrap();
    assert!(Hydrogen.load(&EntryRef::new(&bad_l_path), &mut cx).is_err());

    // 3. Oversized `b'x'` (> 8192 bytes) returns a clean malformed error.
    let mut bad_x = Vec::new();
    let big_pax = pax_record("comment", &"x".repeat(9000));
    write_tar_typed_entry(&mut bad_x, b'x', "PaxHeaders/big", &big_pax);
    write_tar_entry(&mut bad_x, "drumkit.xml", xml);
    bad_x.resize(bad_x.len() + 1024, 0);
    let bad_x_path = dir.join("OversizedX.h2drumkit");
    std::fs::write(&bad_x_path, &bad_x).unwrap();
    assert!(Hydrogen.load(&EntryRef::new(&bad_x_path), &mut cx).is_err());

    // 4. Archive exceeding `MAX_TAR_ENTRIES` (16,384) returns a clean malformed error.
    let mut too_many = Vec::with_capacity(16_386 * 512);
    write_tar_entry(&mut too_many, "drumkit.xml", xml);
    let mut dummy_hdr = [0u8; 512];
    dummy_hdr[..5].copy_from_slice(b"dummy");
    dummy_hdr[100..107].copy_from_slice(b"0000644");
    dummy_hdr[108..115].copy_from_slice(b"0000000");
    dummy_hdr[116..123].copy_from_slice(b"0000000");
    dummy_hdr[124..135].copy_from_slice(b"00000000000");
    dummy_hdr[136..147].copy_from_slice(b"00000000000");
    dummy_hdr[148..156].fill(b' ');
    dummy_hdr[156] = b'5'; // zero-byte directory entry
    dummy_hdr[257..263].copy_from_slice(b"ustar\0");
    dummy_hdr[263..265].copy_from_slice(b"00");
    let chk: u32 = dummy_hdr.iter().map(|&b| u32::from(b)).sum();
    dummy_hdr[148..156].copy_from_slice(format!("{chk:06o}\0 ").as_bytes());
    for _ in 0..16_384 {
        too_many.extend_from_slice(&dummy_hdr);
    }
    too_many.resize(too_many.len() + 1024, 0);
    let too_many_path = dir.join("TooManyEntries.h2drumkit");
    std::fs::write(&too_many_path, &too_many).unwrap();
    assert!(
        Hydrogen
            .load(&EntryRef::new(&too_many_path), &mut cx)
            .is_err()
    );

    std::fs::remove_dir_all(&dir).unwrap();
}
