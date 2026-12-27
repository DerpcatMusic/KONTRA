//! Merit-based integration tests for SD3/Toontrack P0-1..P0-4 parity:
//! - P0-1: Hierarchical `ttfs` (`StackPack*`) + `soundstats.dat`
//! - P0-2: `.s3p`, `.s3m`, `.ezd`, `compoundpresetconf`, `mixpresetconf`, `CombinedPresets`
//! - P0-3: Cross-library X-Drums (`instbox`/`xpad` library ID, `micmap`, `mastermics`, `stack`)
//! - P0-4: External preset SDX library roots via `LoadCx::with_library_roots`

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::too_many_arguments
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kontra_format::{
    Confidence, EntryRef, Format, FormatError, LoadCx, LoadOptions, Notes, ProtectionStatus,
    ScanEntry, ScanSink,
};
use kontra_format_toontrack::{Toontrack, config, format, text};

/// Minimal valid 16-bit mono PCM RIFF/WAVE take of `frames` silent frames.
fn pcm_wave(frames: u32) -> Vec<u8> {
    let data_len = frames * 2;
    let riff_len = 4 + (8 + 16) + (8 + data_len);
    let mut out = Vec::with_capacity((riff_len + 8) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&44_100u32.to_le_bytes());
    out.extend_from_slice(&88_200u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    out
}

/// Builds a minimal valid `RIFF ttbw` bank containing one hit across `mics`.
fn build_bank(mics: &[&str], hit_name: &str, take_bytes: &[u8]) -> Vec<u8> {
    let mut oidx = Vec::new();
    // P=4, version=1, rec_size=10, grp_hdr=2, grp_count_width=1
    oidx.extend_from_slice(&[4, 1, 10, 2, 1]);
    oidx.push(u8::try_from(mics.len()).unwrap());
    for m in mics {
        oidx.extend_from_slice(m.as_bytes());
        oidx.push(0);
    }
    oidx.extend_from_slice(hit_name.as_bytes());
    oidx.push(0);
    oidx.extend_from_slice(&0u32.to_le_bytes());
    oidx.push(u8::try_from(mics.len()).unwrap());
    let mut data = Vec::new();
    for (idx, _) in mics.iter().enumerate() {
        oidx.push(u8::try_from(idx).unwrap());
        oidx.push(1); // 1 take
        let off = u32::try_from(data.len()).unwrap();
        let sz = u32::try_from(take_bytes.len()).unwrap();
        oidx.extend_from_slice(&off.to_le_bytes());
        oidx.push(b'A');
        oidx.push(1);
        oidx.extend_from_slice(&sz.to_le_bytes());
        data.extend_from_slice(take_bytes);
    }
    let oidx_pad = oidx.len() & 1;
    let data_pad = data.len() & 1;
    let riff_len = 4 + 8 + oidx.len() + oidx_pad + 8 + data.len() + data_pad;
    let mut out = Vec::with_capacity(riff_len + 8);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&u32::try_from(riff_len).unwrap().to_le_bytes());
    out.extend_from_slice(b"ttbw");
    out.extend_from_slice(b"oidx");
    out.extend_from_slice(&u32::try_from(oidx.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&oidx);
    if oidx_pad != 0 {
        out.push(0);
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&data);
    if data_pad != 0 {
        out.push(0);
    }
    out
}

/// Builds a hierarchical `ttfs` with a `Sounds` directory holding `files`.
fn build_stackpack(files: &[(&str, &[u8])]) -> Vec<u8> {
    let root_entry = 8 + "Sounds".len() + 1;
    let sub_at = 20 + root_entry;
    let sub_table: usize = 4 + files.iter().map(|(n, _)| 8 + n.len() + 1).sum::<usize>();
    let mut offset = sub_at + sub_table;
    let mut out = b"ttfs".to_vec();
    out.extend([0; 12]);
    out.extend(1u32.to_le_bytes());
    out.extend(u32::try_from(sub_at).unwrap().to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(b"Sounds\0");
    out.extend(u32::try_from(files.len()).unwrap().to_le_bytes());
    for (name, body) in files {
        out.extend(u32::try_from(offset).unwrap().to_le_bytes());
        out.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
        out.extend(name.as_bytes());
        out.push(0);
        offset += body.len();
    }
    for (_, body) in files {
        out.extend(*body);
    }
    out
}

/// Writes a minimal synthetic SDX library to `dir`.
fn write_synthetic_library(
    dir: &Path,
    lib_id: &str,
    pos_name: &str,
    drum_code: &str,
    drum_id: &str,
    pad_name: &str,
    midi_note: u16,
    mics: &[&str],
    pack_in_stackpack: bool,
    use_soundstats_dat: bool,
) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("Name"), format!("\"{lib_id}\" {lib_id}\n")).unwrap();
    let mut micconf = String::new();
    for m in mics {
        micconf.push_str(&format!("{m} {{\npan 0.5\nvolume 1\n}}\n"));
    }
    std::fs::write(dir.join("micconf"), micconf).unwrap();
    let close = mics[0];
    let uberconf = format!(
        "sticks {{\n\"Drumsticks\" DS\n}}\n\
         kicktools {{\n\"Felt\" FK\n}}\n\
         padconfigs {{\nSDX padconf\n}}\n\
         positions {{\n\
           {pos_name} 01 {{\n\
             close {close}\n\
             {drum_code} {drum_id} \"{drum_code}\"\n\
             pads {{\n\
               {pad_name} HIT \"Hit\"\n\
             }}\n\
           }}\n\
         }}\n"
    );
    std::fs::write(dir.join("uberconf"), uberconf).unwrap();
    let padconf = format!(
        "pad {pad_name} {{\n\
           usemic {}\n\
         }}\n\
         alias {pad_name} {midi_note}\n",
        mics.join(" ")
    );
    std::fs::write(dir.join("padconf"), padconf).unwrap();
    std::fs::write(dir.join("instrumentgroups"), "").unwrap();

    let hit_name = format!("{drum_id}_01_DS_HIT");
    let take = pcm_wave(128);
    let bank = build_bank(mics, &hit_name, &take);
    let mut header = String::new();
    for m in mics {
        header.push_str(&format!("\"{m}\" "));
    }
    header.push_str("\"_intensity\" \"_pack0\" \"_loop\"\n");
    let mut row = String::from("1 0.8");
    for _ in mics {
        row.push_str(" 128 0 0 0");
    }
    row.push_str(" 0 -1\n");
    let stats_text = format!("{header}\"{hit_name}_A\"\n{row}");
    let stats_name = if use_soundstats_dat {
        "soundstats.dat"
    } else {
        "soundstats"
    };

    if pack_in_stackpack {
        let pack = build_stackpack(&[("soundb0.obw", &bank), (stats_name, stats_text.as_bytes())]);
        std::fs::write(dir.join("StackPack"), pack).unwrap();
    } else {
        std::fs::create_dir_all(dir.join("Sounds")).unwrap();
        std::fs::write(dir.join("Sounds/soundb0.obw"), bank).unwrap();
        std::fs::write(dir.join("Sounds").join(stats_name), stats_text).unwrap();
    }
}

