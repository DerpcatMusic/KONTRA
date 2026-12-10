//! End-to-end Toontrack kit view & drum swap tests (steps 7–8, G6/G7/G8).
//!
//! - Synthetic library test (always runs): verifies kit view attachment, drum
//!   swap via `Rack::rebuild_option`, changed pad samples vs unchanged pad
//!   samples, mixer-edit preservation across swap, and `SavedPart` persistence.
//! - Real SL-Avatar benchmark/oracle test (skips when library is absent):
//!   measures swap latency, verifies unchanged samples stay resident in the
//!   stream store, verifies mixer edits survive, and verifies every drum
//!   widget in the refreshed kit view maps to a sounding zone.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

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
            riff: ttpw(1, frames, seed),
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
    let root = std::env::temp_dir().join(format!("kontra-host-sdx-roots-{}", std::process::id()));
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
