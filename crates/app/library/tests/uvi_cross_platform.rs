//! Cross-platform & fresh-machine discovery, scanning, and caching tests for UVI libraries.
#![cfg(test)]
#![cfg(feature = "compat")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use kontra_library::discover::uvi_soundbank_folders;
use kontra_library::{
    BankError, BankListing, Cache, Format, Progress, ProtectionStatus, ProtectionSystem, Root,
    scan_incremental, scan_with_inspector,
};

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kontra-lib-uvi-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, content).unwrap();
        p
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn root(path: &Path) -> Root {
    Root {
        path: path.to_path_buf(),
        single: false,
        auto: false,
    }
}

#[test]
fn uvi_settings_xml_and_macos_plists_parse_all_real_world_formats() {
    // 1. Windows JUCE UVIWorkstation.settings / Falcon.settings with double-escaped XML inside attribute
    let juce_win = r#"<?xml version="1.0" encoding="UTF-8"?>
<PROPERTIES>
  <VALUE name="SoundBanksFolders" val="&lt;?xml version=&quot;1.0&quot;?&gt;&#10;&lt;SearchPaths&gt;&#10;  &lt;folder recursive=&quot;true&quot; path=&quot;D:\Audio\UVI &amp;amp; Co&quot; indexed=&quot;true&quot;/&gt;&#10;  &lt;folder path=&quot;E:\CustomLibraries\Falcon&quot;/&gt;&#10;&lt;/SearchPaths&gt;"/>
</PROPERTIES>"#;
    assert_eq!(
        uvi_soundbank_folders(juce_win),
        [r"D:\Audio\UVI & Co", r"E:\CustomLibraries\Falcon"]
    );

    // 2. Direct `<SoundBankPath>`, `<Directory>`, and semicolon-separated VALUE list
    let legacy_win = r#"<Settings>
        <SoundBankPath>C:\Program Files\UVISoundBanks</SoundBankPath>
        <Directories><Directory>F:\Samples\UVI\</Directory></Directories>
        <VALUE name="SoundBanksFolders" val="G:\Banks1;H:\Banks 2\"/>
    </Settings>"#;
    assert_eq!(
        uvi_soundbank_folders(legacy_win),
        [
            r"C:\Program Files\UVISoundBanks",
            r"F:\Samples\UVI",
            r"G:\Banks1",
            r"H:\Banks 2",
        ]
    );

    // 3. macOS XML plist with escaped `<SearchPaths>` string AND `<array><string>` form
    let macos_plist_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>SoundBanksFolders</key>
  <string>&lt;?xml version="1.0"?&gt;
&lt;SearchPaths&gt;
  &lt;folder indexed="true" path="/Volumes/SSD/UVI Libraries/" /&gt;
&lt;/SearchPaths&gt;</string>
</dict></plist>"#;
    assert_eq!(
        uvi_soundbank_folders(macos_plist_xml),
        ["/Volumes/SSD/UVI Libraries"]
    );

    let macos_plist_array = r#"<plist version="1.0"><dict>
  <key>SoundBanksFolders</key>
  <array>
    <string>/Library/Application Support/UVISoundBanks</string>
    <string>/Users/alice/Music/Falcon &amp; UVI</string>
  </array>
</dict></plist>"#;
    assert_eq!(
        uvi_soundbank_folders(macos_plist_array),
        [
            "/Library/Application Support/UVISoundBanks",
            "/Users/alice/Music/Falcon & UVI",
        ]
    );
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn uvi_pref_dirs_reads_utf16_settings_and_trusts_arbitrary_non_soundbank_folders() {
    let tmp = Scratch::new("utf16-prefs");
    tmp.write("system.reg", "");
    // Arbitrary folder name (NO "soundbank" in name) with nested `.ufs` in subfolder.
    let custom_dir = tmp.0.join("MyCustomGear/Falcon Factory");
    std::fs::create_dir_all(&custom_dir).unwrap();
    std::fs::write(custom_dir.join("Falcon Factory.ufs"), b"").unwrap();
    let custom_parent = tmp.0.join("MyCustomGear");

    // Write UTF-16LE BOM `UVIWorkstation.settings` inside Wine prefix AppData\Roaming\UVIWorkstation.
    let win_path = format!("Z:{}", custom_parent.display()).replace('/', "\\");
    let xml = format!(
        "<?xml version=\"1.0\"?>\n<PROPERTIES>\n  <VALUE name=\"SoundBanksFolders\" val=\"&lt;SearchPaths&gt;&lt;folder path=&quot;{win_path}&quot;/&gt;&lt;/SearchPaths&gt;\"/>\n</PROPERTIES>\n"
    );
    let mut utf16 = vec![0xFFu8, 0xFEu8];
    for unit in xml.encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    let settings = tmp
        .0
        .join("drive_c/users/alice/AppData/Roaming/UVIWorkstation/UVIWorkstation.settings");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, &utf16).unwrap();

    let found = kontra_library::discover::in_prefix(&tmp.0);
    assert!(
        found.contains(&custom_parent),
        "expected arbitrary configured folder {custom_parent:?} in {found:?}"
    );
}

