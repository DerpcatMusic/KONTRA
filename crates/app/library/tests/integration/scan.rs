//! The library scan on folders made for each test.
#![cfg(test)]

use std::path::{Path, PathBuf};

use kontra_library::{Cache, Folder, Format, Prefs, Progress, Root, clean_name, natural, scan};

/// A fresh folder holding `files` (path, contents).
fn tree(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kontra-library-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

fn programs(bank: &Path) -> Result<Vec<String>, String> {
    match std::fs::read_to_string(bank).unwrap().as_str() {
        "bad" => Err("bank: no header".into()),
        text => Ok(text.lines().map(String::from).collect()),
    }
}

fn run(roots: &[Root], cache: &mut Cache) -> kontra_library::Catalog {
    scan(roots, &Progress::default(), cache, &programs).unwrap()
}

fn root(dir: &Path) -> Root {
    Root {
        path: dir.to_path_buf(),
        single: false,
        auto: false,
    }
}

const NICNT: &str = "\u{0}\u{1}<ProductHints><Product><Name>Areia</Name><Company>Audio Imperia</Company></Product></ProductHints>";
const NICNT_INNER: &str = "\u{0}\u{1}<ProductHints><Product><Name>Bundle Library</Name><Company>Audio Imperia</Company></Product></ProductHints>";

#[test]
fn libraries_are_found_named_and_shelved() {
    let mut files = vec![
        // Registered: the .nicnt names it.
        ("Areia 1.2.0 [AI]/Areia.nicnt", NICNT),
        ("Areia 1.2.0 [AI]/Instruments/2 Shorts/Spic.nki", ""),
        ("Areia 1.2.0 [AI]/Instruments/10 Longs/Sus.nki", ""),
        ("Areia 1.2.0 [AI]/Instruments/Legato.nki", ""),
        ("Areia 1.2.0 [AI]/Multis/All.nkm", ""),
        ("Areia 1.2.0 [AI]/Resources/pictures/logo.png", ""),
        ("Areia 1.2.0 [AI]/wallpaper.png", ""),
        ("Areia 1.2.0 [AI]/Samples/x.nki", ""),
        // Unregistered, under a vendor folder: presets beside samples.
        ("Vendor X/Piano_v1.2 [Kontakt]/Piano.nki", ""),
        ("Vendor X/Piano_v1.2 [Kontakt]/Samples/a.wav", ""),
        // A loose bank at the root is a library of its own.
        ("Winds.ufs", "Flute.uvip\nOboe/Oboe.uvip"),
        ("Winds.png", ""),
        ("Broken.ufs", "bad"),
        // A folder with no presets is no library.
        ("Docs/readme.txt", ""),
    ];
    // A folder of only samples is not searched.
    let wavs: Vec<String> = (0..70).map(|n| format!("Loops/Deep/{n}.wav")).collect();
    files.extend(wavs.iter().map(|w| (w.as_str(), "")));
    files.push(("Loops/Deep/Hidden/Hidden.nki", ""));
    let dir = tree("found", &files);
    let catalog = run(&[root(&dir)], &mut Cache::default());

    let names: Vec<_> = catalog
        .libraries
        .iter()
        .map(|l| (l.name.as_str(), l.vendor.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("Areia", "Audio Imperia"),
            ("Piano", "Vendor X"),
            ("Winds", "")
        ]
    );

    let areia = &catalog.libraries[0];
    assert!(areia.registered);
    assert_eq!(areia.format, Format::Kontakt);
    assert_eq!(areia.multis, 1);
    let inside: Vec<_> = areia
        .presets
        .iter()
        .map(|p| p.strip_prefix(&areia.dir).unwrap().to_str().unwrap())
        .collect();
    assert_eq!(
        inside,
        [
            "Instruments/2 Shorts/Spic.nki",
            "Instruments/10 Longs/Sus.nki",
            "Instruments/Legato.nki",
            "Multis/All.nkm",
        ]
    );
    let art: Vec<_> = areia
        .art
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(art, ["wallpaper.png", "Areia.nicnt", "logo.png"]);

    let tree = areia.tree();
    // A multi is listed too: picking one fills a part per slot.
    assert_eq!(tree.count, 4);
    let instruments = &tree.folders[0];
    assert_eq!(
        (
            instruments.name.as_str(),
            instruments.count,
            instruments.presets.len()
        ),
        ("Instruments", 3, 1)
    );
    let sub: Vec<_> = instruments
        .folders
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(sub, ["2 Shorts", "10 Longs"]);

    let winds = &catalog.libraries[2];
    assert_eq!(winds.format, Format::Uvi);
    assert_eq!(
        winds.presets,
        [
            dir.join("Winds.ufs/Flute.uvip"),
            dir.join("Winds.ufs/Oboe/Oboe.uvip")
        ]
    );
    // Its sidecar picture first, then the bank, which holds its own cover.
    assert_eq!(winds.art, [dir.join("Winds.png"), dir.join("Winds.ufs")]);
    assert_eq!(
        catalog.of(&winds.presets[1]).map(|l| l.name.as_str()),
        Some("Winds")
    );

    assert_eq!(catalog.issues.len(), 1);
    assert_eq!(catalog.issues[0].path, dir.join("Broken.ufs"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_single_root_is_one_library_and_names_are_told_apart() {
    let dir = tree(
        "single",
        &[
            ("A/Strings/Strings.nki", ""),
            ("B/Strings [Acme]/Strings.nki", ""),
            ("C/Strings/Strings.nki", ""),
        ],
    );
    let roots: Vec<Root> = ["A", "B", "C"]
        .iter()
        .map(|d| Root {
            path: dir.join(d),
            single: false,
            auto: false,
        })
        .collect();
    let catalog = run(&roots, &mut Cache::default());
    let names: Vec<_> = catalog.libraries.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Strings", "Strings (Acme)", "Strings 2"]);

    let single = Root {
        path: dir.join("A/Strings"),
        single: true,
        auto: false,
    };
    assert_eq!(
        run(&[single.clone(), single], &mut Cache::default())
            .libraries
            .len(),
        1
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_cache_reads_a_file_once_and_again_when_it_changes() {
    let dir = tree(
        "cache",
        &[
            ("Lib/Lib.nicnt", NICNT),
            ("Lib/Lib.nki", ""),
            ("Bank.ufs", "One.uvip"),
        ],
    );
    let file = dir.join("cache.json");
    let mut cache = Cache::default();
    run(&[root(&dir)], &mut cache);
    assert_eq!(cache.reads, 2);
    cache.save(&file).unwrap();

    let mut warm = Cache::load(&file);
    let catalog = run(&[root(&dir)], &mut warm);
    assert_eq!((warm.reads, catalog.libraries.len()), (0, 2));

    // A changed bank is read again; a removed one is forgotten.
    std::fs::write(dir.join("Bank.ufs"), "One.uvip\nTwo.uvip").unwrap();
    let catalog = run(&[root(&dir)], &mut warm);
    assert_eq!(warm.reads, 1);
    assert_eq!(
        catalog
            .libraries
            .iter()
            .map(|l| l.presets.len())
            .sum::<usize>(),
        3
    );
    std::fs::remove_file(dir.join("Bank.ufs")).unwrap();
    run(&[root(&dir)], &mut warm);
    warm.save(&file).unwrap();
    assert!(!std::fs::read_to_string(&file).unwrap().contains("Bank.ufs"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn names_lose_versions_brackets_and_packaging() {
    assert_eq!(
        clean_name("Areia 1.2.0 [Audio Imperia]"),
        ("Areia".into(), "Audio Imperia".into())
    );
    assert_eq!(
        clean_name("Shreddage 3.5 E-Upright 1.0.1 [Impact Soundworks] archive.example").0,
        "Shreddage E-Upright archive.example"
    );
    assert_eq!(clean_name("Una_Corda_Library_v1.1").0, "Una Corda");
    assert_eq!(clean_name("[Only]").0, "[Only]");
    assert!(natural("2 Legato") < natural("10 Shorts"));
    assert!(natural("Legato") < natural("2 Legato"));
    let tree = Folder::tree(Path::new("/x"), [Path::new("/y/outside.nki")]);
    assert_eq!((tree.count, tree.presets.as_slice()), (1, [0].as_slice()));
}

#[test]
fn prefs_keep_stars_and_recent_newest_first() {
    let mut prefs = Prefs::default();
    prefs.add_root(Root {
        path: "/libs".into(),
        single: false,
        auto: false,
    });
    prefs.add_root(Root {
        path: "/libs".into(),
        single: true,
        auto: false,
    });
    prefs.star(Path::new("/libs/Areia"), true);
    for n in 0..40 {
        prefs.loaded(Path::new(&format!("/libs/{n}.nki")));
    }
    prefs.loaded(Path::new("/libs/5.nki"));
    let back: Prefs = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
    assert_eq!(back, prefs);
    assert_eq!(back.roots.len(), 1);
    assert!(back.starred(Path::new("/libs/Areia")));
    assert_eq!(
        (
            back.recent.len(),
            back.recent[0].as_path(),
            back.recent[1].as_path()
        ),
        (32, Path::new("/libs/5.nki"), Path::new("/libs/39.nki"))
    );
    let old: Prefs = serde_json::from_str(r#"{"roots":[],"unknown":1}"#).unwrap();
    assert_eq!(old, Prefs::default());
}

/// A library inside a library is a library of its own. Action Strings 2
/// v1.2.0's folder is registered (its own `.nicnt`) and holds a second
/// registered product (`Action Strings 2 Library/Action Strings 2.nicnt`);
/// AudioBro's LASS bundle holds three. Stopping at the outer one listed the
/// inner ones' presets under it — one `Action Strings 2` with 448 presets
/// where Kontakt lists two libraries — so the outer one's walk now stops at
/// the inner one's folder, and each preset is listed under exactly one
/// library.
#[test]
fn a_library_inside_a_library_is_a_library_of_its_own() {
    let dir = tree(
        "nested",
        &[
            ("Bundle 1.2.0/Bundle.nicnt", NICNT),
            ("Bundle 1.2.0/Instruments/Outer.nki", ""),
            (
                "Bundle 1.2.0/Bundle Library/Bundle Library.nicnt",
                NICNT_INNER,
            ),
            ("Bundle 1.2.0/Bundle Library/Instruments/Inner.nki", ""),
            ("Bundle 1.2.0/Samples/a.wav", ""),
        ],
    );
    let catalog = run(&[root(&dir)], &mut Cache::default());
    let names: Vec<_> = catalog
        .libraries
        .iter()
        .map(|l| (l.name.as_str(), l.presets.len()))
        .collect();
    assert_eq!(names, [("Areia", 1), ("Bundle Library", 1)]);
    let listed: Vec<_> = catalog
        .libraries
        .iter()
        .flat_map(|l| l.presets.iter())
        .collect();
    assert_eq!(listed.len(), 2, "each preset under exactly one library");
    // The inner library is its own folder, not the outer one's.
    assert_eq!(
        catalog.libraries[1].dir,
        dir.join("Bundle 1.2.0/Bundle Library")
    );
    assert!(catalog.libraries[1].registered);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Inside a library, a folder of presets is not a library: it is one of the
/// library's own instrument folders. Evolve R2's `Instruments/4 Tonality and
/// FX` holds presets beside a `Samples` folder, which is the *strong* test a
/// root-level folder is recognised by; read inside the library that way it
/// became a library called "Tonality and FX" and took 99 instruments out of
/// Evolve R2. Only a `.nicnt` makes a folder inside a library a library.
#[test]
fn a_preset_folder_inside_a_library_stays_inside_it() {
    let dir = tree(
        "inside",
        &[
            ("Evolve/Evolve.nicnt", NICNT),
            ("Evolve/Instruments/1 Rhythmic/One.nki", ""),
            ("Evolve/Instruments/4 Tonality and FX/Two.nki", ""),
            ("Evolve/Instruments/4 Tonality and FX/Samples/x.wav", ""),
            ("Evolve/Samples/a.wav", ""),
        ],
    );
    let catalog = run(&[root(&dir)], &mut Cache::default());
    assert_eq!(catalog.libraries.len(), 1, "{:?}", catalog.libraries);
    let evolve = &catalog.libraries[0];
    let inside: Vec<_> = evolve
        .presets
        .iter()
        .map(|p| p.strip_prefix(&evolve.dir).unwrap().to_str().unwrap())
        .collect();
    assert_eq!(
        inside,
        [
            "Instruments/1 Rhythmic/One.nki",
            "Instruments/4 Tonality and FX/Two.nki"
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sfz_decentsampler_and_sf2_banks_are_scanned_as_libraries() {
    let dir = tree(
        "multi_format",
        &[
            ("Pads/Warm.sfz", ""),
            ("Keys/Felt.dspreset", ""),
            ("GM.sf2", "000:000 Piano.sf2p\n000:001 Rhodes.sf2p"),
        ],
    );
    let catalog = run(&[root(&dir)], &mut Cache::default());
    let names: Vec<_> = catalog.libraries.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["GM", "Keys", "Pads"]);

    let gm = catalog.libraries.iter().find(|l| l.name == "GM").unwrap();
    assert_eq!(
        gm.presets,
        [
            dir.join("GM.sf2/000:000 Piano.sf2p"),
            dir.join("GM.sf2/000:001 Rhodes.sf2p"),
        ]
    );
    assert!(gm.art.is_empty(), "SF2 banks do not carry cover art");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn protected_banks_carry_structured_protection_status_and_cache_it() {
    use kontra_library::{
        BankError, BankListing, ProtectionStatus, ProtectionSystem, scan_with_inspector,
    };

    let dir = tree(
        "protected",
        &[
            ("OpenBank.ufs", "Lead.uvip"),
            ("LockedReadableDir.ufs", "Pad.uvip"),
            ("LockedOpaque.ufs", "locked"),
        ],
    );
    let inspect = |bank: &Path| {
        let name = bank.file_name().unwrap().to_string_lossy();
        if name == "LockedReadableDir.ufs" {
            Ok(BankListing {
                presets: vec!["Pad.uvip".into()],
                protection: ProtectionStatus::protected(
                    ProtectionSystem::PaceIlok,
                    "PACE/iLok content encryption",
                ),
            })
        } else if name == "LockedOpaque.ufs" {
            Err(BankError::protected(ProtectionStatus::protected(
                ProtectionSystem::PaceIlok,
                "PACE/iLok directory encryption",
            )))
        } else {
            Ok(BankListing {
                presets: vec!["Lead.uvip".into()],
                protection: ProtectionStatus::Open,
            })
        }
    };

    let mut cache = Cache::default();
    let catalog =
        scan_with_inspector(&[root(&dir)], &Progress::default(), &mut cache, &inspect).unwrap();

    let open = catalog
        .libraries
        .iter()
        .find(|l| l.name == "OpenBank")
        .unwrap();
    assert!(open.protection.is_open());

    let locked_dir = catalog
        .libraries
        .iter()
        .find(|l| l.name == "LockedReadableDir")
        .unwrap();
    assert!(locked_dir.protection.is_protected());
    assert_eq!(
        locked_dir.protection.system(),
        Some(&ProtectionSystem::PaceIlok)
    );
    assert_eq!(locked_dir.presets.len(), 1);

    let locked_opaque = catalog
        .libraries
        .iter()
        .find(|l| l.name == "LockedOpaque")
        .unwrap();
    assert!(locked_opaque.protection.is_protected());
    assert!(locked_opaque.presets.is_empty());
    assert_eq!(locked_opaque.format, Format::Uvi);

    assert_eq!(catalog.issues.len(), 2);
    assert!(catalog.issues.iter().all(|i| i.protection.is_protected()));

    // Cached roundtrip preserves ProtectionStatus with 0 re-reads
    // Outside the root: writing it must not change what the scan stamps.
    let cache_file = dir.with_extension("cache.json");
    cache.save(&cache_file).unwrap();
    let mut warm = Cache::load(&cache_file);
    let _ = std::fs::remove_file(&cache_file);
    let again =
        scan_with_inspector(&[root(&dir)], &Progress::default(), &mut warm, &inspect).unwrap();
    assert_eq!(warm.reads, 0);
    assert_eq!(again, catalog);

    // Invalidating an unlocked bank evicts only its stale Protected entry and
    // re-evaluates it as Open while leaving still-locked banks cached.
    let unlocked_path = dir.join("LockedReadableDir.ufs");
    let dropped = warm.invalidate_protected(|p| p == unlocked_path);
    assert_eq!(dropped, 1);
    let unlocked_inspect = |bank: &Path| {
        if bank == unlocked_path {
            Ok(BankListing {
                presets: vec!["Pad.uvip".into()],
                protection: ProtectionStatus::Open,
            })
        } else {
            inspect(bank)
        }
    };
    let refreshed = scan_with_inspector(
        &[root(&dir)],
        &Progress::default(),
        &mut warm,
        &unlocked_inspect,
    )
    .unwrap();
    assert_eq!(warm.reads, 1, "only the invalidated bank is re-read");
    let now_open = refreshed
        .libraries
        .iter()
        .find(|l| l.name == "LockedReadableDir")
        .unwrap();
    assert!(now_open.protection.is_open());
    let still_locked = refreshed
        .libraries
        .iter()
        .find(|l| l.name == "LockedOpaque")
        .unwrap();
    assert!(still_locked.protection.is_protected());

    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn symlinked_libraries_are_discovered_and_symlink_cycles_do_not_loop() {
    use std::os::unix::fs::symlink;

    let external = tree(
        "symlink-target",
        &[
            ("LinkedLib/LinkedLib.nicnt", NICNT),
            ("LinkedLib/Instruments/Solo.nki", ""),
        ],
    );
    let root_dir = tree("symlink-root", &[("Normal/Patch.nki", "")]);
    symlink(external.join("LinkedLib"), root_dir.join("LinkedLib")).unwrap();
    // Create a symlink cycle inside the root
    symlink(&root_dir, root_dir.join("LoopBack")).unwrap();
    // And a broken symlink
    symlink(root_dir.join("DoesNotExist"), root_dir.join("BrokenLink")).unwrap();

    let catalog = run(&[root(&root_dir)], &mut Cache::default());
    let names: Vec<_> = catalog.libraries.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Areia", "Normal"]);
    assert!(
        catalog
            .issues
            .iter()
            .any(|i| i.reason.contains("broken symlink"))
    );

    std::fs::remove_dir_all(root_dir).unwrap();
    std::fs::remove_dir_all(external).unwrap();
}

#[cfg(unix)]
#[test]
fn native_backslashes_and_virtual_bank_separators_are_distinct() {
    let dir = tree(
        "native-paths",
        &[
            (r"Lib/Instruments/Strings\Pads/P.nki", ""),
            ("Lib/Instruments/Strings/Pads/P.nki", ""),
            ("Bank.ufs", r"Strings\Pads\P.uvip"),
        ],
    );
    let catalog = run(&[root(&dir)], &mut Cache::default());
    let lib = catalog.libraries.iter().find(|l| l.name == "Lib").unwrap();
    let instruments = &Folder::tree(&lib.dir, lib.presets.iter().map(PathBuf::as_path)).folders[0];
    assert_eq!(instruments.folders.len(), 2);
    assert!(
        instruments
            .folders
            .iter()
            .any(|f| f.path == lib.dir.join(r"Instruments/Strings\Pads") && f.count == 1)
    );
    let bank = catalog.libraries.iter().find(|l| l.name == "Bank").unwrap();
    assert_eq!(bank.presets, [bank.dir.join("Strings/Pads/P.uvip")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ordinary_bank_failures_are_not_protection_diagnostics() {
    use kontra_library::{BankError, ProtectionSystem};
    for reason in [
        "failed to read /workspace/Bank.ufs: invalid header",
        "/lib/PACE/iLok/Bank.ufs: bank: malformed header",
    ] {
        assert!(BankError::failed(reason).protection.is_open());
    }
    assert_eq!(
        BankError::failed("/lib/Bank.ufs: bank: protected (PACE / iLok): unavailable")
            .protection
            .system(),
        Some(&ProtectionSystem::PaceIlok)
    );
}

#[cfg(unix)]
#[test]
fn aliases_neither_duplicate_targets_nor_cross_nested_library_boundaries() {
    use std::os::unix::fs::symlink;

    let dir = tree(
        "alias-ownership",
        &[
            ("Outer/Instruments/P.nki", ""),
            ("Outer/Instruments/Bank.ufs", "X.uvip"),
            ("Outer/Child/Child.nicnt", NICNT_INNER),
            ("Outer/Child/OnlyThere.nki", ""),
        ],
    );
    let outer_dir = dir.join("Outer");
    symlink("Child", outer_dir.join("Alias")).unwrap();
    symlink("P.nki", outer_dir.join("Instruments/Copy.nki")).unwrap();
    symlink("Bank.ufs", outer_dir.join("Instruments/Copy.ufs")).unwrap();
    let catalog = run(&[root(&dir)], &mut Cache::default());
    let outer = catalog
        .libraries
        .iter()
        .find(|l| l.dir == outer_dir)
        .unwrap();
    let child = catalog
        .libraries
        .iter()
        .find(|l| l.name == "Bundle Library")
        .unwrap();
    assert_eq!(outer.presets.len(), 2);
    assert_eq!(child.presets.len(), 1);
    assert!(
        outer
            .presets
            .iter()
            .all(|p| p.starts_with(outer_dir.join("Instruments")))
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn deep_symlink_alias_at_depth_limit_does_not_suppress_shallower_real_directory() {
    use std::os::unix::fs::symlink;

    let dir = tree(
        "depth-alias",
        &[
            ("A/B/C/.keep", ""),
            ("Z_RealVendor/SubLib/Instruments/Patch.nki", ""),
            ("Z_RealVendor/DirectLib/Direct.nki", ""),
        ],
    );
    // Depth-4 symlink visited alphabetically BEFORE `Z_RealVendor` (depth 1).
    // At depth 4 the scan cannot descend into `SubLib`, so `Z_RealVendor` MUST
    // still be visited again at depth 1.
    symlink(dir.join("Z_RealVendor"), dir.join("A/B/C/AliasVendor")).unwrap();
    // Symlink to a library visited before the real library itself; deduplication
    // must keep the real directory once.
    symlink(
        dir.join("Z_RealVendor/DirectLib"),
        dir.join("A/AliasDirect"),
    )
    .unwrap();

    let catalog = run(&[root(&dir)], &mut Cache::default());
    let names: Vec<_> = catalog.libraries.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["DirectLib", "SubLib"]);
    let direct = catalog
        .libraries
        .iter()
        .find(|l| l.name == "DirectLib")
        .unwrap();
    assert_eq!(direct.dir, dir.join("Z_RealVendor/DirectLib"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn file_alias_deduplication_prefers_real_file_over_symlink_alias() {
    use std::os::unix::fs::symlink;

    let dir = tree(
        "prefer-real-file",
        &[
            ("Lib/Instruments/Z_Patch.nki", ""),
            ("Lib/Instruments/Z_Bank.ufs", "Lead.uvip"),
        ],
    );
    let inst = dir.join("Lib/Instruments");
    // Name symlinks alphabetically BEFORE the real files so directory ordering
    // visits the symlinks first.
    symlink("Z_Patch.nki", inst.join("A_Copy.nksn")).unwrap();
    symlink("Z_Bank.ufs", inst.join("A_Copy.ufs")).unwrap();

    let catalog = run(&[root(&dir)], &mut Cache::default());
    assert_eq!(catalog.libraries.len(), 1);
    let lib = &catalog.libraries[0];
    assert_eq!(
        lib.presets,
        [inst.join("Z_Bank.ufs/Lead.uvip"), inst.join("Z_Patch.nki"),]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn shallower_alias_does_not_hide_the_real_library() {
    use std::os::unix::fs::symlink;
    let dir = tree(
        "shallow-library-alias",
        &[("Vendor/Library/Instruments/Patch.nki", "")],
    );
    symlink(dir.join("Vendor/Library"), dir.join("A_Alias")).unwrap();
    let catalog = run(&[root(&dir)], &mut Cache::default());
    assert_eq!(catalog.libraries.len(), 1);
    assert_eq!(catalog.libraries[0].dir, dir.join("Vendor/Library"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn catalog_prefers_real_directory_routes_and_deduplicates_cross_format_aliases() {
    use std::os::unix::fs::symlink;
    let dir = tree(
        "catalog-directory-alias",
        &[
            ("Lib/Lib.nicnt", NICNT),
            ("Lib/A_Real/Patch.nki", ""),
            ("Lib/A_Real/Bank.ufs", "Lead.uvip"),
            ("Lib/A_Real/logo.png", ""),
        ],
    );
    let lib = dir.join("Lib");
    symlink("A_Real", lib.join("Z_Alias")).unwrap();
    symlink("Bank.ufs", lib.join("A_Real/Copy.nki")).unwrap();
    let catalog = run(&[root(&dir)], &mut Cache::default());
    assert_eq!(catalog.libraries.len(), 1);
    assert_eq!(
        catalog.libraries[0].presets,
        [
            lib.join("A_Real/Bank.ufs/Lead.uvip"),
            lib.join("A_Real/Patch.nki"),
        ]
    );
    assert_eq!(
        catalog.libraries[0]
            .art
            .iter()
            .filter(|p| p.ends_with("logo.png"))
            .collect::<Vec<_>>(),
        [&lib.join("A_Real/logo.png")]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// No depth limit: a library 7 levels below the root is found, and so is a
/// vendor's `Documents`/`Data` folder above any library.
#[test]
fn deep_layouts_are_found_at_any_depth() {
    let dir = tree(
        "deep",
        &[
            (
                "Audio/Sample Libraries/Kontakt/Vendor/Collection/Lib/Instruments/Deep.nki",
                "",
            ),
            ("Data/Vendor/Other Lib/Instruments/Other.nki", ""),
            ("a/b/c/d/e/f/g/Bank.ufs", "Lead.uvip"),
        ],
    );
    let catalog = run(&[root(&dir)], &mut Cache::default());
    let names: Vec<_> = catalog.libraries.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["g", "Lib", "Other Lib"]);
    assert_eq!(catalog.roots.len(), 1);
    assert_eq!(catalog.roots[0].libraries, 3);
    assert_eq!(
        catalog.roots[0].summary(),
        "3 libraries found \u{b7} presets 3 (Kontakt 2, UVI 1) \u{b7} files listed 3"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// Each root says how it went; a missing and an unreadable root are told
/// apart, and a sandboxed player gets the exact Flatpak override.
#[test]
fn each_root_reports_found_missing_unreadable_or_nothing_matched() {
    use std::io::ErrorKind;
    let dir = tree(
        "status",
        &[("Libs/One/Instruments/A.nki", ""), ("Empty/readme.txt", "")],
    );
    let missing = dir.join("Not Mounted");
    let roots = [
        root(&dir.join("Libs")),
        root(&dir.join("Empty")),
        root(&missing),
    ];
    let catalog = run(&roots, &mut Cache::default());
    let said: Vec<_> = catalog
        .roots
        .iter()
        .map(kontra_library::RootStatus::summary)
        .collect();
    assert_eq!(
        said,
        [
            "1 library found \u{b7} presets 1 (Kontakt 1) \u{b7} files listed 1",
            "0 libraries \u{2014} nothing matched \u{b7} files listed 1",
            "not found"
        ]
    );
    let gone = &catalog.roots[2];
    assert_eq!(gone.error.as_ref().unwrap().kind, Some(ErrorKind::NotFound));
    assert_eq!(gone.hint(None), None);
    assert_eq!(
        gone.hint(Some("com.bitwig.BitwigStudio")).unwrap(),
        format!(
            "Sandboxed (Flatpak): run  flatpak override --user --filesystem='{}' com.bitwig.BitwigStudio  then restart the DAW.",
            missing.display()
        )
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = dir.join("Locked");
        std::fs::create_dir_all(locked.join("Lib/Instruments")).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads anything; the check only means something for a user.
        if std::fs::read_dir(&locked).is_err() {
            let catalog = run(&[root(&locked)], &mut Cache::default());
            let status = &catalog.roots[0];
            assert_eq!(
                status.error.as_ref().unwrap().kind,
                Some(ErrorKind::PermissionDenied)
            );
            assert_eq!(status.summary(), "can't read: permission denied");
            assert!(status.hint(None).unwrap().contains("NTFS"));
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Each root says what it recognised and what it passed over, by reason, and
/// each library is handed over as soon as it is catalogued.
#[test]
fn each_root_reports_what_it_recognised_and_skipped() {
    let dir = tree(
        "report",
        &[
            ("Banks/Good.ufs", "Presets/Lead.uvip\nPresets/Pad.uvip"),
            ("Banks/Broken.ufs", "bad"),
            ("Banks/readme.pdf", ""),
            ("Banks/notes.rtf", ""),
            ("Pads/Warm.sfz", ""),
        ],
    );
    let progress = Progress::default();
    let roots = [root(&dir), root(&dir)];
    let catalog = scan(&roots, &progress, &mut Cache::default(), &programs).unwrap();
    let names: Vec<_> = progress
        .take_partial()
        .into_iter()
        .map(|l| l.name)
        .collect();
    assert_eq!(names.len(), catalog.libraries.len(), "{names:?}");
    let first = catalog.roots[0].summary();
    assert_eq!(
        first,
        "2 libraries found \u{b7} presets 3 (UVI 2, SFZ 1) \u{b7} files listed 5 \u{b7} \
         skipped: other file types 1, parse error 1",
        "{first}"
    );
    // The same root again lists libraries already catalogued.
    let second = catalog.roots[1].summary();
    assert!(second.ends_with("duplicate 2"), "{second}");
    let missing = Root {
        path: dir.join("Gone"),
        ..root(&dir)
    };
    let catalog = scan(&[missing], &progress, &mut Cache::default(), &programs).unwrap();
    assert_eq!(catalog.roots[0].summary(), "not found");
    std::fs::remove_dir_all(dir).unwrap();
}

/// An SDX folder (a `Name` file beside `Sounds/*.obw`) is a Toontrack
/// library named by its `Name` title, offering the kits (`.s20`) inside it;
/// a `Name` and `Sounds` without banks is not one.
#[test]
fn an_sdx_folder_is_a_toontrack_library_offering_its_kits() {
    let dir = tree(
        "sdx",
        &[
            (
                "Toontrack/SL-Avatar/Name",
                "\"N.Y. - AVATAR\" SL-AVATAR\n\"Description\" a.pdf\n",
            ),
            ("Toontrack/SL-Avatar/Sounds/soundb1.obw", ""),
            ("Toontrack/SL-Avatar/Sounds/soundstats", ""),
            ("Toontrack/SL-Avatar/SampleProjs/Natural.s20", "#V 2.0\n"),
            ("Toontrack/SL-Avatar/SampleProjs/Gated.s20", "#V 2.0\n"),
            ("Toontrack/SL-Avatar/uberconf", ""),
            ("Other/Name", "\"Not a library\"\n"),
            ("Other/Sounds/readme.txt", ""),
            ("Other/Kit.nki", ""),
        ],
    );
    let catalog = run(&[root(&dir)], &mut Cache::default());
    let sdx: Vec<_> = catalog
        .libraries
        .iter()
        .filter(|l| l.format == Format::Toontrack)
        .collect();
    assert_eq!(sdx.len(), 1, "{:?}", catalog.libraries);
    let l = sdx[0];
    assert_eq!(l.name, "N.Y. - AVATAR");
    assert_eq!(l.vendor, "Toontrack");
    assert_eq!(l.dir, dir.join("Toontrack/SL-Avatar"));
    let kits: Vec<_> = l.presets.iter().map(|p| p.file_name().unwrap()).collect();
    assert_eq!(kits, ["Gated.s20", "Natural.s20"]);
    let other = catalog
        .libraries
        .iter()
        .find(|l| l.dir == dir.join("Other"))
        .unwrap();
    assert_eq!(other.format, Format::Kontakt);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scans_kontakt_instrument_banks_nkb() {
    let dir = tree("nkb-bank", &[("MyBankLib/Instruments/Brass.nkb", "")]);
    let catalog = run(&[root(&dir)], &mut Cache::default());
    assert_eq!(catalog.libraries.len(), 1, "{:?}", catalog.libraries);
    let lib = &catalog.libraries[0];
    assert_eq!(lib.format, Format::Kontakt);
    let names: Vec<_> = lib.presets.iter().map(|p| p.file_name().unwrap()).collect();
    assert_eq!(names, ["Brass.nkb"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scans_ezx_stackpack_compound_presets_presetless_sd3_configs_and_hydrogen_drumkits() {
    let dir = tree(
        "ezx-sd3-h2",
        &[
            // 1. EZX library with audio in Sounds/StackPack0 (no loose .obw) + compoundpresetconf.
            (
                "Toontrack/EZX_Pop/Name",
                "\"Pop! EZX\" EZX_POP\n\"Description\" pop.pdf\n",
            ),
            ("Toontrack/EZX_Pop/Sounds/StackPack0", "ttfs"),
            (
                "Toontrack/EZX_Pop/compoundpresetconf",
                "#Version 1.4.0\nsubmenu \"Factory\"\n\"Original Mix\" {\nversion 4\n}\n\"Punchy Rock\" {\nversion 4\n}\n",
            ),
            // 2. Presetless SD3 library (Name + Configs + Sounds/StackPack0, zero presets).
            (
                "Toontrack/SL-SD3_Electronic/Name",
                "\"SD3 Electronic\" SL-SD3_ELECTRONIC\n",
            ),
            (
                "Toontrack/SL-SD3_Electronic/Configs",
                "ttfs\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
            ),
            ("Toontrack/SL-SD3_Electronic/Sounds/StackPack0", "ttfs"),
            // 3. CombinedPresets pack + all new Toontrack file extensions.
            (
                "Toontrack/CombinedPresets/EZX_POP/ArtistPack",
                "#Version 1.4.0\n\"Tight Pop\" {\nversion 4\n}\n",
            ),
            ("Toontrack/UserPresets/A.s3p", "#V 2.0\n"),
            ("Toontrack/UserPresets/B.s3m", "#V 2.0\n"),
            ("Toontrack/UserPresets/C.ezd", "#V 2.0\n"),
            ("Toontrack/UserPresets/D.ezp", "#V 2.0\n"),
            // 4. Hydrogen .h2drumkit archive and loose drumkit.xml folder.
            ("HydrogenKits/GMRock.h2drumkit", ""),
            (
                "HydrogenLoose/VintageKit/drumkit.xml",
                "<drumkit_info><name>Vintage</name></drumkit_info>",
            ),
        ],
    );
    let catalog = run(&[root(&dir)], &mut Cache::default());

    let ezx = catalog
        .libraries
        .iter()
        .find(|l| l.dir == dir.join("Toontrack/EZX_Pop"))
        .expect("EZX_Pop library");
    assert_eq!(ezx.name, "Pop! EZX");
    assert_eq!(ezx.vendor, "Toontrack");
    assert_eq!(ezx.format, Format::Toontrack);
    assert_eq!(
        ezx.presets,
        vec![
            dir.join("Toontrack/CombinedPresets/EZX_POP/ArtistPack/Tight Pop"),
            dir.join("Toontrack/EZX_Pop/compoundpresetconf/Original Mix"),
            dir.join("Toontrack/EZX_Pop/compoundpresetconf/Punchy Rock"),
        ]
    );

    let elec = catalog
        .libraries
        .iter()
        .find(|l| l.dir == dir.join("Toontrack/SL-SD3_Electronic"))
        .expect("presetless SL-SD3_Electronic library");
    assert_eq!(elec.name, "SD3 Electronic");
    assert_eq!(elec.format, Format::Toontrack);
    assert_eq!(
        elec.presets,
        vec![dir.join("Toontrack/SL-SD3_Electronic/Configs/SD3 Electronic")]
    );

    assert!(
        !catalog
            .libraries
            .iter()
            .any(|l| l.dir == dir.join("Toontrack/CombinedPresets/EZX_POP")),
        "installed CombinedPresets/EZX_POP should fold into EZX_Pop without a duplicate stub library"
    );

    let user = catalog
        .libraries
        .iter()
        .find(|l| l.dir == dir.join("Toontrack/UserPresets"))
        .expect("UserPresets folder");
    assert_eq!(user.format, Format::Toontrack);
    assert_eq!(user.presets.len(), 4);

    let rec = &catalog.roots[0].recognized;
    assert_eq!(
        rec.iter()
            .find(|&&(f, _)| f == "Toontrack")
            .map(|&(_, n)| n),
        Some(8),
        "expected 8 Toontrack presets in {rec:?}"
    );
    assert_eq!(
        rec.iter().find(|&&(f, _)| f == "Hydrogen").map(|&(_, n)| n),
        Some(2),
        "expected 2 Hydrogen presets in {rec:?}"
    );

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ufs_patch_addition_and_in_place_updates_invalidate_cache_and_incremental_catalog_stamps() {
    let dir = tree("ufs-patch-stamp", &[("Soundbanks/Suite.ufs", "base-ufs")]);
    let bank = dir.join("Soundbanks/Suite.ufs");
    let patch = dir.join("Soundbanks/Suite.ufs.patch");

    let mut cache = Cache::default();
    let inspect = |p: &Path| {
        let mut patch_os = p.as_os_str().to_os_string();
        patch_os.push(".patch");
        let patch_p = std::path::PathBuf::from(patch_os);
        let presets = if let Ok(bytes) = std::fs::read(&patch_p) {
            vec![format!("Presets/{}.uvip", String::from_utf8_lossy(&bytes))]
        } else {
            vec!["Presets/BaseOnly.uvip".to_owned()]
        };
        Ok(kontra_library::BankListing {
            presets,
            protection: kontra_library::ProtectionStatus::Open,
        })
    };

    let roots = [kontra_library::Root {
        path: bank.clone(),
        single: true,
        auto: false,
    }];
    let cat1 =
        kontra_library::scan_incremental(&roots, &Progress::default(), &mut cache, &inspect, &[])
            .unwrap();
    assert_eq!(cache.reads, 1);
    assert_eq!(
        cat1.libraries[0].presets,
        vec![bank.join("Presets/BaseOnly.uvip")]
    );
    assert!(!kontra_library::stale(&cat1));

    // Unchanged incremental scan reuses stamps without re-inspecting bank.
    let cat_same = kontra_library::scan_incremental(
        &roots,
        &Progress::default(),
        &mut cache,
        &inspect,
        &cat1.libraries,
    )
    .unwrap();
    assert_eq!(cache.reads, 1);
    assert_eq!(cat_same.libraries[0].presets, cat1.libraries[0].presets);

    // Adding `<Bank>.ufs.patch` invalidates `stale`, `Library::stamps`, and `Cache`!
    std::fs::write(&patch, b"HotfixV1").unwrap();
    assert!(kontra_library::stale(&cat1));
    let cat2 = kontra_library::scan_incremental(
        &roots,
        &Progress::default(),
        &mut cache,
        &inspect,
        &cat1.libraries,
    )
    .unwrap();
    assert_eq!(cache.reads, 2);
    assert_eq!(
        cat2.libraries[0].presets,
        vec![bank.join("Presets/HotfixV1.uvip")]
    );

    // Modifying `<Bank>.ufs.patch` in-place (new length) invalidates again even inside a folder library!
    let folder_roots = [root(&dir)];
    let folder_cat1 = kontra_library::scan_incremental(
        &folder_roots,
        &Progress::default(),
        &mut cache,
        &inspect,
        &[],
    )
    .unwrap();
    assert!(!kontra_library::stale(&folder_cat1));
    std::fs::write(&patch, b"HotfixV2_Extended").unwrap();
    assert!(kontra_library::stale(&folder_cat1));
    let folder_cat2 = kontra_library::scan_incremental(
        &folder_roots,
        &Progress::default(),
        &mut cache,
        &inspect,
        &folder_cat1.libraries,
    )
    .unwrap();
    assert_eq!(
        folder_cat2.libraries[0].presets,
        vec![bank.join("Presets/HotfixV2_Extended.uvip")]
    );

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn combined_presets_ignores_png_artwork_and_loads_sd3p_as_regular_preset() {
    let dir = tree(
        "combined-presets-ext",
        &[
            ("Toontrack/EZX_POP/Name", "\"Pop!\" EZX_POP\n"),
            ("Toontrack/EZX_POP/Sounds/soundb0.obw", "RIFF"),
            (
                "Toontrack/EZX_POP/compoundpresetconf",
                "\"Pop Default\" {\nversion 4\n}\n",
            ),
            (
                "Toontrack/CombinedPresets/EZX_POP/ArtistPack",
                "#Version 1.4.0\n\"Tight Pop\" {\nversion 4\n}\n",
            ),
            (
                "Toontrack/CombinedPresets/EZX_POP/SinglePreset.sd3p",
                "#V 2.0\n\"InnerBlockShouldNotSplit\" {\n}\n",
            ),
            (
                "Toontrack/CombinedPresets/EZX_POP/Cover.png",
                "not_a_compound_container { fake }",
            ),
            (
                "Toontrack/CombinedPresets/EZX_UNINSTALLED/FakePack",
                "#Version 1.4.0\n\"Should Be Hidden\" {\nversion 4\n}\n",
            ),
        ],
    );
    let catalog = run(&[root(&dir)], &mut Cache::default());
    let pop = catalog
        .libraries
        .iter()
        .find(|l| l.dir == dir.join("Toontrack/EZX_POP"))
        .expect("installed EZX_POP library");
    assert!(
        pop.presets
            .contains(&dir.join("Toontrack/CombinedPresets/EZX_POP/ArtistPack/Tight Pop")),
        "expected ArtistPack preset folded into installed EZX_POP: {:?}",
        pop.presets
    );
    assert!(
        pop.presets
            .contains(&dir.join("Toontrack/CombinedPresets/EZX_POP/SinglePreset.sd3p")),
        "expected .sd3p loaded as regular preset: {:?}",
        pop.presets
    );
    assert!(
        !pop.presets
            .iter()
            .any(|p| p.to_string_lossy().contains("Cover.png")
                || p.to_string_lossy().contains("InnerBlockShouldNotSplit")),
        "artwork and inner .sd3p blocks must not be treated as compound presets: {:?}",
        pop.presets
    );
    assert!(
        !catalog
            .libraries
            .iter()
            .any(|l| l.dir.to_string_lossy().contains("EZX_UNINSTALLED")),
        "uninstalled CombinedPresets packs must be hidden: {:?}",
        catalog.libraries.iter().map(|l| &l.dir).collect::<Vec<_>>()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn distinguishes_open_formats_kontra_sfz_sf2_decentsampler_hydrogen_and_sample_folders() {
    let dir = tree(
        "open-formats",
        &[
            ("NativeLib/Pad.kontra", ""),
            ("SfzStrings/Violins.sfz", "<region>"),
            ("SfzStrings/Samples/vln.wav", "RIFF"),
            ("Grand.sf2", "000:000 Grand Piano.sf2p"),
            ("DecentPiano/Piano.dspreset", "<DecentSampler/>"),
            ("H2Kit/drumkit.xml", "<drumkit_info/>"),
            ("DrumOneShots/Kick.wav", "RIFF"),
            ("DrumOneShots/Snare.flac", "fLaC"),
        ],
    );
    let catalog = run(&[root(&dir)], &mut Cache::default());
    let format_of = |rel: &str| {
        catalog
            .libraries
            .iter()
            .find(|l| l.dir == dir.join(rel))
            .map(|l| l.format)
    };
    assert_eq!(format_of("NativeLib"), Some(Format::Kontra));
    assert_eq!(format_of("SfzStrings"), Some(Format::Sfz));
    assert_eq!(format_of("Grand.sf2"), Some(Format::Sf2));
    assert_eq!(format_of("DecentPiano"), Some(Format::DecentSampler));
    assert_eq!(format_of("H2Kit"), Some(Format::Hydrogen));

    // Sample-only folders scan cleanly via scan_sample_folder and single-root add.
    let samples = kontra_library::scan_sample_folder(&dir.join("DrumOneShots"))
        .expect("sample folder must scan");
    assert_eq!(samples.format, Format::Samples);
    assert!(samples.format.is_core());
    assert_eq!(samples.presets.len(), 2);

    let single_catalog = run(
        &[Root {
            path: dir.join("DrumOneShots"),
            single: true,
            auto: false,
        }],
        &mut Cache::default(),
    );
    assert_eq!(single_catalog.libraries.len(), 1);
    assert_eq!(single_catalog.libraries[0].format, Format::Samples);

    std::fs::remove_dir_all(dir).unwrap();
}

/// Adding one parent folder (`Libraries`) recursively discovers deeply nested
/// libraries across all 9 formats (including Ample `*_DBConfig.cf`/`.ascf`/`.acpf`,
/// deep SFZ, and deep Toontrack SDX) and produces exact per-format counts.
#[test]
fn recursive_multi_format_parent_folder_scan_discovers_all_formats_with_exact_counts() {
    assert_eq!(Format::Ample.as_str(), "ample");
    assert_eq!(Format::Ample.label(), "Ample");
    assert!(!Format::Ample.is_core());

    let dir = tree(
        "recursive_all_formats",
        &[
            // Kontakt (2 libraries, 3 presets)
            ("Kontakt/LibA/LibA.nicnt", ""),
            ("Kontakt/LibA/Instruments/Brass.nki", ""),
            ("Kontakt/LibA/Instruments/Strings.nki", ""),
            ("Kontakt/Deep/Nested/LibB/LibB.nicnt", ""),
            ("Kontakt/Deep/Nested/LibB/Instruments/Pad.nki", ""),
            // UVI (2 banks, 3 presets)
            ("UVI/Bank1.ufs", "Pads/Warm.uvip\nLeads/Saw.uvip"),
            ("UVI/Sub/Bank2.ufs", "Keys/Grand.uvip"),
            // Ample Sound (2 libraries: DBConfig+acpf+ascf and standalone ascf)
            ("Ample/AGM_Library/AGMFg_DBConfig.cf", "<DBConfigs/>"),
            ("Ample/AGM_Library/AGMPk_DBConfig.cf", "<DBConfigs/>"),
            ("Ample/AGM_Library/AGM-1.ascf", "aswv"),
            ("Ample/AGM_Library/Presets/Strum.acpf", "<AmplePreset/>"),
            ("Ample/SoloAscf/Solo-1.ascf", "aswv"),
            // Deeply nested SFZ (1 library, 2 presets)
            ("SFZ/VCSL-1.2.2-RC/Strings/Solo/Violin.sfz", ""),
            ("SFZ/VCSL-1.2.2-RC/Strings/Solo/Cello.sfz", ""),
            // SoundFont (1 bank, 2 presets)
            (
                "SoundFont/GM.sf2",
                "000:000 Piano.sf2p\n000:001 Rhodes.sf2p",
            ),
            // DecentSampler (1 library, 1 preset)
            ("DecentSampler/Felt/Felt Piano.dspreset", ""),
            // Hydrogen (1 library, 1 preset)
            ("Hydrogen/TR808/drumkit.xml", "<drumkit_info/>"),
            // Deeply nested Toontrack SDX (1 library, 2 presets)
            (
                "Superior Drummer/EZDrummer/SL-Avatar/Name",
                "\"N.Y. - AVATAR\" SL-AVATAR\n",
            ),
            ("Superior Drummer/EZDrummer/SL-Avatar/Sounds/kit.obw", ""),
            ("Superior Drummer/EZDrummer/SL-Avatar/Presets/Rock.s20", ""),
            ("Superior Drummer/EZDrummer/SL-Avatar/Presets/Jazz.s20", ""),
            // Native KONTRA (1 library, 1 preset)
            ("KONTRA/MySynth/Lead.kontra", "{}"),
        ],
    );

    let catalog = run(&[root(&dir)], &mut Cache::default());
    assert_eq!(catalog.roots.len(), 1);

    let status = &catalog.roots[0];
    assert_eq!(
        status.libraries,
        12,
        "expected all 12 nested libraries, got {:?}",
        catalog
            .libraries
            .iter()
            .map(|l| (&l.name, l.format, l.presets.len()))
            .collect::<Vec<_>>()
    );

    let by_fmt = |fmt: Format| {
        status
            .format_counts
            .iter()
            .find(|(f, _, _)| *f == fmt)
            .map(|&(_, libs, patches)| (libs, patches))
    };
    assert_eq!(by_fmt(Format::Kontakt), Some((2, 3)), "Kontakt counts");
    assert_eq!(by_fmt(Format::Uvi), Some((2, 3)), "UVI counts");
    assert_eq!(
        by_fmt(Format::Ample),
        Some((2, 4)),
        "Ample counts (2 cf + 1 acpf in AGM, 1 solo ascf)"
    );
    assert_eq!(by_fmt(Format::Sfz), Some((1, 2)), "SFZ counts");
    assert_eq!(by_fmt(Format::Sf2), Some((1, 2)), "SoundFont counts");
    assert_eq!(
        by_fmt(Format::DecentSampler),
        Some((1, 1)),
        "DecentSampler counts"
    );
    assert_eq!(by_fmt(Format::Hydrogen), Some((1, 1)), "Hydrogen counts");
    assert_eq!(by_fmt(Format::Toontrack), Some((1, 2)), "Toontrack counts");
    assert_eq!(by_fmt(Format::Kontra), Some((1, 1)), "KONTRA counts");

    let rec = |label: &str| {
        status
            .recognized
            .iter()
            .find(|&&(k, _)| k == label)
            .map(|&(_, n)| n)
    };
    assert_eq!(rec("Kontakt"), Some(3));
    assert_eq!(rec("UVI"), Some(3));
    assert_eq!(rec("Ample"), Some(4));
    assert_eq!(rec("SFZ"), Some(2));
    assert_eq!(rec("SoundFont"), Some(2));
    assert_eq!(rec("DecentSampler"), Some(1));
    assert_eq!(rec("Hydrogen"), Some(1));
    assert_eq!(rec("Toontrack"), Some(2));
    assert_eq!(rec("KONTRA"), Some(1));

    // Verify AGM_Library did not pollute presets with its .ascf container when DBConfigs exist.
    let agm = catalog
        .libraries
        .iter()
        .find(|l| l.dir == dir.join("Ample/AGM_Library"))
        .expect("AGM_Library discovered");
    assert_eq!(agm.format, Format::Ample);
    assert_eq!(agm.presets.len(), 3, "AGM presets: {:?}", agm.presets);
    assert!(
        agm.presets.iter().all(|p| p
            .extension()
            .is_none_or(|e| !e.eq_ignore_ascii_case("ascf"))),
        "container .ascf should not appear when DBConfig/acpf presets exist"
    );

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unsupported_bank_error_buckets_as_unsupported_format_not_parse_error() {
    use kontra_library::{BankError, Cache, Progress, scan_with_inspector};

    let dir = tree("unsupported_bucket", &[("Legacy.ufs", "UFS2_LEGACY")]);

    let mut cache = Cache::default();
    let inspect = |_path: &Path| {
        Err(BankError::unsupported(
            "unsupported UFS2 v2 legacy encryption",
        ))
    };
    let catalog =
        scan_with_inspector(&[root(&dir)], &Progress::default(), &mut cache, &inspect).unwrap();

    let status = catalog.roots.first().expect("root status");
    let skipped = |label: &str| {
        status
            .skipped
            .iter()
            .find(|(k, _)| *k == label)
            .map(|(_, n)| *n)
    };
    assert_eq!(
        skipped("unsupported format"),
        Some(1),
        "expected unsupported format bucket, got {:?}",
        status.skipped
    );
    assert_eq!(
        skipped("parse error"),
        None,
        "unsupported format must not be bucketed as parse error: {:?}",
        status.skipped
    );
    assert!(
        catalog
            .issues
            .iter()
            .any(|i| i.unsupported && i.protection.is_open()),
        "expected Issue with unsupported=true and open protection, got {:?}",
        catalog.issues
    );

    std::fs::remove_dir_all(dir).unwrap();
}
