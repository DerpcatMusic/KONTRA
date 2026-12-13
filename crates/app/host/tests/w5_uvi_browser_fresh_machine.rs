//! End-to-end fresh-machine UVI browser scan -> preset listing -> Rack load -> real audio render.
#![cfg(test)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use kontra_engine::{Event, HostNote};
use kontra_host::browser::Browser;
use kontra_host::rack::Rack;
use kontra_library::{Format, ProtectionSystem};
use kontra_stream::{Store, StoreConfig};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
const DIRECTORY_TAG: u32 = 0x2fba_3632;
const FILE_TAG: u32 = 0x6758_50e4;
const DESCRIPTOR_TAG: u32 = 0x1847_b398;
const TABLE_TAG: u32 = 0x3ca8_6aaf;

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kontra-host-uvi-{label}-{}-{}",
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

fn tone_wav(frames: usize) -> Vec<u8> {
    let data_bytes = (frames * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        let s =
            ((i as f32 * 2.0 * std::f32::consts::PI * 440.0 / RATE as f32).sin() * 20_000.0) as i16;
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

/// Builds a self-contained UFS2 v3 bank with a linked directory tree.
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

fn wait_for_scan(browser: &mut Browser) {
    let start = Instant::now();
    while browser.scanning() && start.elapsed() < Duration::from_secs(10) {
        browser.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!browser.scanning(), "browser scan timed out");
}

#[test]
fn fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio() {
    let tmp = Scratch::new("fresh-e2e");
    let config = tmp.0.join("config");
    let cache = tmp.0.join("cache");
    let banks_root = tmp.0.join("Libraries");
    let uvi_dir = banks_root.join("UVISoundBanks");
    let loose_dir = banks_root.join("Loose UVI");
    std::fs::create_dir_all(&uvi_dir).unwrap();
    std::fs::create_dir_all(loose_dir.join("Samples")).unwrap();

    let wav = tone_wav(4096);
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
    let (mut rack, mut audio) = Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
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