#[test]
fn multi_bank_uvisoundbanks_folder_splits_each_ufs_independently_and_discovers_nested_banks() {
    let tmp = Scratch::new("multi-bank");
    tmp.write(
        "UVISoundBanks/OpenOne.ufs",
        "Presets/Lead.uvip\nMultis/Combo.uvim",
    );
    tmp.write("UVISoundBanks/LockedIlok.ufs", "locked");
    tmp.write("UVISoundBanks/UPPERCASE.UFS", "Synth/Pad.UVIP");
    tmp.write(
        "UVISoundBanks/Falcon Factory/Falcon Factory.ufs",
        "Keys/Piano.uvip",
    );

    let inspect = |bank: &Path| {
        let content = std::fs::read_to_string(bank).unwrap();
        if content == "locked" {
            Err(BankError::protected(ProtectionStatus::protected(
                ProtectionSystem::PaceIlok,
                "PACE/iLok hardware license required",
            )))
        } else {
            Ok(BankListing {
                presets: content.lines().map(String::from).collect(),
                protection: ProtectionStatus::Open,
            })
        }
    };

    let mut cache = Cache::default();
    let catalog =
        scan_with_inspector(&[root(&tmp.0)], &Progress::default(), &mut cache, &inspect).unwrap();

    assert_eq!(catalog.libraries.len(), 4, "{:?}", catalog.libraries);
    for (name, expected_open, expected_presets) in [
        ("OpenOne", true, 2),
        ("LockedIlok", false, 0),
        ("UPPERCASE", true, 1),
        ("Falcon Factory", true, 1),
    ] {
        let lib = catalog
            .libraries
            .iter()
            .find(|l| l.name == name)
            .unwrap_or_else(|| panic!("missing library {name} in {:?}", catalog.libraries));
        assert_eq!(lib.format, Format::Uvi, "{name}");
        assert_eq!(lib.protection.is_open(), expected_open, "{name}");
        assert_eq!(lib.presets.len(), expected_presets, "{name}");
    }
    let open_one = catalog
        .libraries
        .iter()
        .find(|l| l.name == "OpenOne")
        .unwrap();
    assert_eq!(open_one.multis, 1, ".uvim counted as multi");
}

#[test]
fn loose_uvip_uvim_m5p_root_folder_and_single_ufs_file_scan_cleanly() {
    let tmp = Scratch::new("loose-and-single");
    let loose_dir = tmp.0.join("My Falcon Patches");
    std::fs::create_dir_all(&loose_dir).unwrap();
    std::fs::write(loose_dir.join("Lead.uvip"), "").unwrap();
    std::fs::write(loose_dir.join("Split.UVIM"), "").unwrap();
    std::fs::write(loose_dir.join("Legacy.m5p"), "").unwrap();

    let single_ufs = tmp.write("Standalone/Solo.UFS", "Patches/Flute.uvip");

    let inspect = |bank: &Path| {
        let content = std::fs::read_to_string(bank).unwrap();
        Ok(BankListing {
            presets: content.lines().map(String::from).collect(),
            protection: ProtectionStatus::Open,
        })
    };

    let mut cache = Cache::default();
    let catalog = scan_with_inspector(
        &[root(&loose_dir), root(&single_ufs)],
        &Progress::default(),
        &mut cache,
        &inspect,
    )
    .unwrap();

    assert_eq!(catalog.libraries.len(), 2, "{:?}", catalog.libraries);
    let loose = catalog
        .libraries
        .iter()
        .find(|l| l.name == "My Falcon Patches")
        .unwrap();
    assert_eq!(loose.format, Format::Uvi);
    assert_eq!(loose.presets.len(), 3);
    assert_eq!(loose.multis, 1);

    let solo = catalog.libraries.iter().find(|l| l.name == "Solo").unwrap();
    assert_eq!(solo.format, Format::Uvi);
    assert_eq!(solo.presets.len(), 1);
}

