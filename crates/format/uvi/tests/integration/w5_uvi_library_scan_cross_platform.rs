//! Cross-platform & fresh-machine tests for UFS opening, deferred-audio mode-2
//! key recovery, UVI4 XML key recovery, `.uvim`/`.m5p`/uppercase extensions,
//! and Windows verbatim (`\\?\`) path handling.
#![cfg(test)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use kontra_format::{ProtectionStatus, ProtectionSystem};
use kontra_format_uvi::{inspect_programs, inspect_protection, is_uvi, load};
use kontra_ir as ir;
use uvi_file::access::Namespaces;
use uvi_file::crypto;

const DIRECTORY_TAG: u32 = 0x2fba_3632;
const FILE_TAG: u32 = 0x6758_50e4;
const DESCRIPTOR_TAG: u32 = 0x1847_b398;
const TABLE_TAG: u32 = 0x3ca8_6aaf;

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kontra-w5-uvi-{label}-{}-{}",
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

fn pcm_wav(frames: usize) -> Vec<u8> {
    let data_bytes = (frames * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&96_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        let sample = ((i as f32 * 0.1).sin() * 16_000.0) as i16;
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

/// Computes a mode-2 content key whose stream state starts at 0 for `anchor_offset`
/// so debug-mode key recovery completes in task 0 (<50 ms) while exercising the
/// full `recover_content_key` pipeline.
fn fast_key_for_offset(anchor_offset: u64) -> u64 {
    let mixed = anchor_offset.wrapping_mul(0xc6a4_a793_5bd1_e995);
    (mixed ^ (mixed >> 47)).wrapping_mul(0xc6a4_a793_5bd1_e995)
}

struct FileSpec<'a> {
    name: &'a str,
    bytes: &'a [u8],
    mode: u8,
}

/// Builds a valid UFS2 v3 container with a linked root directory tree.
/// When `encoded_names` is true, names are encrypted with `Namespaces::native().metadata`.
/// When `content_key_anchor` is `Some(idx)`, all `mode == 2` members are encrypted
/// with a key anchored at member `idx`'s payload offset.
fn build_ufs2_v3(
    path: &Path,
    bank_name: &str,
    encoded_names: bool,
    members: &[FileSpec<'_>],
    content_key_anchor: Option<usize>,
) {
    let ns = Namespaces::native();
    let meta_key = crypto::metadata_key(&ns.metadata, bank_name);
    let mut bytes = vec![0u8; 320];
    bytes[..4].copy_from_slice(b"UFS2");
    bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
    bytes[8..24].fill(0x42);
    bytes[48..48 + bank_name.len()].copy_from_slice(bank_name.as_bytes());
    bytes[304] = u8::from(encoded_names);

    let push_rec = |buf: &mut Vec<u8>, payload: &[u8]| -> u64 {
        buf.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        let payload_off = buf.len() as u64;
        buf.extend_from_slice(payload);
        payload_off
    };

    // Pass 1: reserve payloads and compute exact payload offsets first.
    let mut offsets = Vec::with_capacity(members.len());
    let mut cursor = 320u64;
    for spec in members {
        offsets.push(cursor + 8);
        cursor += 8 + spec.bytes.len() as u64;
    }
    let content_key = content_key_anchor.map(|idx| fast_key_for_offset(offsets[idx]));

    for (spec, &off) in members.iter().zip(&offsets) {
        let mut payload = spec.bytes.to_vec();
        match spec.mode {
            1 => crypto::transform_blocks(&mut payload, meta_key, off),
            2 => {
                let k = content_key.expect("mode 2 requires content_key_anchor");
                crypto::transform_blocks(&mut payload, k, off);
            }
            _ => {}
        }
        let actual = push_rec(&mut bytes, &payload);
        assert_eq!(actual, off);
    }

    // Pass 2: file metadata records.
    let mut file_recs = Vec::with_capacity(members.len());
    for (spec, &off) in members.iter().zip(&offsets) {
        let mut rec = vec![0u8; 289];
        rec[..4].copy_from_slice(&FILE_TAG.to_le_bytes());
        rec[4..4 + spec.name.len()].copy_from_slice(spec.name.as_bytes());
        let name_at = bytes.len() as u64 + 8 + 4;
        if encoded_names {
            crypto::transform(&mut rec[4..260], meta_key, name_at);
        }
        rec[260..268].copy_from_slice(&(spec.bytes.len() as u64).to_le_bytes());
        rec[268..276].copy_from_slice(&off.to_le_bytes());
        rec[276] = spec.mode;
        let rec_off = push_rec(&mut bytes, &rec);
        file_recs.push((spec.name, rec_off));
    }

    // Pass 3: root child table, descriptor, and root directory record.
    let table_payload_off = bytes.len() as u64 + 8;
    let mut tbl = vec![0u8; 24 + file_recs.len() * 264];
    tbl[..4].copy_from_slice(&TABLE_TAG.to_le_bytes());
    tbl[4..8].copy_from_slice(&(file_recs.len() as u32).to_le_bytes());
    for (i, &(name, child_off)) in file_recs.iter().enumerate() {
        let at = 8 + i * 264;
        tbl[at..at + name.len()].copy_from_slice(name.as_bytes());
        if encoded_names {
            crypto::transform(
                &mut tbl[at..at + 256],
                meta_key,
                table_payload_off + at as u64,
            );
        }
        tbl[at + 256..at + 264].copy_from_slice(&child_off.to_le_bytes());
    }
    let link_at = 8 + file_recs.len() * 264;
    tbl[link_at..link_at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    tbl[link_at + 8..link_at + 16].copy_from_slice(&u64::MAX.to_le_bytes());
    let tbl_off = push_rec(&mut bytes, &tbl);
    assert_eq!(tbl_off, table_payload_off);

    let mut desc = vec![0u8; 28];
    desc[..4].copy_from_slice(&DESCRIPTOR_TAG.to_le_bytes());
    desc[4..12].copy_from_slice(&tbl_off.to_le_bytes());
    desc[12..20].copy_from_slice(&tbl_off.to_le_bytes());
    desc[20..28].copy_from_slice(&tbl_off.to_le_bytes());
    let desc_off = push_rec(&mut bytes, &desc);

    let mut root_rec = vec![0u8; 272];
    root_rec[..4].copy_from_slice(&DIRECTORY_TAG.to_le_bytes());
    root_rec[4..8].copy_from_slice(b"Root");
    let root_name_at = bytes.len() as u64 + 8 + 4;
    if encoded_names {
        crypto::transform(&mut root_rec[4..260], meta_key, root_name_at);
    }
    root_rec[260..268].copy_from_slice(&desc_off.to_le_bytes());
    let root_off = push_rec(&mut bytes, &root_rec);

    let phys = bytes.len() as u64;
    bytes[32..40].copy_from_slice(&phys.to_le_bytes());
    bytes[40..48].copy_from_slice(&root_off.to_le_bytes());
    std::fs::write(path, &bytes).unwrap();
}

#[test]
fn ufs2_v3_encrypted_names_clear_and_metadata_modes_scan_and_load_uvip_and_uvim() {
    let tmp = Scratch::new("clear-meta");
    let bank = tmp.0.join("Factory.UFS");
    let wav = pcm_wav(256);
    let uvip = br#"<UVI4>
    <Program Name="Warm Lead">
        <Layers><Layer><Keygroups><Keygroup LowKey="0" HighKey="127">
            <Oscillators><SamplePlayer SamplePath="tone.wav" BaseNote="60"/></Oscillators>
        </Keygroup></Keygroups></Layer></Layers>
    </Program>
</UVI4>"#;
    let uvim = br#"<UVI4>
    <Multi Name="Layer Split"><Parts>
        <Part Name="Main" LowKey="0" HighKey="127" ProgramPath="Lead.UVIP"/>
    </Parts></Multi>
</UVI4>"#;
    build_ufs2_v3(
        &bank,
        "Factory",
        true,
        &[
            FileSpec {
                name: "tone.wav",
                bytes: &wav,
                mode: 0,
            },
            FileSpec {
                name: "Lead.UVIP",
                bytes: uvip,
                mode: 1,
            },
            FileSpec {
                name: "Split.UVIM",
                bytes: uvim,
                mode: 1,
            },
        ],
        None,
    );

    let (progs, prot) = inspect_programs(&bank).unwrap();
    assert_eq!(prot, ProtectionStatus::Open);
    assert_eq!(progs, ["Lead.UVIP", "Split.UVIM"]);

    let inst = load(&bank.join("Lead.UVIP")).unwrap();
    assert_eq!(inst.name, "Warm Lead");
    assert_eq!(inst.samples.len(), 1);
    assert_eq!(inst.samples[0].frames, 256);
    assert!(
        inst.diagnostics
            .iter()
            .all(|d| d.impact != ir::Impact::Broken)
    );

    let multi = load(&bank.join("Split.UVIM")).unwrap();
    assert_eq!(multi.name, "Layer Split");
    assert_eq!(multi.groups.len(), 1);
    assert_eq!(multi.samples.len(), 1);
}

#[test]
fn mode2_uvi4_xml_without_png_recovers_key_and_loads_on_fresh_machine() {
    let tmp = Scratch::new("mode2-uvi4-xml");
    let bank = tmp.0.join("NoPngUvi4.ufs");
    let wav = pcm_wav(128);
    // Real UVI4 `.uvip` format (starts with `<UVI4>\n    <Program`, NO `<?xml` header, NO `.png`!).
    let uvip = b"<UVI4>\n    <Program Name=\"Uvi4 Synth\"><Layers><Layer><Keygroups><Keygroup LowKey=\"0\" HighKey=\"127\"><Oscillators><SamplePlayer SamplePath=\"tone.wav\" BaseNote=\"60\"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program>\n</UVI4>";
    build_ufs2_v3(
        &bank,
        "NoPngUvi4",
        true,
        &[
            FileSpec {
                name: "Lead.uvip",
                bytes: uvip,
                mode: 2,
            },
            FileSpec {
                name: "tone.wav",
                bytes: &wav,
                mode: 2,
            },
        ],
        Some(0), // anchor key at Lead.uvip (no PNG in bank!)
    );

    let (progs, prot) = inspect_programs(&bank).unwrap();
    assert_eq!(prot, ProtectionStatus::Open);
    assert_eq!(progs, ["Lead.uvip"]);

    let inst = load(&bank.join("Lead.uvip")).unwrap();
    assert_eq!(inst.name, "Uvi4 Synth");
    assert_eq!(inst.samples.len(), 1);
    assert_eq!(inst.samples[0].frames, 128);
    assert!(
        inst.diagnostics
            .iter()
            .all(|d| d.impact != ir::Impact::Broken)
    );
}

#[test]
fn mode2_audio_only_deferred_wav_bank_recovers_key_and_loads_cleanly() {
    let tmp = Scratch::new("mode2-deferred-wav");
    let bank = tmp.0.join("AudioOnlyMode2.ufs");
    let wav = pcm_wav(128);
    // Program is mode 0 (Clear) while audio is mode 2 (Content) — `open_directory`
    // defers `.wav`, so both `directory_protection` and `recover_content_key` must
    // resolve deferred `.wav` candidates.
    let uvip = br#"<UVI4><Program Name="Deferred Wav"><Layers><Layer><Keygroups><Keygroup LowKey="0" HighKey="127"><Oscillators><SamplePlayer SamplePath="tone.wav" BaseNote="60"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program></UVI4>"#;
    build_ufs2_v3(
        &bank,
        "AudioOnlyMode2",
        false,
        &[
            FileSpec {
                name: "tone.wav",
                bytes: &wav,
                mode: 2,
            },
            FileSpec {
                name: "Patch.uvip",
                bytes: uvip,
                mode: 0,
            },
        ],
        Some(0), // anchor key at deferred tone.wav
    );

    let (progs, prot) = inspect_programs(&bank).unwrap();
    assert_eq!(prot, ProtectionStatus::Open);
    assert_eq!(progs, ["Patch.uvip"]);

    let inst = load(&bank.join("Patch.uvip")).unwrap();
    assert_eq!(inst.name, "Deferred Wav");
    assert_eq!(inst.samples.len(), 1);
    assert_eq!(inst.samples[0].frames, 128);
    assert!(
        inst.diagnostics
            .iter()
            .all(|d| d.impact != ir::Impact::Broken)
    );
}

#[test]
fn audio_only_ilok_mode3_bank_is_reported_honestly_as_pace_ilok_protected() {
    let tmp = Scratch::new("audio-ilok");
    let bank = tmp.0.join("HardwareIlok.ufs");
    let wav = pcm_wav(64);
    let uvip = br#"<UVI4><Program Name="Locked"><Layers/></Program></UVI4>"#;
    build_ufs2_v3(
        &bank,
        "HardwareIlok",
        true,
        &[
            FileSpec {
                name: "locked.wav",
                bytes: &wav,
                mode: 3, // PACE/iLok hardware-locked
            },
            FileSpec {
                name: "Patch.uvip",
                bytes: uvip,
                mode: 0,
            },
        ],
        None,
    );

    let (progs, prot) = inspect_programs(&bank).unwrap();
    assert_eq!(progs, ["Patch.uvip"]);
    assert!(
        prot.is_protected(),
        "audio-only mode 3 must report Protected"
    );
    assert_eq!(prot.system(), Some(&ProtectionSystem::PaceIlok));
    assert_eq!(inspect_protection(&bank).unwrap(), prot);
}

#[test]
fn windows_and_verbatim_bank_paths_are_recognized_cross_platform() {
    for p in [
        r"C:\Users\Public\Documents\UVISoundBanks\Falcon Factory.ufs",
        r"C:\Users\Public\Documents\UVISoundBanks\Falcon Factory.ufs\Presets\Lead.uvip",
        r"C:\Users\Public\Documents\UVISoundBanks\Falcon Factory.ufs/Presets/Lead.uvip",
        r"\\?\C:\Users\Public\Documents\UVISoundBanks\Falcon Factory.ufs\Presets\Lead.uvip",
        r"\\?\C:\Users\Public\Documents\UVISoundBanks\Falcon Factory.UFS/Presets/Split.UVIM",
        r"\\?\UNC\nas\libraries\UVI\Bank.ufs\Presets\Pad.m5p",
        "/Volumes/SSD/UVISoundBanks/Bank.UFS/Presets/Lead.UVIP",
    ] {
        assert!(is_uvi(Path::new(p)), "should recognize UVI path: {p}");
    }
    assert!(!is_uvi(Path::new(r"C:\Users\Alice\Kontakt\Piano.nki")));
}
