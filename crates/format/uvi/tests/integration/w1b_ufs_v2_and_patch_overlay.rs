//! Integration tests for W1-B:
//! - Unencrypted UFS2 v1/v2 compact records (`277`-byte file, `268`-byte folder, `#1609`)
//! - Typed legacy UFS2 v1/v2 encryption classification (`FormatError::Unsupported`, not PACE/iLok)
//! - Companion `<Bank>.ufs.patch` hotfix overlay routing & cache invalidation
//! - `UfsBlockXor` (`uvi_file::crypto::transform_range`) unaligned cross-block streaming parity
#![cfg(test)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use kontra_format::{
    Confidence, Format, FormatError, LoadCx, LoadOptions, Notes, ProtectionStatus,
    ProtectionSystem, Registry, ScanCollector,
};
use kontra_format_uvi::{
    Resources, RuntimeLibrary, Uvi, inspect_programs, inspect_protection, is_uvi, load,
};
use kontra_ir as ir;
use uvi_file::access::Namespaces;
use uvi_file::crypto;
use uvi_file::ufs::Ufs;

const V3_DIR_TAG: u32 = 0x2fba_3632;
const V3_FILE_TAG: u32 = 0x6758_50e4;
const V3_DESC_TAG: u32 = 0x1847_b398;
const V3_TABLE_TAG: u32 = 0x3ca8_6aaf;