struct CollectSink(Vec<ScanEntry>);
impl ScanSink for CollectSink {
    fn entry(&mut self, entry: ScanEntry) {
        self.0.push(entry);
    }
    fn issue(&mut self, _path: &Path, _reason: String, _protection: ProtectionStatus) {}
}

#[test]
fn p0_1_stackpack_only_library_with_soundstats_dat_loads_end_to_end() {
    let root = std::env::temp_dir().join(format!("kontra-sd3-p01-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let lib_dir = root.join("SL-PACKONLY");
    write_synthetic_library(
        &lib_dir,
        "SL-PACKONLY",
        "Kick",
        "K1",
        "KD01",
        "kickR",
        36,
        &["Kick"],
        true,
        true,
    );
    let preset_path = root.join("external.s3p");
    std::fs::write(
        &preset_path,
        "#V 2.0\nHQ {\nsoundlib \"SL-PACKONLY\"\n}\ndrums {\nsticks \"Drumsticks\"\n\"Kick\" \"K1\"\n}\n",
    )
    .unwrap();

    let inst = format::load(&preset_path, std::slice::from_ref(&root)).unwrap();
    assert_eq!(inst.samples.len(), 1, "should load sample from StackPack");
    assert!(
        inst.samples[0].file.ends_with("StackPack"),
        "sample should point at StackPack, got {:?}",
        inst.samples[0].file
    );
    assert!(
        inst.samples[0].offset > 0,
        "sample offset should include ttfs member offset"
    );
    assert_eq!(inst.samples[0].frames, 128);
    assert_eq!(inst.samples[0].rate, 44_100);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn p0_2_extensions_compoundpresetconf_mixpresetconf_and_combined_presets() {
    let root = std::env::temp_dir().join(format!("kontra-sd3-p02-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let lib_dir = root.join("SL-P02");
    write_synthetic_library(
        &lib_dir,
        "SL-P02",
        "Snare",
        "S1",
        "SD01",
        "snareR",
        38,
        &["SnareTop"],
        false,
        false,
    );

    // Sniff all new extensions
    for ext in ["s20", "sd3p", "s3p", "s3m", "ezd", "ezp"] {
        let p = root.join(format!("test.{ext}"));
        assert_eq!(Toontrack.sniff(&p, b"#V 2.0\n"), Confidence::Exact, "{ext}");
    }

    // Write compoundpresetconf + mixpresetconf inside the library
    let compound = r#"#Version 1.4.0
submenu "Factory Presets"
"First Kit" {
version 4
drums {
sticks "Drumsticks"
"Snare" "S1"
}
padvol {
pad snareR {
pvolume 0.5
}
}
padpitch {
pad snareR {
pitch 1.25
}
}
padpoly {
pad snareR {
maxpoly 3
}
}
padcontrol {
pad snareR {
velvol
}
}
padsoftvel {
pad snareR {
velocityknee L 40
}
}
midinode {
node "RemapNode" {
n 38 {
vels 0 127
}
}
m "RemapNode" 40
}
}
"Second Kit" {
version 4
drums {
sticks "Drumsticks"
"Snare" "S1"
}
}
"#;
    std::fs::write(lib_dir.join("compoundpresetconf"), compound).unwrap();
    let mixconf = r#""Bright Mix" {
SnareTop {
pan 0.75
volume 0.5
phasereverse 0
nobleed 0
xtrafade 0
leakvol 1
solo 0
mute 0
}
}
"#;
    std::fs::write(lib_dir.join("mixpresetconf"), mixconf).unwrap();

    // Scan discovers both virtual compound presets with unique paths
    let mut sink = CollectSink(Vec::new());
    Toontrack.scan(&lib_dir, &mut sink).unwrap();
    let names: Vec<&str> = sink.0.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["First Kit", "Second Kit"]);
    assert_ne!(sink.0[0].path, sink.0[1].path);

    // Load "First Kit" with mix_preset overlay and verify pad laws + midinode + mix overlay
    let mut overrides = BTreeMap::new();
    overrides.insert("mix_preset".to_owned(), "Bright Mix".to_owned());
    let inst = format::load_with_options(&sink.0[0].path, std::slice::from_ref(&root), &overrides)
        .unwrap();
    assert_eq!(inst.name, "First Kit");
    assert_eq!(inst.samples.len(), 1);
    // midinode `m "RemapNode" 40` must wire note 40 in addition to note 38
    let keys: Vec<u8> = inst
        .groups
        .iter()
        .flat_map(|g| g.zones.iter().flat_map(|z| z.keys.clone()))
        .collect();
    assert!(keys.contains(&38), "default note 38 missing: {keys:?}");
    assert!(keys.contains(&40), "midinode note 40 missing: {keys:?}");
    // mix_preset "Bright Mix" set SnareTop pan=0.75 -> IR pan = 0.5
    let snare_bus = inst.buses.iter().find(|b| b.name == "SnareTop").unwrap();
    assert!((snare_bus.pan - 0.5).abs() < 1e-3, "pan={}", snare_bus.pan);

    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn p0_3_cross_library_xdrum_micmap_and_stack_loads_both_libraries() {
    let root = std::env::temp_dir().join(format!("kontra-sd3-p03-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);

    let main_dir = root.join("SL-MAIN");
    write_synthetic_library(
        &main_dir,
        "SL-MAIN",
        "Kick",
        "K1",
        "KD01",
        "kickR",
        36,
        &["Kick"],
        false,
        false,
    );

    let extra_dir = root.join("SL-EXTRA");
    write_synthetic_library(
        &extra_dir,
        "SL-EXTRA",
        "Shaker",
        "SH1",
        "SH01",
        "shakerA",
        54,
        &["PercClose", "PercAmb"],
        false,
        false,
    );

    // Preset: main kit from SL-MAIN, cross-library X-drum from SL-EXTRA,
    // mapping PercClose -> Kick (index 0) and leaving PercAmb as its own X-mic.
    let preset_path = root.join("cross.sd3p");
    let preset_text = r#"SAMPLER {
HQ {
soundlib "SL-MAIN"
}
instbox 0 {
xpad 0 SL-MAIN {
pos "Kick"
}
drum "KD01" "Drumsticks"
}
instbox 1 {
xpad 1 SL-EXTRA {
pos "Shaker"
mastermics {
"Kick" "Kick In" 0 0
}
micmap {
"PercClose" "Shaker" 0 0
"PercAmb" "Shaker Amb" 0 -1
}
}
drum "SH01" "Drumsticks"
}
}
"#;
    std::fs::write(&preset_path, preset_text).unwrap();

    let inst = format::load(&preset_path, std::slice::from_ref(&root)).unwrap();
    let files: Vec<PathBuf> = inst.samples.iter().map(|s| s.file.clone()).collect();
    assert!(
        files.iter().any(|p| p.starts_with(&main_dir)),
        "missing SL-MAIN sample: {files:?}"
    );
    assert!(
        files.iter().any(|p| p.starts_with(&extra_dir)),
        "missing SL-EXTRA sample: {files:?}"
    );
    // PercAmb was unmapped (-1) so it must get its own X-mic bus
    assert!(
        inst.buses.iter().any(|b| b.name == "PercAmb"),
        "expected X-mic bus PercAmb, got {:?}",
        inst.buses.iter().map(|b| &b.name).collect::<Vec<_>>()
    );
    // PercClose was mapped to Kick (index 0) so no separate PercClose bus
    assert!(
        !inst.buses.iter().any(|b| b.name == "PercClose"),
        "PercClose should have mapped onto Kick bus"
    );

    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn p0_4_external_preset_finds_sdx_library_via_load_cx_library_roots() {
    let root = std::env::temp_dir().join(format!("kontra-sd3-p04-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let libs_dir = root.join("registered-libs");
    let lib_dir = libs_dir.join("SL-EXTERNAL-TEST");
    write_synthetic_library(
        &lib_dir,
        "SL-EXTERNAL-TEST",
        "Kick",
        "K1",
        "KD01",
        "kickR",
        36,
        &["Kick"],
        false,
        false,
    );

    // Preset saved completely outside the library directory tree
    let user_presets = root.join("user-presets");
    std::fs::create_dir_all(&user_presets).unwrap();
    let preset_path = user_presets.join("my-kit.s3p");
    std::fs::write(
        &preset_path,
        "#V 2.0\nHQ {\nsoundlib \"SL-EXTERNAL-TEST\"\n}\ndrums {\nsticks \"Drumsticks\"\n\"Kick\" \"K1\"\n}\n",
    )
    .unwrap();

    // Without library_roots -> NotFound
    let opts = LoadOptions::default();
    let mut notes = Notes::default();
    let mut cx_empty = LoadCx::new(&mut notes, &opts);
    let err = Toontrack
        .load(&EntryRef::new(&preset_path), &mut cx_empty)
        .unwrap_err();
    assert!(
        matches!(err, FormatError::NotFound { .. }),
        "expected NotFound without library_roots, got {err:?}"
    );

    // With library_roots configured on LoadCx -> loads cleanly!
    let mut notes2 = Notes::default();
    let mut cx = LoadCx::new(&mut notes2, &opts).with_library_roots(vec![libs_dir]);
    let inst = Toontrack
        .load(&EntryRef::new(&preset_path), &mut cx)
        .unwrap();
    assert_eq!(inst.samples.len(), 1);

    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn corpus_real_compoundpresetconf_mixpresetconf_and_combined_presets() {
    let Some(avatar) = format::installed_library("SL-AVATAR") else {
        return;
    };
    // 1. Real SL-Avatar/compoundpresetconf
    let comp_path = avatar.join("compoundpresetconf");
    if comp_path.is_file() {
        let nodes = text::parse_bytes(&std::fs::read(&comp_path).unwrap()).unwrap();
        let mut unknown = config::Unknowns::default();
        let presets = config::compound_presets(&nodes, &mut unknown);
        assert_eq!(
            presets.len(),
            19,
            "SL-Avatar compoundpresetconf has 19 presets"
        );
        assert_eq!(presets[0].name, "Avatar Natural");

        // Load "Avatar Natural" through Toontrack::load using LoadCx::with_library_roots
        let opts = LoadOptions::default();
        let mut notes = Notes::default();
        let mut cx = LoadCx::new(&mut notes, &opts)
            .with_library_roots(vec![avatar.parent().unwrap().to_path_buf()]);
        let inst = Toontrack
            .load(
                &EntryRef::with_member(&comp_path, "Avatar Natural"),
                &mut cx,
            )
            .unwrap();
        assert_eq!(inst.name, "Avatar Natural");
        assert!(!inst.samples.is_empty());
    }

    // 2. Real SL-Avatar/mixpresetconf
    let mix_path = avatar.join("mixpresetconf");
    if mix_path.is_file() {
        let nodes = text::parse_bytes(&std::fs::read(&mix_path).unwrap()).unwrap();
        let mut unknown = config::Unknowns::default();
        let mixes = config::mix_presets(&nodes, &mut unknown);
        assert!(!mixes.is_empty());
        assert_eq!(mixes[0].name, "Default Buss Routing");
    }

    // 3. Real CombinedPresets/SL-Avatar/Bulb Avatar Pack (if installed)
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let bulb = home.join(
            ".wine/drive_c/ProgramData/Toontrack/Superior2/CombinedPresets/SL-Avatar/Bulb Avatar Pack",
        );
        if bulb.is_file() {
            let nodes = text::parse_bytes(&std::fs::read(&bulb).unwrap()).unwrap();
            let mut unknown = config::Unknowns::default();
            let presets = config::compound_presets(&nodes, &mut unknown);
            assert!(presets.len() >= 5);
            let tight = presets
                .iter()
                .find(|p| p.name == "Tight and Clicky")
                .expect("Tight and Clicky preset");
            assert!(
                !tight.preset.boxes.is_empty(),
                "Tight and Clicky has xpads X-drums"
            );
            assert_eq!(tight.preset.boxes[0].soundlib.as_deref(), Some("SL-AVATAR"));
        }
    }
}

fn build_flat_ttfs(files: &[(&str, &[u8])]) -> Vec<u8> {
    let table_len: usize = 4 + files.iter().map(|(n, _)| 8 + n.len() + 1).sum::<usize>();
    let mut offset = 16 + table_len;
    let mut out = b"ttfs".to_vec();
    out.extend([0u8; 12]);
    out.extend(u32::try_from(files.len()).unwrap().to_le_bytes());
    for (name, body) in files {
        out.extend(u32::try_from(offset).unwrap().to_le_bytes());
        out.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
        out.extend(name.as_bytes());
        out.push(0);
        offset += body.len();
    }
    for (_, body) in files {
        out.extend(*body);
    }
    out
}

#[test]
fn presetless_sd3_configs_and_sounds_stackpack_synthesize_default_kit_and_dispatch_ui() {
    let root = std::env::temp_dir().join(format!("kontra-sd3-configs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let lib_dir = root.join("SL-SD3_Elec");
    std::fs::create_dir_all(lib_dir.join("Sounds")).unwrap();
    std::fs::write(
        lib_dir.join("Name"),
        b"\"SD3 Electronic\" SL-SD3_ELECTRONIC\n",
    )
    .unwrap();

    let uberconf = b"sticks {\n\"Drumsticks\" DS\n}\n\
        kicktools {\n\"Felt\" FK\n}\n\
        padconfigs {\nSDX GM-padconf\n}\n\
        positions {\n\
          Kick 01 {\n\
            close Kick\n\
            K808 KD01 \"808 Kick\"\n\
            K909 KD02 \"909 Kick\"\n\
            pads {\n\
              kickR HIT \"Hit\"\n\
            }\n\
          }\n\
        }\n";
    let micconf = b"mic {\nname Kick\npan 0.5\nvolume 1\n}\n";
    let padconf = b"pad kickR {\nusemic Kick\n}\nalias kickR 36\n";
    let configs = build_flat_ttfs(&[
        ("uberconf", uberconf),
        ("micconf", micconf),
        ("GM-padconf", padconf),
        ("instrumentgroups", b"\n"),
    ]);
    std::fs::write(lib_dir.join("Configs"), configs).unwrap();

    let take = pcm_wave(96);
    let bank_kd01 = build_bank(&["Kick"], "KD01_01_DS_HIT", &take);
    let stats = b"\"Kick\" \"_intensity\" \"_pack0\" \"_loop\"\n\"KD01_01_DS_HIT_A\"\n1 0.8 96 0 0 0 0 -1\n";
    let stackpack = build_stackpack(&[("soundb0.obw", &bank_kd01), ("soundstats.dat", stats)]);
    std::fs::write(lib_dir.join("Sounds/StackPack0"), stackpack).unwrap();

    // 1. Scan discovers the synthesized virtual factory kit path `<lib_dir>/Configs/SD3 Electronic`.
    let mut sink = CollectSink(Vec::new());
    Toontrack.scan(&root, &mut sink).unwrap();
    assert_eq!(sink.0.len(), 1);
    let virt_path = &sink.0[0].path;
    assert_eq!(virt_path, &lib_dir.join("Configs/SD3 Electronic"));
    assert_eq!(sink.0[0].name, "SD3 Electronic");

    // 2. `is_preset` and `Registry::sniff_file` recognize both virtual Configs and virtual compound paths.
    assert!(format::is_preset(virt_path));
    let mut reg = kontra_format::Registry::new();
    reg.register(Toontrack);
    let (sniff_fmt, sniff_conf) = reg
        .sniff_file(virt_path)
        .unwrap()
        .expect("sniff Configs kit");
    assert_eq!(sniff_fmt.id(), Toontrack::ID);
    assert_eq!(sniff_conf, Confidence::Exact);

    // 3. Load synthesized default kit end-to-end and inspect_kit UI model.
    let mut notes = Notes::default();
    let opts = LoadOptions::default();
    let mut cx = LoadCx::new(&mut notes, &opts).with_library_roots(vec![root.clone()]);
    let inst = Toontrack.load(&EntryRef::new(virt_path), &mut cx).unwrap();
    assert_eq!(inst.name, "SD3 Electronic");
    assert_eq!(inst.samples.len(), 1);
    assert_eq!(inst.samples[0].frames, 96);
    assert!(inst.samples[0].file.ends_with("StackPack0"));

    let kit_view =
        format::inspect_kit(virt_path, std::slice::from_ref(&root), &BTreeMap::new()).unwrap();
    assert_eq!(kit_view.library_dir, lib_dir);
    assert!(!kit_view.kit.pads.is_empty());

    // 4. Virtual compound path also returns `is_preset(...) == true` and sniffs `Confidence::Exact`.
    let comp_lib = root.join("SL-CompUI");
    write_synthetic_library(
        &comp_lib,
        "SL-COMPUI",
        "Snare",
        "S1",
        "SD01",
        "snareR",
        38,
        &["SnareTop"],
        false,
        false,
    );
    let comp_file = comp_lib.join("compoundpresetconf");
    std::fs::write(
        &comp_file,
        "#Version 1.4.0\n\"Warm Snare\" {\nversion 4\ndrums {\nsticks \"Drumsticks\"\n\"Snare\" \"S1\"\n}\n}\n",
    )
    .unwrap();
    let virt_comp = comp_file.join("Warm Snare");
    assert!(format::is_preset(&virt_comp));
    let (_, c_conf) = reg
        .sniff_file(&virt_comp)
        .unwrap()
        .expect("sniff compound kit");
    assert_eq!(c_conf, Confidence::Exact);
    let comp_view =
        format::inspect_kit(&virt_comp, std::slice::from_ref(&root), &BTreeMap::new()).unwrap();
    assert_eq!(comp_view.library_dir, comp_lib);

    std::fs::remove_dir_all(&root).unwrap();
}