#[test]
fn scan_incremental_rechecks_protected_library_and_never_caches_transient_failures() {
    let tmp = Scratch::new("recheck-and-transient");
    let protected_bank = tmp.write("Recoverable.ufs", "Presets/Pad.uvip");
    let flaky_bank = tmp.write("Flaky.ufs", "Presets/Bass.uvip");

    // First scan: Recoverable is Protected, Flaky hits a transient non-DRM error.
    let first_inspect = |bank: &Path| {
        if bank == protected_bank {
            Ok(BankListing {
                presets: vec!["Presets/Pad.uvip".into()],
                protection: ProtectionStatus::protected(
                    ProtectionSystem::PaceIlok,
                    "locked initially",
                ),
            })
        } else {
            Err(BankError::failed("temporary sharing violation"))
        }
    };
    let mut cache = Cache::default();
    let first = scan_incremental(
        &[root(&tmp.0)],
        &Progress::default(),
        &mut cache,
        &first_inspect,
        &[],
    )
    .unwrap();
    assert_eq!(first.libraries.len(), 1);
    assert!(first.libraries[0].protection.is_protected());

    // Now key is cached for Recoverable (invalidated in cache) and Flaky is readable.
    // Even passing `first.libraries` as `previous` (same mtime!), BOTH must become Open!
    assert_eq!(cache.invalidate_protected(|p| p == protected_bank), 1);
    let second_inspect = |bank: &Path| {
        if bank == flaky_bank {
            Ok(BankListing {
                presets: vec!["Presets/Bass.uvip".into()],
                protection: ProtectionStatus::Open,
            })
        } else {
            Ok(BankListing {
                presets: vec!["Presets/Pad.uvip".into()],
                protection: ProtectionStatus::Open,
            })
        }
    };
    let second = scan_incremental(
        &[root(&tmp.0)],
        &Progress::default(),
        &mut cache,
        &second_inspect,
        &first.libraries,
    )
    .unwrap();

    assert_eq!(second.libraries.len(), 2, "{:?}", second.libraries);
    assert!(
        second.libraries.iter().all(|l| l.protection.is_open()),
        "both unlocked and formerly-flaky banks must be Open: {:?}",
        second.libraries
    );
}

#[test]
fn broad_root_with_stray_preset_does_not_swallow_nested_banks_and_relative_folders_rejected() {
    let tmp = Scratch::new("broad_root");
    // A broad user root (e.g. Documents) containing a stray loose preset AND nested UVISoundBanks/*.ufs
    std::fs::write(tmp.0.join("Scratch.nki"), b"stub").unwrap();
    let banks_dir = tmp.0.join("UVISoundBanks");
    std::fs::create_dir_all(&banks_dir).unwrap();
    let bank = banks_dir.join("FalconFactory.ufs");
    std::fs::write(&bank, b"UFS2").unwrap();

    let mut cache = Cache::default();
    let inspect = |_: &Path| {
        Ok(BankListing {
            presets: vec!["Presets/Lead.uvip".into()],
            protection: ProtectionStatus::Open,
        })
    };
    let report =
        scan_with_inspector(&[root(&tmp.0)], &Progress::default(), &mut cache, &inspect).unwrap();
    assert!(
        report.libraries.iter().any(|l| l.dir == bank),
        "broad root with stray depth-0 preset must still discover nested UFS bank: {:?}",
        report.libraries
    );

    // Relative paths like `.` or `..` in `<folder path="..."/>` or `;`-split lists MUST be rejected.
    let xml = r#"<SearchPaths><folder path="."/><folder path=".."/><folder path="C:\Soundbanks;."/></SearchPaths>"#;
    let parsed = uvi_soundbank_folders(xml);
    assert_eq!(parsed, vec![r"C:\Soundbanks".to_owned()]);
}