const V2_FILE_TAG: u32 = 0x3253_4656; // "VFS2"
const V2_DIR_TAG: u32 = 0x3253_4657; // "WFS2"
const V2_DESC_TAG: u32 = 0x3253_4658; // "XFS2"
const V2_TABLE_TAG: u32 = 0x3253_465a; // "ZFS2"

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kontra-w1b-uvi-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pcm_wav(frames: usize, seed: f32) -> Vec<u8> {
    let data_bytes = (frames * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&96_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        let sample = ((i as f32 * seed).sin() * 14_000.0) as i16;
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

fn fast_key_for_offset(anchor_offset: u64) -> u64 {
    let mixed = anchor_offset.wrapping_mul(0xc6a4_a793_5bd1_e995);
    (mixed ^ (mixed >> 47)).wrapping_mul(0xc6a4_a793_5bd1_e995)
}

struct MemberSpec<'a> {
    folder: Option<&'a str>,
    name: &'a str,
    bytes: &'a [u8],
    mode: u8,
}

/// Builds a real UFS2 v2 (`277`/`268`-byte compact records) or v3 (`289`/`272`-byte records)
/// container with optional 1-level subfolders (`Presets/...`, `Samples/...`, `Scripts/...`).
fn build_ufs2_container(
    path: &Path,
    version: u32,
    bank_name: &str,
    encoded_names: bool,
    members: &[MemberSpec<'_>],
    content_key_anchor: Option<usize>,
) -> Option<u64> {
    let (file_tag, dir_tag, desc_tag, tbl_tag, file_rec_len, dir_rec_len) = if version <= 2 {
        (V2_FILE_TAG, V2_DIR_TAG, V2_DESC_TAG, V2_TABLE_TAG, 277, 268)
    } else {
        (V3_FILE_TAG, V3_DIR_TAG, V3_DESC_TAG, V3_TABLE_TAG, 289, 272)
    };
    let ns = Namespaces::native();
    let meta_key = crypto::metadata_key(&ns.metadata, bank_name);
    let mut bytes = vec![0u8; 320];
    bytes[..4].copy_from_slice(b"UFS2");
    bytes[4..8].copy_from_slice(&version.to_le_bytes());
    bytes[8..24].fill(version as u8 ^ 0x5a);
    bytes[48..48 + bank_name.len()].copy_from_slice(bank_name.as_bytes());
    bytes[304] = u8::from(encoded_names);

    let push_rec = |buf: &mut Vec<u8>, payload: &[u8]| -> u64 {
        buf.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        let off = buf.len() as u64;
        buf.extend_from_slice(payload);
        off
    };

    let mut offsets = Vec::with_capacity(members.len());
    let mut cursor = 320u64;
    for spec in members {
        offsets.push(cursor + 8);
        cursor += 8 + spec.bytes.len() as u64;
    }
    let content_key = content_key_anchor.map(|idx| fast_key_for_offset(offsets[idx]));

    for (spec, &off) in members.iter().zip(&offsets) {
        let mut payload = spec.bytes.to_vec();
        if version == 3 {
            match spec.mode {
                1 => crypto::transform_blocks(&mut payload, meta_key, off),
                2 => {
                    if let Some(k) = content_key {
                        crypto::transform_blocks(&mut payload, k, off);
                    }
                }
                _ => {}
            }
        }
        let actual = push_rec(&mut bytes, &payload);
        assert_eq!(actual, off);
    }

    let write_table_and_dir =
        |bytes: &mut Vec<u8>, dir_name: &str, children: &[(&str, u64)]| -> u64 {
            let tbl_payload_off = bytes.len() as u64 + 8;
            let mut tbl = vec![0u8; 24 + children.len() * 264];
            tbl[..4].copy_from_slice(&tbl_tag.to_le_bytes());
            tbl[4..8].copy_from_slice(&(children.len() as u32).to_le_bytes());
            for (i, &(cname, coff)) in children.iter().enumerate() {
                let at = 8 + i * 264;
                tbl[at..at + cname.len()].copy_from_slice(cname.as_bytes());
                if encoded_names && version == 3 {
                    crypto::transform(
                        &mut tbl[at..at + 256],
                        meta_key,
                        tbl_payload_off + at as u64,
                    );
                }
                tbl[at + 256..at + 264].copy_from_slice(&coff.to_le_bytes());
            }
            let link_at = 8 + children.len() * 264;
            tbl[link_at..link_at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
            tbl[link_at + 8..link_at + 16].copy_from_slice(&u64::MAX.to_le_bytes());
            let tbl_off = push_rec(bytes, &tbl);

            let mut desc = vec![0u8; 28];
            desc[..4].copy_from_slice(&desc_tag.to_le_bytes());
            desc[4..12].copy_from_slice(&tbl_off.to_le_bytes());
            desc[12..20].copy_from_slice(&tbl_off.to_le_bytes());
            desc[20..28].copy_from_slice(&tbl_off.to_le_bytes());
            let desc_off = push_rec(bytes, &desc);

            let mut drec = vec![0u8; dir_rec_len];
            drec[..4].copy_from_slice(&dir_tag.to_le_bytes());
            drec[4..4 + dir_name.len()].copy_from_slice(dir_name.as_bytes());
            let name_at = bytes.len() as u64 + 8 + 4;
            if encoded_names && version == 3 {
                crypto::transform(&mut drec[4..260], meta_key, name_at);
            }
            drec[260..268].copy_from_slice(&desc_off.to_le_bytes());
            push_rec(bytes, &drec)
        };

    let mut folder_groups: Vec<(&str, Vec<(&str, u64)>)> = Vec::new();
    let mut root_children: Vec<(&str, u64)> = Vec::new();

    for (spec, &off) in members.iter().zip(&offsets) {
        let mut rec = vec![0u8; file_rec_len];
        rec[..4].copy_from_slice(&file_tag.to_le_bytes());
        rec[4..4 + spec.name.len()].copy_from_slice(spec.name.as_bytes());
        let name_at = bytes.len() as u64 + 8 + 4;
        if encoded_names && version == 3 {
            crypto::transform(&mut rec[4..260], meta_key, name_at);
        }
        rec[260..268].copy_from_slice(&(spec.bytes.len() as u64).to_le_bytes());
        rec[268..276].copy_from_slice(&off.to_le_bytes());
        rec[276] = spec.mode;
        let rec_off = push_rec(&mut bytes, &rec);
        if let Some(folder) = spec.folder {
            if let Some((_, list)) = folder_groups.iter_mut().find(|(f, _)| *f == folder) {
                list.push((spec.name, rec_off));
            } else {
                folder_groups.push((folder, vec![(spec.name, rec_off)]));
            }
        } else {
            root_children.push((spec.name, rec_off));
        }
    }

    for (folder_name, children) in &folder_groups {
        let dir_off = write_table_and_dir(&mut bytes, folder_name, children);
        root_children.push((folder_name, dir_off));
    }
    let root_off = write_table_and_dir(&mut bytes, "Root", &root_children);

    let phys = bytes.len() as u64;
    bytes[32..40].copy_from_slice(&phys.to_le_bytes());
    bytes[40..48].copy_from_slice(&root_off.to_le_bytes());
    std::fs::write(path, &bytes).unwrap();
    content_key
}

#[test]
fn plain_bank_resolves_layer_scales_relative_to_program_and_root() {
    let tmp = Scratch::new("sidecars");
    let bank = tmp.0.join("Scales.ufs");
    let wav = pcm_wav(320, 0.15);
    let uvip = br#"<UVI4><Program><Layers>
        <Layer>
          <EventProcessors><MicroTuner Path="" ScalePath="" File="./scale.scl"/></EventProcessors>
          <Keygroups><Keygroup LowKey="61" HighKey="61"><Oscillators>
            <SamplePlayer SamplePath="$/Samples/note.wav" BaseNote="60"/>
          </Oscillators></Keygroup></Keygroups>
        </Layer>
        <Layer>
          <EventProcessors><MicroTuner ScalePath="$/Scales/scale.scl"/></EventProcessors>
          <Keygroups><Keygroup LowKey="61" HighKey="61"><Oscillators>
            <SamplePlayer SamplePath="$/Samples/note.wav" BaseNote="60"/>
          </Oscillators></Keygroup></Keygroups>
        </Layer>
        <Layer>
          <EventProcessors><MicroTuner File="./large.scl"/></EventProcessors>
          <Keygroups><Keygroup LowKey="61" HighKey="61"><Oscillators>
            <SamplePlayer SamplePath="$/Samples/note.wav" BaseNote="60"/>
          </Oscillators></Keygroup></Keygroups>
        </Layer>
    </Layers></Program></UVI4>"#;
    // A valid prefix must not be mistaken for a complete oversized file.
    let mut large = b"scale\n1\n400.0\n!".to_vec();
    large.resize((256 << 10) + 1, b'x');
    build_ufs2_container(
        &bank,
        2,
        "Scales",
        false,
        &[
            MemberSpec {
                folder: Some("Presets"),
                name: "Layered.uvip",
                bytes: uvip,
                mode: 0,
            },
            MemberSpec {
                folder: Some("Presets"),
                name: "scale.scl",
                bytes: b"! scale\n\n1\n200.0\n",
                mode: 0,
            },
            MemberSpec {
                folder: Some("Presets"),
                name: "large.scl",
                bytes: &large,
                mode: 0,
            },
            MemberSpec {
                folder: Some("Scales"),
                name: "scale.scl",
                bytes: b"scale\n1\n300.0\n",
                mode: 0,
            },
            MemberSpec {
                folder: Some("Samples"),
                name: "note.wav",
                bytes: &wav,
                mode: 0,
            },
        ],
        None,
    );
    let inst = kontra_format_uvi::load(&bank.join("Presets/Layered.uvip")).unwrap();
    let tuning: Vec<_> = inst.groups.iter().map(|g| g.zones[0].tune).collect();
    assert_eq!(tuning, [1.0, 2.0, 0.0]);
    assert_eq!(
        inst.diagnostics
            .iter()
            .filter(|d| d.feature == "MicroTuner scale data")
            .count(),
        1
    );
}

#[test]
fn unencrypted_ufs2_v2_compact_records_scan_and_load_end_to_end() {
    let tmp = Scratch::new("woodboxes-v2");
    let bank = tmp.0.join("WoodBoxes.ufs");
    let wav = pcm_wav(320, 0.15);
    let uvip = br#"<UVI4>
    <Program Name="Wood Boxes">
        <Layers><Layer><Keygroups><Keygroup LowKey="0" HighKey="127">
            <Oscillators><SamplePlayer SamplePath="$/Samples/box_c3.wav" BaseNote="60"/></Oscillators>
        </Keygroup></Keygroups></Layer></Layers>
    </Program>
</UVI4>"#;

    build_ufs2_container(
        &bank,
        2,
        "WoodBoxes",
        false,
        &[
            MemberSpec {
                folder: Some("Presets"),
                name: "WoodBoxes.uvip",
                bytes: uvip,
                mode: 0,
            },
            MemberSpec {
                folder: Some("Samples"),
                name: "box_c3.wav",
                bytes: &wav,
                mode: 0,
            },
        ],
        None,
    );

    let raw_ufs = Ufs::open(&bank).unwrap();
    assert_eq!(raw_ufs.header.version, 2);
    let linear_dir = raw_ufs.decode_directory(&[]).unwrap();
    let tree_dir = raw_ufs.decode_directory_tree(&[]).unwrap();
    assert_eq!(linear_dir.files.len(), 2);
    assert_eq!(tree_dir.files.len(), 2);
    assert!(linear_dir.files.iter().all(|m| m.footer.is_empty()));
    assert!(linear_dir.directories.iter().all(|d| d.footer.is_empty()));

    assert_eq!(inspect_protection(&bank).unwrap(), ProtectionStatus::Open);
    let (progs, prot) = inspect_programs(&bank).unwrap();
    assert_eq!(prot, ProtectionStatus::Open);
    assert_eq!(progs, ["Presets/WoodBoxes.uvip"]);

    let mut collector = ScanCollector::default();
    Uvi.scan(&tmp.0, &mut collector).unwrap();
    assert_eq!(collector.entries.len(), 1);
    assert!(collector.issues.is_empty());
    assert_eq!(
        collector.entries[0].path,
        bank.join("Presets/WoodBoxes.uvip")
    );

    let mut reg = Registry::new();
    reg.register(Uvi);
    let mut notes = Notes::default();
    let opts = LoadOptions::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let inst = reg
        .load(&bank.join("Presets/WoodBoxes.uvip"), &mut cx)
        .unwrap();
    assert_eq!(inst.name, "Wood Boxes");
    assert_eq!(inst.samples.len(), 1);
    assert_eq!(inst.samples[0].frames, 320);
    assert_eq!(inst.samples[0].file, bank);
    assert!(
        inst.diagnostics
            .iter()
            .all(|d| d.impact != ir::Impact::Broken),
        "unexpected broken diagnostics: {:?}",
        inst.diagnostics
    );
}

#[test]
fn encrypted_ufs2_v2_banks_report_format_error_unsupported_instead_of_pace_ilok() {
    let tmp = Scratch::new("legacy-v2-cipher");
    let wav = pcm_wav(64, 0.2);
    let uvip = br#"<UVI4><Program Name="Legacy"><Layers/></Program></UVI4>"#;

    let enc_names = tmp.0.join("LegacyNames.ufs");
    build_ufs2_container(
        &enc_names,
        2,
        "LegacyNames",
        true,
        &[MemberSpec {
            folder: None,
            name: "Legacy.uvip",
            bytes: uvip,
            mode: 0,
        }],
        None,
    );

    let enc_mode1 = tmp.0.join("LegacyMode1.ufs");
    build_ufs2_container(
        &enc_mode1,
        2,
        "LegacyMode1",
        false,
        &[MemberSpec {
            folder: None,
            name: "Legacy.uvip",
            bytes: uvip,
            mode: 1,
        }],
        None,
    );

    let enc_mode2_deferred = tmp.0.join("LegacyMode2Wav.ufs");
    build_ufs2_container(
        &enc_mode2_deferred,
        2,
        "LegacyMode2Wav",
        false,
        &[
            MemberSpec {
                folder: Some("Samples"),
                name: "tone.wav",
                bytes: &wav,
                mode: 2,
            },
            MemberSpec {
                folder: None,
                name: "Legacy.uvip",
                bytes: uvip,
                mode: 0,
            },
        ],
        None,
    );

    let mut reg = Registry::new();
    reg.register(Uvi);
    let mut notes = Notes::default();
    let opts = LoadOptions::default();
    let mut cx = LoadCx::new(&mut notes, &opts);

    for bank in [&enc_names, &enc_mode1, &enc_mode2_deferred] {
        let prot_err = reg.probe_protection(bank).unwrap_err();
        assert!(
            prot_err.protection().is_none(),
            "{}: must not report PaceIlok protection: {prot_err:?}",
            bank.display()
        );
        assert!(
            matches!(
                &prot_err,
                FormatError::Unsupported { detail, .. }
                    if detail == "UFS2 v2 legacy encryption is not supported"
            ),
            "expected FormatError::Unsupported for {}, got {prot_err:?}",
            bank.display()
        );

        let load_err = reg.load(bank, &mut cx).unwrap_err();
        assert!(load_err.protection().is_none());
        assert!(
            matches!(
                &load_err,
                FormatError::Unsupported { detail, .. }
                    if detail == "UFS2 v2 legacy encryption is not supported"
            ),
            "expected FormatError::Unsupported on load for {}, got {load_err:?}",
            bank.display()
        );
    }

    // Meanwhile, unknown protection mode >= 3 continues reporting PACE/iLok.
    let ilok_bank = tmp.0.join("TrueIlok.ufs");
    build_ufs2_container(
        &ilok_bank,
        2,
        "TrueIlok",
        false,
        &[MemberSpec {
            folder: None,
            name: "Locked.uvip",
            bytes: uvip,
            mode: 3,
        }],
        None,
    );
    let status = reg.probe_protection(&ilok_bank).unwrap();
    assert!(status.is_protected());
    assert_eq!(status.system(), Some(&ProtectionSystem::PaceIlok));
}

#[test]
fn companion_ufs_patch_overlays_programs_scripts_and_encrypted_samples_without_duplicate_scan() {
    let tmp = Scratch::new("patch-overlay");
    let bank = tmp.0.join("FalconSuite.ufs");
    let patch = tmp.0.join("FalconSuite.ufs.patch");

    let wav_base_keep = pcm_wav(320, 0.11); // 684 bytes (> 512 bytes, crosses block boundary)
    let wav_v1_hit = pcm_wav(64, 0.23);
    let wav_v2_hit = pcm_wav(600, 0.37); // 1,244 bytes (crosses two 512-byte boundaries)

    let uvip_v1 = b"<UVI4>\n    <Program Name=\"Suite v1.0\"><EventProcessors><ScriptProcessor Name=\"S\" Bypass=\"0\"><Properties ScriptPath=\"$/Scripts/ui.lua\"/></ScriptProcessor></EventProcessors><Layers><Layer><Keygroups><Keygroup LowKey=\"0\" HighKey=\"59\"><Oscillators><SamplePlayer SamplePath=\"$/Samples/keep.wav\" BaseNote=\"48\"/></Oscillators></Keygroup><Keygroup LowKey=\"60\" HighKey=\"127\"><Oscillators><SamplePlayer SamplePath=\"$/Samples/hit.wav\" BaseNote=\"60\"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program>\n</UVI4>";
    let lua_v1 = b"-- suite v1.0";

    build_ufs2_container(
        &bank,
        3,
        "FalconSuite",
        true,
        &[
            MemberSpec {
                folder: Some("Presets"),
                name: "Lead.uvip",
                bytes: uvip_v1,
                mode: 2,
            },
            MemberSpec {
                folder: Some("Scripts"),
                name: "ui.lua",
                bytes: lua_v1,
                mode: 1,
            },
            MemberSpec {
                folder: Some("Samples"),
                name: "keep.wav",
                bytes: &wav_base_keep,
                mode: 2,
            },
            MemberSpec {
                folder: Some("Samples"),
                name: "hit.wav",
                bytes: &wav_v1_hit,
                mode: 2,
            },
        ],
        Some(0),
    );

    // Load before `.ufs.patch` exists so `BANK_CACHE` holds the unpatched bank.
    let before = load(&bank.join("Presets/Lead.uvip")).unwrap();
    assert_eq!(before.name, "Suite v1.0");
    assert!(before.scripts[0].source.contains("suite v1.0"));
    assert_eq!(
        before
            .samples
            .iter()
            .find(|s| s.name.ends_with("hit.wav"))
            .unwrap()
            .frames,
        64
    );

    // Write companion `<Bank>.ufs.patch` with its own metadata & mode-2 content key.
    let uvip_v2 = b"<UVI4>\n    <Program Name=\"Suite v1.1 Hotfix\"><EventProcessors><ScriptProcessor Name=\"S\" Bypass=\"0\"><Properties ScriptPath=\"$/Scripts/ui.lua\"/></ScriptProcessor></EventProcessors><Layers><Layer><Keygroups><Keygroup LowKey=\"0\" HighKey=\"59\"><Oscillators><SamplePlayer SamplePath=\"$/Samples/keep.wav\" BaseNote=\"48\"/></Oscillators></Keygroup><Keygroup LowKey=\"60\" HighKey=\"127\"><Oscillators><SamplePlayer SamplePath=\"$/Samples/hit.wav\" BaseNote=\"60\"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program>\n</UVI4>";
    let uvip_bonus = b"<UVI4>\n    <Program Name=\"Bonus Hotfix\"><Layers><Layer><Keygroups><Keygroup LowKey=\"0\" HighKey=\"127\"><Oscillators><SamplePlayer SamplePath=\"$/Samples/keep.wav\" BaseNote=\"60\"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program>\n</UVI4>";
    let lua_v2 = b"-- suite v1.1 hotfix";

    build_ufs2_container(
        &patch,
        3,
        "FalconSuiteHotfix",
        true,
        &[
            MemberSpec {
                folder: Some("Presets"),
                name: "Lead.uvip",
                bytes: uvip_v2,
                mode: 2,
            },
            MemberSpec {
                folder: Some("Presets"),
                name: "Bonus.uvip",
                bytes: uvip_bonus,
                mode: 1,
            },
            MemberSpec {
                folder: Some("Scripts"),
                name: "ui.lua",
                bytes: lua_v2,
                mode: 1,
            },
            MemberSpec {
                folder: Some("Samples"),
                name: "hit.wav",
                bytes: &wav_v2_hit,
                mode: 2,
            },
        ],
        Some(0),
    );

    // `.ufs.patch` itself must not sniff or scan as a separate bank.
    assert!(!is_uvi(&patch));
    assert_eq!(Uvi.sniff(&patch, b"UFS2\x03\0\0\0"), Confidence::None);

    let mut collector = ScanCollector::default();
    Uvi.scan(&tmp.0, &mut collector).unwrap();
    assert!(collector.issues.is_empty());
    let scanned_paths: Vec<PathBuf> = collector.entries.iter().map(|e| e.path.clone()).collect();
    assert_eq!(
        scanned_paths,
        vec![
            bank.join("Presets/Bonus.uvip"),
            bank.join("Presets/Lead.uvip"),
        ]
    );

    // `BANK_CACHE` invalidates automatically because `patch` appeared.
    let after = load(&bank.join("Presets/Lead.uvip")).unwrap();
    assert_eq!(after.name, "Suite v1.1 Hotfix");
    assert!(after.scripts[0].source.contains("suite v1.1 hotfix"));

    let res = Resources::open(&bank.join("Presets/Lead.uvip"));
    assert_eq!(
        res.read("$/Scripts/ui.lua").as_deref(),
        Some(lua_v2.as_slice())
    );

    let rt = RuntimeLibrary::open(&bank.join("Presets/Lead.uvip")).unwrap();
    assert_eq!(
        rt.read_member("", "$/Scripts/ui.lua").unwrap().1,
        lua_v2.as_slice()
    );

    // Untouched sample streams from base `.ufs` with base keystream; overridden sample
    // streams from `.ufs.patch` with patch keystream across unaligned 512-byte boundaries.
    let keep_sample = after
        .samples
        .iter()
        .find(|s| s.name.ends_with("keep.wav"))
        .unwrap();
    assert_eq!(keep_sample.file, bank);
    assert_eq!(keep_sample.frames, 320);

    let hit_sample = after
        .samples
        .iter()
        .find(|s| s.name.ends_with("hit.wav"))
        .unwrap();
    assert_eq!(hit_sample.file, patch);
    assert_eq!(hit_sample.frames, 600);

    let raw_base_disk = std::fs::read(&bank).unwrap();
    let raw_patch_disk = std::fs::read(&patch).unwrap();
    for (sample, disk, expected_wav) in [
        (keep_sample, &raw_base_disk, &wav_base_keep),
        (hit_sample, &raw_patch_disk, &wav_v2_hit),
    ] {
        let start = sample.offset as usize;
        let len = sample.len.unwrap() as usize;
        let ks = sample.keystream.as_ref().expect("mode-2 keystream");
        for (from, to) in [(0, len), (0, 44), (17, 529), (511, 515), (250, len)] {
            if to > len {
                continue;
            }
            let mut slice = disk[start + from..start + to].to_vec();
            ks.apply(sample.offset + from as u64, &mut slice);
            assert_eq!(
                slice,
                expected_wav[from..to],
                "streaming decrypt mismatch for {} [{from}..{to}]",
                sample.file.display()
            );
        }
    }
}

#[test]
fn deferred_mode2_audio_recovers_content_key_lazily_when_eager_and_first_deferred_are_clear() {
    let tmp = Scratch::new("lazy-deferred-key");
    let bank = tmp.0.join("LazyDeferred.ufs");
    let patch = tmp.0.join("LazyDeferred.ufs.patch");

    let wav_clear = pcm_wav(48, 0.17);
    let wav_enc = pcm_wav(96, 0.29);
    let wav_patch_enc = pcm_wav(128, 0.41);
    let uvip = b"<UVI4>\n    <Program Name=\"Lazy\"><Layers><Layer><Keygroups><Keygroup LowKey=\"0\" HighKey=\"59\"><Oscillators><SamplePlayer SamplePath=\"$/Samples/a_clear.wav\" BaseNote=\"48\"/></Oscillators></Keygroup><Keygroup LowKey=\"60\" HighKey=\"89\"><Oscillators><SamplePlayer SamplePath=\"$/Samples/b_protected.wav\" BaseNote=\"60\"/></Oscillators></Keygroup><Keygroup LowKey=\"90\" HighKey=\"127\"><Oscillators><SamplePlayer SamplePath=\"$/Samples/c_patch.wav\" BaseNote=\"90\"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program>\n</UVI4>";

    // Eager UVIP is mode 1 (Metadata) and first deferred sample `a_clear.wav` is mode 0 (Clear),
    // so `decode_single_lazy` sees zero mode-2 members at `Bank::open` time; `b_protected.wav` is mode 2!
    build_ufs2_container(
        &bank,
        3,
        "LazyDeferred",
        true,
        &[
            MemberSpec {
                folder: Some("Presets"),
                name: "Lazy.uvip",
                bytes: uvip,
                mode: 1,
            },
            MemberSpec {
                folder: Some("Samples"),
                name: "a_clear.wav",
                bytes: &wav_clear,
                mode: 0,
            },
            MemberSpec {
                folder: Some("Samples"),
                name: "b_protected.wav",
                bytes: &wav_enc,
                mode: 2,
            },
            MemberSpec {
                folder: Some("Samples"),
                name: "c_patch.wav",
                bytes: &wav_clear,
                mode: 0,
            },
        ],
        Some(2),
    );

    // Patch also has mode-0 first deferred audio and mode-2 second deferred audio.
    build_ufs2_container(
        &patch,
        3,
        "LazyDeferredPatch",
        true,
        &[
            MemberSpec {
                folder: Some("Samples"),
                name: "a_clear.wav",
                bytes: &wav_clear,
                mode: 0,
            },
            MemberSpec {
                folder: Some("Samples"),
                name: "c_patch.wav",
                bytes: &wav_patch_enc,
                mode: 2,
            },
        ],
        Some(1),
    );

    let inst = load(&bank.join("Presets/Lazy.uvip")).unwrap();
    assert_eq!(inst.samples.len(), 3);
    let b_samp = inst
        .samples
        .iter()
        .find(|s| s.name.ends_with("b_protected.wav"))
        .unwrap();
    assert_eq!(b_samp.frames, 96);
    assert!(b_samp.keystream.is_some());

    let c_samp = inst
        .samples
        .iter()
        .find(|s| s.name.ends_with("c_patch.wav"))
        .unwrap();
    assert_eq!(c_samp.file, patch);
    assert_eq!(c_samp.frames, 128);
    assert!(c_samp.keystream.is_some());
}

#[test]
fn ufs_patch_validates_base_key_fallback_and_surfaces_corrupt_legacy_or_protected_patches() {
    let tmp = Scratch::new("patch-errors");
    let bank = tmp.0.join("BaseValidated.ufs");
    let patch = tmp.0.join("BaseValidated.ufs.patch");

    let wav_base = pcm_wav(64, 0.19);
    let uvip = b"<UVI4>\n    <Program Name=\"Base\"><EventProcessors><ScriptProcessor Name=\"S\" Bypass=\"0\"><Properties ScriptPath=\"$/Scripts/init.lua\"/></ScriptProcessor></EventProcessors><Layers><Layer><Keygroups><Keygroup LowKey=\"0\" HighKey=\"127\"><Oscillators><SamplePlayer SamplePath=\"$/Samples/hit.wav\" BaseNote=\"60\"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program>\n</UVI4>";
    let base_key = build_ufs2_container(
        &bank,
        3,
        "BaseValidated",
        true,
        &[
            MemberSpec {
                folder: Some("Presets"),
                name: "Base.uvip",
                bytes: uvip,
                mode: 2,
            },
            MemberSpec {
                folder: Some("Scripts"),
                name: "init.lua",
                bytes: b"-- base",
                mode: 1,
            },
            MemberSpec {
                folder: Some("Samples"),
                name: "hit.wav",
                bytes: &wav_base,
                mode: 2,
            },
        ],
        Some(0),
    )
    .unwrap();

    // 0. Mode-2 `.ufs.patch` containing only `.lua` (not brute-forced by `recover_content_key`)
    //    encrypted with `base_key` passes `verify_content_key` and loads cleanly via `.or_else`.
    build_ufs2_container(
        &patch,
        3,
        "LuaHotfix",
        true,
        &[MemberSpec {
            folder: Some("Scripts"),
            name: "init.lua",
            bytes: b"-- hotfix via base_key",
            mode: 0,
        }],
        None,
    );
    {
        let p_ufs = Ufs::open(&patch).unwrap();
        let p_dir = p_ufs
            .decode_directory_tree(&Namespaces::native().metadata)
            .unwrap();
        let m = &p_dir.files[0];
        let mut raw = std::fs::read(&patch).unwrap();
        let off = m.offset as usize;
        let end = off + m.size as usize;
        crypto::transform_blocks(&mut raw[off..end], base_key, m.offset);
        raw[(m.record_offset + 8 + 276) as usize] = 2; // Protection::Content
        std::fs::write(&patch, &raw).unwrap();
    }
    let hotfixed = load(&bank.join("Presets/Base.uvip")).unwrap();
    assert!(hotfixed.scripts[0].source.contains("hotfix via base_key"));
    std::thread::sleep(std::time::Duration::from_millis(2));

    // 1. Mode-2 `.ufs.patch` with unrecoverable/wrong key on `init.bin` + `Base.uvip` must NOT
    //    silently accept `base_key` via `.or(content_key)`: it must reject as PACE/iLok protected.
    build_ufs2_container(
        &patch,
        3,
        "MismatchedPatch",
        true,
        &[MemberSpec {
            folder: Some("Scripts"),
            name: "opaque.bin",
            bytes: &[0xde, 0xad, 0xbe, 0xef, 1, 2, 3, 4],
            mode: 2,
        }],
        None,
    );
    // Sanity: base_key != 0, whereas `None` anchor left `opaque.bin` unencrypted with base_key.
    assert_ne!(base_key, 0);
    let err = load(&bank.join("Presets/Base.uvip")).unwrap_err();
    assert!(err.protection.is_protected());
    assert_eq!(err.protection.system(), Some(&ProtectionSystem::PaceIlok));

    // 2. Mode-3 (iLok) `.ufs.patch` surfaces PaceIlok protection instead of being skipped.
    std::thread::sleep(std::time::Duration::from_millis(2));
    build_ufs2_container(
        &patch,
        3,
        "IlokPatch",
        true,
        &[MemberSpec {
            folder: Some("Presets"),
            name: "Base.uvip",
            bytes: uvip,
            mode: 3,
        }],
        None,
    );
    let prot = inspect_protection(&bank).unwrap();
    assert!(prot.is_protected());
    assert_eq!(prot.system(), Some(&ProtectionSystem::PaceIlok));
    assert!(
        load(&bank.join("Presets/Base.uvip"))
            .unwrap_err()
            .protection
            .is_protected()
    );

    // 3. Encrypted UFS2 v2 `.ufs.patch` surfaces LegacyEncryptionUnsupported (`Unsupported`), not ignored.
    std::thread::sleep(std::time::Duration::from_millis(2));
    build_ufs2_container(
        &patch,
        2,
        "LegacyV2Patch",
        true,
        &[MemberSpec {
            folder: Some("Presets"),
            name: "Base.uvip",
            bytes: uvip,
            mode: 0,
        }],
        None,
    );
    let mut reg = Registry::new();
    reg.register(Uvi);
    let mut notes = Notes::default();
    let opts = LoadOptions::default();
    let mut cx = LoadCx::new(&mut notes, &opts);
    let v2_err = reg
        .load(&bank.join("Presets/Base.uvip"), &mut cx)
        .unwrap_err();
    assert!(
        matches!(v2_err, FormatError::Unsupported { .. }),
        "got {v2_err:?}"
    );

    // 4. Corrupt `.ufs.patch` header surfaces an error rather than `.ok()`-falling back to base.
    std::thread::sleep(std::time::Duration::from_millis(2));
    std::fs::write(&patch, b"NOT_A_VALID_UFS_PATCH").unwrap();
    assert!(inspect_programs(&bank).is_err());
    assert!(load(&bank.join("Presets/Base.uvip")).is_err());
}
