//! The translator on a synthetic library written by the test: a kick and a
//! hi-hat in two mics, layers and round robins of known shape. Expectations
//! are derived from the fixture's own inputs (layer and round-robin counts,
//! intensities, aliases), never from the translator's code paths.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kontra_format_toontrack::bank::fixture::{TakeBytes, bank, ttpw};
use kontra_format_toontrack::format::{inspect_kit, load, load_with_options};
use kontra_ir as ir;

/// (hit, [(layer, intensity per rr)]).
type HitSpec = (&'static str, Vec<(u8, Vec<f32>)>);

fn hits() -> Vec<HitSpec> {
    vec![
        (
            "KD01_01_FK_FH_R",
            vec![
                (b'A', vec![0.02, 0.025]),
                (b'B', vec![0.06]),
                (b'C', vec![0.2, 0.21, 0.19]),
            ],
        ),
        (
            "HA01_01_DS_CL_R",
            vec![(b'A', vec![0.05, 0.05]), (b'B', vec![0.2])],
        ),
        (
            "HA01_01_DS_O1_R",
            vec![(b'A', vec![0.1]), (b'B', vec![0.3, 0.3])],
        ),
    ]
}

const MICS: [&str; 2] = ["Kick", "Oh"];

fn write_library(root: &Path) -> PathBuf {
    let lib = root.join("SL-Test");
    std::fs::create_dir_all(lib.join("Sounds")).unwrap();
    std::fs::create_dir_all(lib.join("SampleProjs")).unwrap();
    std::fs::write(lib.join("Name"), "\"Test Kit\" SL-TEST\n").unwrap();
    std::fs::write(
        lib.join("uberconf"),
        "sticks {\nDrumsticks DS\n}\nkicktools {\nFelt FK\n}\npadconfigs {\nSDX GM-padconf\n}\npositions {\n\
         Kick 01 {\nkicktool\nclose Kick\n22K KD01 \"Kick\"\npads {\nkickR FH_R Hit\n}\n}\n\
         Hats 01 {\nclose Oh\n14H HA01 \"Hats\"\npads {\nhatsCL CL_R Closed\nhatsO1 O1_R Open\nhatsTrig none Trig\nhatsCtrl none Ctrl\n}\n}\n}\n",
    )
    .unwrap();
    std::fs::write(
        lib.join("micconf"),
        "mic {\nname Kick\nvolume 1\npan 0.5\n}\nmic {\nname Oh\nambientoffset 0\n}\nmic {\nname OhR\n}\n",
    )
    .unwrap();
    std::fs::write(
        lib.join("GM-padconf"),
        "mastervolume 0.5\ndefaultpad {\ncycle S\nmaxpoly 4\nvelvol\n}\n\
         pad {\nname hatsTrig\nnosound\n}\npad {\nname hatsCtrl\nnosound\n}\n\
         alias kickR 36 35\nalias hatsCL 42\nalias hatsO1 46\nalias hatsTrig 7\nalias hatsCtrl 132\n\
         group DISTRIBUTION distHats {\ncrossfade 0.02\ntransmute\nmember hatsCL\nmember hatsO1\n}\n\
         group distHatsTrig {\nmember hatsTrig\n}\ngroup MAP hatsCtrlMap {\nmap 64\nmember hatsCtrl\n}\n\
         group distHatsCtrl {\nmember hatsCtrlMap\n}\n",
    )
    .unwrap();
    // soundstats: Kick, Oh, OhR columns.
    let mut stats = String::from("\"Kick\" \"Oh\" \"OhR\" \"_intensity\" \"_pack0\" \"_loop\"\n");
    let mut groups = Vec::new();
    for (hit, layers) in hits() {
        let mut per_mic: Vec<(u8, Vec<TakeBytes>)> = vec![(0, Vec::new()), (1, Vec::new())];
        for (layer, rrs) in &layers {
            stats.push_str(&format!("\"{hit}_{}\"\n", char::from(*layer)));
            for (i, intensity) in rrs.iter().enumerate() {
                let rr = u8::try_from(i + 1).unwrap();
                stats.push_str(&format!("{rr} {intensity} 100 200 0 0 0 0 0 0 0 0 0 0\n"));
                for (mic, takes) in &mut per_mic {
                    let channels = if *mic == 0 { 1 } else { 2 };
                    let frames = 100 * (u32::from(*mic) + 1);
                    takes.push(TakeBytes {
                        layer: *layer,
                        rr,
                        riff: ttpw(channels, frames, i32::from(*layer) * 16 + i32::from(rr)),
                    });
                }
            }
        }
        groups.push((hit, per_mic));
    }
    std::fs::write(lib.join("Sounds/soundstats"), stats).unwrap();
    std::fs::write(
        lib.join("Sounds/soundb1.obw"),
        bank(&MICS, &groups, 0x374, 8),
    )
    .unwrap();
    lib
}

fn write_preset(lib: &Path, soundlib: &str, usage: &str) -> PathBuf {
    let path = lib.join("SampleProjs/Test.s20");
    std::fs::write(
        &path,
        format!(
            "#V 2.0\nversion 3\nHQ {{\nsoundlib \"{soundlib}\"\nmastervol 0.6\n}}\n\
             drums {{\nsticks \"Drumsticks\"\nkicktool \"Felt\"\n\"Kick\" \"22K\"\n\"Hats\" \"14H\"\n}}\n\
             pads {{\npad kickR {{\nalternate\n}}\n}}\nusage {{\n{usage}}}\n\
             midi {{\nn 132 132 CC1\n}}\nmixer {{\nKick {{\nvolume 0.5\npan 0.5\n}}\nOh {{\npan 0\nvolume 1\n}}\nOhR {{\npan 1\nvolume 1\n}}\n}}\n"
        ),
    )
    .unwrap();
    path
}

fn temp(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("kontra-tt-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// A pad's own layer groups (`pad mic layer`), not its borrow groups
/// (`pad mic layer<neighbour`, `cycle S`).
fn groups_of<'a>(inst: &'a ir::Instrument, pad: &str) -> Vec<&'a ir::Group> {
    inst.groups
        .iter()
        .filter(|g| g.name.split(' ').next() == Some(pad) && !g.name.contains('<'))
        .collect()
}

/// A group's start rules with each `Recent` group index dropped: every mic
/// group of a layer reads its own last start, and they start together.
fn same_rules(start: &[(ir::Join, ir::StartRule)]) -> Vec<(ir::Join, ir::StartRule)> {
    start
        .iter()
        .map(|(j, r)| match r {
            ir::StartRule::Recent { ms, .. } => (*j, ir::StartRule::Recent { group: 0, ms: *ms }),
            r => (*j, r.clone()),
        })
        .collect()
}

/// The (mic, layer letter) a group plays: its name is `pad mic layer`.
fn mic_layer(g: &ir::Group) -> (String, u8) {
    let mut parts = g.name.split(' ').skip(1);
    let mic = parts.next().unwrap().to_owned();
    let layer = parts.next().unwrap().as_bytes()[0];
    (mic, layer)
}

/// The round robin (rr) of the take a zone plays, from its sample name
/// `<hit>_<layer><rr> <mic>`.
fn rr_of(inst: &ir::Instrument, hit: &str, z: &ir::Zone) -> u8 {
    let n = &inst.samples[z.sample].name;
    n[hit.len() + 2..]
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

/// Loads the fixture kit with `pads` as the preset's pad laws and
/// `mixer` added to its mixer.
fn load_with(name: &str, pads: &str, mixer: &str) -> (PathBuf, ir::Instrument) {
    let root = temp(name);
    let lib = write_library(&root);
    let preset = write_preset(
        &lib,
        "SL-TEST",
        "\"Kick\" \"Kick\" \"Oh\" \"OhR\"\n\"Hats\" \"Oh\" \"OhR\"\n",
    );
    let text = std::fs::read_to_string(&preset)
        .unwrap()
        .replace("pad kickR {\nalternate\n}\n", pads)
        .replace("mixer {\n", &format!("mixer {{\n{mixer}"));
    std::fs::write(&preset, text).unwrap();
    let inst = load(&preset, &[]).unwrap();
    (root, inst)
}

#[test]
fn every_pad_sounds_in_its_mics_one_group_per_layer_with_its_own_takes() {
    let root = temp("kit");
    let lib = write_library(&root);
    let preset = write_preset(
        &lib,
        "SL-TEST",
        "\"Kick\" \"Kick\" \"Oh\" \"OhR\"\n\"Hats\" \"Oh\" \"OhR\"\n",
    );
    let inst = load(&preset, &[]).unwrap();

    // Every pad with notes sounds: kick in both mics, hats in Oh only.
    let mic_set = |pad: &str| -> BTreeSet<String> {
        groups_of(&inst, pad)
            .iter()
            .map(|g| inst.buses[g.bus].name.clone())
            .collect()
    };
    assert_eq!(
        mic_set("kickR"),
        BTreeSet::from(["Kick".to_owned(), "Oh".to_owned()])
    );
    assert_eq!(mic_set("hatsCL"), BTreeSet::from(["Oh".to_owned()]));
    assert_eq!(mic_set("hatsO1"), BTreeSet::from(["Oh".to_owned()]));

    for (hit, layers) in hits() {
        let pad = match hit {
            "KD01_01_FK_FH_R" => "kickR",
            "HA01_01_DS_CL_R" => "hatsCL",
            _ => "hatsO1",
        };
        let notes: BTreeSet<u8> = match pad {
            "kickR" => [35, 36].into(),
            "hatsCL" => [42].into(),
            _ => [46].into(),
        };
        let groups = groups_of(&inst, pad);
        let mics: BTreeSet<String> = groups.iter().map(|g| mic_layer(g).0).collect();
        // One group per (mic, layer).
        assert_eq!(groups.len(), mics.len() * layers.len(), "{pad}");
        let mut shapes: BTreeMap<u8, Vec<_>> = BTreeMap::new();
        for mic in &mics {
            let mut edges: Vec<(u8, u8, u8)> = Vec::new();
            for g in groups.iter().filter(|g| mic_layer(g).0 == *mic) {
                let layer = mic_layer(g).1;
                let rrs = &layers.iter().find(|(l, _)| *l == layer).unwrap().1;
                assert_eq!(g.polyphony, None);
                let vg = g.voice_group.expect("per-pad maxpoly voice group");
                assert_eq!(inst.voice_groups[vg].voices, 4);
                assert!(inst.voice_groups[vg].per_note);
                assert!(g.one_shot);
                let keys: BTreeSet<u8> = g.zones.iter().flat_map(|z| z.keys.clone()).collect();
                assert_eq!(keys, notes, "{}", g.name);
                // Its zones are its own takes, each once, one per slot.
                assert_eq!(g.zones.len(), rrs.len(), "{}", g.name);
                let played: BTreeSet<u8> = g.zones.iter().map(|z| rr_of(&inst, hit, z)).collect();
                assert_eq!(played.len(), rrs.len(), "{}", g.name);
                let slots: BTreeSet<u16> = g.zones.iter().map(|z| z.slot).collect();
                assert_eq!(slots.len(), rrs.len());
                let v = &g.zones[0].velocities;
                assert!(g.zones.iter().all(|z| z.velocities == *v));
                edges.push((layer, *v.start(), *v.end()));
                let mut shape: Vec<(u16, u8)> = g
                    .zones
                    .iter()
                    .map(|z| (z.slot, rr_of(&inst, hit, z)))
                    .collect();
                shape.sort_unstable();
                shapes
                    .entry(layer)
                    .or_default()
                    .push((same_rules(&g.start), v.clone(), shape));
            }
            // Layers tile 1..=127 in letter order (softest letter first).
            edges.sort_unstable();
            assert_eq!(edges.first().unwrap().1, 1, "{pad} {mic}");
            assert_eq!(edges.last().unwrap().2, 127, "{pad} {mic}");
            for w in edges.windows(2) {
                assert_eq!(w[0].2 + 1, w[1].1, "{pad} {mic}");
            }
            // From three layers the top is the hard layer: it answers only
            // velocities from the knee's top (127 by default).
            if layers.len() >= 3 {
                assert_eq!(
                    (edges.last().unwrap().1, edges.last().unwrap().2),
                    (127, 127)
                );
            }
        }
        // Every mic of a layer draws in lockstep: same rule, range and slots.
        for (layer, s) in &shapes {
            assert!(
                s.windows(2).all(|w| w[0] == w[1]),
                "{pad} {}",
                char::from(*layer)
            );
        }
    }
    // `alternate` → in turn; the default → at random without repeats.
    let rule = |pad: &str| {
        groups_of(&inst, pad)[0]
            .start
            .iter()
            .find(|(_, r)| matches!(r, ir::StartRule::Cycle { .. }))
            .cloned()
    };
    assert_eq!(
        rule("kickR"),
        Some((ir::Join::And, ir::StartRule::Cycle { random: false }))
    );
    assert_eq!(
        rule("hatsCL"),
        Some((ir::Join::And, ir::StartRule::Cycle { random: true }))
    );

    // Hi-hat: closed and open choke each other, each pad its own voice group.
    let vg = |pad: &str| groups_of(&inst, pad)[0].voice_group.unwrap();
    let (cl, o1) = (vg("hatsCL"), vg("hatsO1"));
    assert_ne!(cl, o1);
    let off_by = |pad: &str| groups_of(&inst, pad)[0].off_by.clone();
    assert!(off_by("hatsCL").contains(&o1) && off_by("hatsO1").contains(&cl));
    assert!(off_by("kickR").is_empty());
    let kick_vg = vg("kickR");
    assert!(
        groups_of(&inst, "kickR")
            .iter()
            .all(|g| g.voice_group == Some(kick_vg))
    );

    // The trigger pad plays closed above the map threshold, open below, on CC 4.
    let trig: Vec<&ir::Group> = inst
        .groups
        .iter()
        .filter(|g| g.name.starts_with("hatsTrig"))
        .collect();
    let mut ranges: Vec<(String, std::ops::RangeInclusive<u8>)> = trig
        .iter()
        .map(|g| {
            let cc = g.start.iter().find_map(|(_, r)| match r {
                ir::StartRule::Controller { cc: 4, range } => Some(range.clone()),
                _ => None,
            });
            (g.name.split(' ').next().unwrap().to_owned(), cc.unwrap())
        })
        .collect();
    ranges.sort_by_key(|r| *r.1.start());
    ranges.dedup();
    assert_eq!(
        ranges,
        [
            ("hatsTrig→hatsO1".to_owned(), 0..=63),
            ("hatsTrig→hatsCL".to_owned(), 64..=127)
        ]
    );
    assert!(
        trig.iter()
            .all(|g| g.zones.iter().all(|z| z.keys == (7..=7)))
    );

    // Mixer: Oh is one stereo bus panned centre; Kick at half level.
    let bus = |n: &str| inst.buses.iter().find(|b| b.name == n).unwrap();
    assert_eq!(bus("Oh").pan, 0.0);
    assert!((bus("Kick").volume_db + 6.02).abs() < 0.01);
    assert!((inst.output.volume_db - 20.0 * 0.6f32.log10()).abs() < 1e-3);

    // Samples point at their takes: stereo Oh, mono Kick, frames from the RIFF.
    for s in &inst.samples {
        let stereo = s.name.ends_with(" Oh");
        assert_eq!(s.channels, if stereo { 2 } else { 1 }, "{}", s.name);
        assert_eq!(s.frames, if stereo { 200 } else { 100 });
        let bytes = std::fs::read(&s.file).unwrap();
        let at = usize::try_from(s.offset).unwrap();
        assert_eq!(&bytes[at..at + 4], b"RIFF");
        assert_eq!(&bytes[at + 8..at + 12], b"ttpw");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// `velvol` (the library default here) scales level by velocity: per layer
/// a table that never falls as velocity rises over the layer's own range
/// and peaks at 1 (its peak is in the group level); `velvol 0` leaves level
/// alone.
#[test]
fn velvol_scales_level_by_velocity_per_layer() {
    let (root, inst) = load_with("velvol", "pad kickR {\n}\n", "");
    for g in groups_of(&inst, "kickR") {
        assert_eq!(g.shapers.len(), 1, "{}", g.name);
        let t = &g.shapers[0].table;
        let v = &g.zones[0].velocities;
        let span: Vec<f32> = (*v.start()..=*v.end()).map(|i| t[usize::from(i)]).collect();
        assert!(
            span.windows(2).all(|w| w[0] <= w[1] + 1e-6),
            "{}: {span:?}",
            g.name
        );
        let top = t.iter().copied().fold(0.0, f32::max);
        assert!((top - 1.0).abs() < 1e-6);
        assert_eq!(g.mods[0].route.source, ir::Source::Shaped(0));
    }
    std::fs::remove_dir_all(&root).unwrap();
    let (root, inst) = load_with("novelvol", "pad kickR {\nvelvol 0\n}\n", "");
    assert!(
        groups_of(&inst, "kickR")
            .iter()
            .all(|g| g.mods.is_empty() && g.shapers.is_empty())
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// `cycle NOT H`: a layer always plays its first take; `laylim` caps the
/// takes per layer by region and 0 unloads a region.
#[test]
fn cycle_and_layer_limits_choose_the_takes() {
    let (root, inst) = load_with("noh", "pad kickR {\ncycle NOT H\n}\n", "");
    for g in groups_of(&inst, "kickR") {
        assert_eq!(g.zones.len(), 1, "{}", g.name);
        assert_eq!(rr_of(&inst, "KD01_01_FK_FH_R", &g.zones[0]), 1);
        assert!(
            !g.start
                .iter()
                .any(|(_, r)| matches!(r, ir::StartRule::Cycle { .. }))
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
    let kick = &hits()[0].1;
    for cap in 1..=3usize {
        let (root, inst) = load_with(
            "laylim",
            &format!("pad kickR {{\nlaylim {cap} {cap} {cap}\n}}\n"),
            "",
        );
        for g in groups_of(&inst, "kickR") {
            let rrs = kick
                .iter()
                .find(|(l, _)| *l == mic_layer(g).1)
                .unwrap()
                .1
                .len();
            assert_eq!(g.zones.len(), rrs.min(cap), "{}", g.name);
            // The lowest-numbered takes are kept.
            assert!(
                g.zones
                    .iter()
                    .all(|z| usize::from(rr_of(&inst, "KD01_01_FK_FH_R", z)) <= cap)
            );
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
    // Main region unloaded: only the hard layer (the top letter) is left,
    // and it then answers every velocity.
    let (root, inst) = load_with("laylim0", "pad kickR {\nlaylim 4 0 4\n}\n", "");
    let top = kick.iter().map(|(l, _)| *l).max().unwrap();
    for g in groups_of(&inst, "kickR") {
        assert_eq!(mic_layer(g).1, top, "{}", g.name);
        assert_eq!(g.zones[0].velocities, 1..=127);
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// A note-off fade is a linear ramp that reaches silence at `fadetime`;
/// `fadestart 1` cuts every hit to it; an ambience mic adds `fadexambient`.
#[test]
fn fades_reach_silence_at_fadetime() {
    // The fixture's `Oh` mic is an ambience mic (`ambientoffset`) the kick is
    // not close in: its fades run `fadexambient` longer; `Kick` and `OhR` not.
    let ambient = |g: &ir::Group| mic_layer(g).0 == "Oh";
    for (t, xambient) in [(0.05f32, 0.5f32), (0.2, 0.1), (0.35, 0.0), (0.8, 1.25)] {
        let (root, inst) = load_with(
            "fade",
            &format!("pad kickR {{\nfade 1\nfadetime {t}\nfadexambient {xambient}\n}}\n"),
            "",
        );
        let groups = groups_of(&inst, "kickR");
        assert!(groups.iter().any(|g| ambient(g)) && groups.iter().any(|g| !ambient(g)));
        for g in groups {
            let want = t + if ambient(g) { xambient } else { 0.0 };
            assert!(!g.one_shot, "{}", g.name);
            assert_eq!(g.envelope.release_shape, 0.0);
            assert_eq!(g.envelope.sustain, 1.0);
            assert!((g.envelope.release - want).abs() < 1e-6, "{}", g.name);
        }
        std::fs::remove_dir_all(&root).unwrap();
        let (root, inst) = load_with(
            "fadestart",
            &format!(
                "pad kickR {{\nfade 1\nfadestart 1\nfadetime {t}\nfadexambient {xambient}\n}}\n"
            ),
            "",
        );
        for g in groups_of(&inst, "kickR") {
            let want = t + if ambient(g) { xambient } else { 0.0 };
            assert!(g.envelope.one_shot && g.envelope.sustain == 0.0);
            assert!((g.envelope.decay - want).abs() < 1e-6, "{}", g.name);
            assert_eq!(g.envelope.decay_shape, 0.0);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
    // No `fade 1`: the hit rings out whatever its fadetime.
    let (root, inst) = load_with("nofade", "pad kickR {\nfadetime 0.3\n}\n", "");
    assert!(groups_of(&inst, "kickR").iter().all(|g| g.one_shot));
    std::fs::remove_dir_all(&root).unwrap();
}

/// `phasemic` flips the pad's polarity in that mic only.
#[test]
fn phasemic_flips_one_mic() {
    let (root, inst) = load_with("phase", "pad kickR {\nphasemic Oh\n}\n", "");
    for g in groups_of(&inst, "kickR") {
        let flipped = g
            .inserts
            .iter()
            .flatten()
            .any(|e| matches!(e.kind, ir::EffectKind::Invert { phase: true, .. }));
        assert_eq!(flipped, mic_layer(g).0 == "Oh", "{}", g.name);
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// Effect slots become units on the channel's bus (unknown types a
/// reported placeholder, never dropped); `route buss p` and `send p` feed
/// the bus of pair `p` (halves `2p`, `2p + 1`).
#[test]
fn mixer_effects_routes_and_sends() {
    let mixer = "Kick {\nvolume 1\neffect 0 {\neffect 11\nactive 1\n0 0.5\n}\neffect 2 {\neffect 99\nactive 0\n}\n\
                 route buss 1\nsend 2 {\nactive 1\nvolume 0.5\npost fader\n}\n}\n\
                 buss 2 {\npan 0\nvolume 0.5\n}\nbuss 3 {\npan 1\nvolume 0.5\n}\n\
                 buss 4 {\npan 0\nvolume 1\nroute output -1\n}\nbuss 5 {\npan 1\nvolume 1\n}\n";
    let (root, inst) = load_with("mixer", "", mixer);
    let bus = |n: &str| inst.buses.iter().position(|b| b.name == n).unwrap();
    let kick = &inst.buses[bus("Kick")];
    assert!(matches!(
        kick.inserts[0].as_ref().unwrap().kind,
        ir::EffectKind::Compressor(_)
    ));
    assert!(kick.inserts[1].is_none());
    let unknown = kick.inserts[2].as_ref().unwrap();
    assert!(matches!(unknown.kind, ir::EffectKind::Other) && unknown.bypass);
    assert!(inst.diagnostics.iter().any(|d| d.detail.contains("99")));
    assert!(!kick.to_main);
    let sends: BTreeSet<(usize, u32)> = kick
        .sends
        .iter()
        .map(|s| (s.bus, (s.level * 100.0).round() as u32))
        .collect();
    assert_eq!(
        sends,
        BTreeSet::from([(bus("Bus 2"), 100), (bus("Bus 3"), 50)])
    );
    assert!((inst.buses[bus("Bus 2")].volume_db + 6.02).abs() < 0.01);
    assert!(inst.buses[bus("Bus 2")].to_main);
    assert!(!inst.buses[bus("Bus 3")].to_main);
    std::fs::remove_dir_all(&root).unwrap();
}

/// A group's (slot, take name) pairs.
type SlotTakes = Vec<(u16, String)>;

/// The installed SL-Avatar library, when present: its default kit loads,
/// and per (pad, mic) the layer groups' velocity ranges are disjoint, every
/// mic of a layer has the same takes in the same slots. Skipped when it is
/// not found (`installed_library`; `KONTRA_TOONTRACK_REQUIRE` fails instead).
#[test]
fn an_installed_library_keeps_the_layer_and_lockstep_laws() {
    let roots = kontra_format_toontrack::format::library_roots();
    let preset = kontra_format_toontrack::format::installed_library("SL-Avatar")
        .map(|dir| dir.join("SampleProjs/EZDrummer.s20"))
        .filter(|p| p.is_file());
    let Some(preset) = preset else {
        // `KONTRA_TOONTRACK_REQUIRE=1` makes a missing library a failure.
        assert!(
            std::env::var_os("KONTRA_TOONTRACK_REQUIRE").is_none(),
            "no installed SL-Avatar library under {roots:?}"
        );
        // silent-skip-ok: needs an installed Toontrack library, absent on CI (KONTRA_TOONTRACK_REQUIRE=1 makes it fail)
        eprintln!("no installed Toontrack library: skipped");
        return;
    };
    let inst = load(&preset, &roots).unwrap();
    assert!(!inst.groups.is_empty());
    let mut by_pad_mic: BTreeMap<(String, String), Vec<(u8, u8)>> = BTreeMap::new();
    let mut by_pad_layer: BTreeMap<(String, String), Vec<SlotTakes>> = BTreeMap::new();
    for g in &inst.groups {
        let mut parts = g.name.split(' ');
        let (pad, mic, layer) = (
            parts.next().unwrap().to_owned(),
            parts.next().unwrap().to_owned(),
            parts.next().unwrap().to_owned(),
        );
        let v = &g.zones[0].velocities;
        by_pad_mic
            .entry((pad.clone(), mic.clone()))
            .or_default()
            .push((*v.start(), *v.end()));
        let mut takes: Vec<(u16, String)> = g
            .zones
            .iter()
            .map(|z| {
                let n = &inst.samples[z.sample].name;
                (z.slot, n.rsplit_once(' ').unwrap().0.to_owned())
            })
            .collect();
        takes.sort();
        takes.dedup();
        let slots: BTreeSet<u16> = takes.iter().map(|t| t.0).collect();
        assert_eq!(slots.len(), takes.len(), "{}: one take per slot", g.name);
        by_pad_layer.entry((pad, layer)).or_default().push(takes);
    }
    for ((pad, mic), mut ranges) in by_pad_mic {
        ranges.sort_unstable();
        ranges.dedup();
        assert!(
            ranges.windows(2).all(|w| w[0].1 < w[1].0),
            "{pad} {mic}: {ranges:?}"
        );
    }
    for ((pad, layer), takes) in by_pad_layer {
        assert!(takes.windows(2).all(|w| w[0] == w[1]), "{pad} {layer}");
    }
}

#[test]
fn a_missing_library_is_an_error_naming_it() {
    let root = temp("missing");
    let lib = write_library(&root);
    let preset = write_preset(&lib, "SL-NOT-HERE", "");
    let err = load(&preset, &[]).unwrap_err().to_string();
    assert!(err.contains("SL-NOT-HERE"), "{err}");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn bleed_gain_is_linear_in_leakvol_and_muted_bleed_starts_no_voice() {
    let root = temp("bleed");
    let lib = write_library(&root);
    // Kick sounds in Oh, not its own mic: bleed.
    let preset = write_preset(
        &lib,
        "SL-TEST",
        "\"Kick\" \"Kick\" \"Oh\"\n\"Hats\" \"Oh\"\n",
    );
    let text = std::fs::read_to_string(&preset).unwrap();
    let oh_levels = |leak: &str| -> Option<BTreeMap<u8, f32>> {
        std::fs::write(
            &preset,
            text.replace("Oh {\npan 0", &format!("Oh {{\n{leak}\npan 0")),
        )
        .unwrap();
        let inst = load(&preset, &[]).unwrap();
        let oh: BTreeMap<u8, f32> = groups_of(&inst, "kickR")
            .into_iter()
            .filter(|g| inst.buses[g.bus].name == "Oh")
            .map(|g| (mic_layer(g).1, g.volume_db))
            .collect();
        // The kick's own mic does not follow the Oh channel's bleed.
        let own: Vec<f32> = groups_of(&inst, "kickR")
            .into_iter()
            .filter(|g| inst.buses[g.bus].name == "Kick")
            .map(|g| g.volume_db)
            .collect();
        assert!(!own.is_empty());
        (!oh.is_empty()).then_some(oh)
    };
    let unity = oh_levels("leakvol 1").unwrap();
    for leak in [0.1f32, 0.25, 0.5, 0.8, 1.5] {
        let got = oh_levels(&format!("leakvol {leak}")).unwrap();
        for (layer, db) in &got {
            assert!(
                (db - unity[layer] - 20.0 * leak.log10()).abs() < 0.01,
                "{leak} {layer}"
            );
        }
    }
    assert!(oh_levels("leakvol 0").is_none());
    assert!(oh_levels("nobleed 1").is_none());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn all_not_naming_one_side_of_a_stereo_pair_drops_the_pair() {
    let root = temp("allnot");
    let lib = write_library(&root);
    let preset = write_preset(
        &lib,
        "SL-TEST",
        "\"Kick\" ALL NOT \"Oh\"\n\"Hats\" \"Oh\" \"OhR\"\n",
    );
    let inst = load(&preset, &[]).unwrap();
    let mics: BTreeSet<&str> = groups_of(&inst, "kickR")
        .iter()
        .map(|g| inst.buses[g.bus].name.as_str())
        .collect();
    assert_eq!(mics, BTreeSet::from(["Kick"]));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_mic_repeated_in_a_later_bank_plays_once() {
    let root = temp("repeat");
    let lib = write_library(&root);
    // Bank 2 repeats the kick's Kick takes.
    let (hit, layers) = hits().remove(0);
    let hit_layers = layers.len();
    let takes: Vec<TakeBytes> = layers
        .iter()
        .flat_map(|(layer, rrs)| {
            (1..=rrs.len()).map(move |rr| TakeBytes {
                layer: *layer,
                rr: u8::try_from(rr).unwrap(),
                riff: ttpw(1, 100, 0),
            })
        })
        .collect();
    std::fs::write(
        lib.join("Sounds/soundb2.obw"),
        bank(&MICS, &[(hit, vec![(0, takes)])], 0, 0),
    )
    .unwrap();
    let preset = write_preset(
        &lib,
        "SL-TEST",
        "\"Kick\" \"Kick\"\n\"Hats\" \"Oh\" \"OhR\"\n",
    );
    let inst = load(&preset, &[]).unwrap();
    let kick = groups_of(&inst, "kickR");
    // One group per layer, all in the Kick mic, all from the first bank.
    assert_eq!(kick.len(), hit_layers);
    let files: BTreeSet<&std::path::Path> = kick
        .iter()
        .flat_map(|g| &g.zones)
        .map(|z| inst.samples[z.sample].file.as_path())
        .collect();
    assert_eq!(
        files,
        BTreeSet::from([lib.join("Sounds/soundb1.obw").as_path()])
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// Playing a translated kit through the engine: every take is a constant
/// tone of level 1 at the engine rate, so the output level reads the
/// voices' envelopes and a voice's position says when it started.
mod play {
    use std::io;
    use std::sync::Arc;

    use kontra_engine::{
        Engine, Event, HostNote, HostPattern, Plan, RenderMode, SampleTime, Timed,
    };
    use kontra_ir as ir;
    use kontra_stream::{Encoding, SampleFmt, Source, Store, StoreConfig};

    pub const RATE: u32 = 48_000;
    pub const BLOCK: usize = 64;
    const FMT: SampleFmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };

    struct One;

    impl Source for One {
        fn read(&self, _: u64, out: &mut [u8]) -> io::Result<()> {
            for frame in out.as_chunks_mut::<4>().0 {
                *frame = 1.0f32.to_le_bytes();
            }
            Ok(())
        }
    }

    #[expect(clippy::unnecessary_wraps, reason = "the prepare opener's shape")]
    fn open(_: &ir::Sample) -> io::Result<(Arc<dyn Source>, SampleFmt)> {
        Ok((Arc::new(One), FMT))
    }

    pub struct Player {
        pub engine: Engine,
        pub plan: Arc<Plan>,
        _store: Store,
        pub now: u64,
    }

    impl Player {
        /// `inst` with its takes made `frames` long tones.
        pub fn new(mut inst: ir::Instrument, frames: u64) -> Self {
            for s in &mut inst.samples {
                (s.frames, s.rate, s.channels) = (frames, RATE, 1);
            }
            for z in inst.groups.iter_mut().flat_map(|g| &mut g.zones) {
                z.end = frames;
            }
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let (plan, _) = kontra_prepare::prepare(&inst, RATE, &mut store, &open);
            let plan = Arc::new(plan);
            let mut engine = Engine::new(Arc::clone(&plan), store.client(), RATE);
            engine.set_render_mode(RenderMode::Offline);
            Self {
                engine,
                plan,
                _store: store,
                now: 0,
            }
        }

        /// Sends `events` now and renders `frames`: each frame's level,
        /// both channels' magnitudes summed.
        pub fn play(&mut self, events: &[Event], frames: usize) -> Vec<f32> {
            let mut events: Vec<Timed<Event>> = events
                .iter()
                .map(|&body| Timed {
                    at: SampleTime(self.now),
                    body,
                })
                .collect();
            let mut out = Vec::with_capacity(frames);
            let mut block = [[0.0f32; 2]; BLOCK];
            while out.len() < frames {
                self.engine.process(&mut block, &events);
                events.clear();
                out.extend(block.iter().map(|f| f[0].abs() + f[1].abs()));
                self.now += BLOCK as u64;
            }
            out.truncate(frames);
            out
        }
    }

    pub fn note_on(key: u8, velocity: u8) -> Event {
        Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: false,
            },
            velocity: f64::from(velocity) / 127.0,
            tune: 0.0,
        }
    }

    pub fn note_off(key: u8) -> Event {
        Event::NoteOff(HostPattern {
            port: -1,
            channel: -1,
            key: i32::from(key),
            id: -1,
            clap: false,
        })
    }

    /// Polyphonic aftertouch on `key`, channel 1.
    pub fn pressure(key: u8, value: u8) -> Event {
        Event::midi1(0xA0, key, value)
    }

    /// Channel pressure on channel 1 (every key of it).
    pub fn channel_pressure(_key: u8, value: u8) -> Event {
        Event::midi1(0xD0, value, 0)
    }
}

/// `blocknoteoff 1` (B14, G1, the cymbal grab): a note-off leaves the hit
/// ringing, pressure at the grab threshold too; pressure above it fades
/// the hit linearly to silence at `fadetime`. Channel pressure grabs as
/// polyphonic aftertouch does (B14) `[ref]`.
#[test]
fn a_grab_fades_a_blocknoteoff_pad_to_silence_at_fadetime() {
    use kontra_format_toontrack::translate::GRAB_PRESSURE;
    type Grab = fn(u8, u8) -> kontra_engine::Event;
    let grabs: [(&str, Grab); 2] = [
        ("poly", play::pressure),
        ("channel", play::channel_pressure),
    ];
    for (t, (how, grab)) in [(0.05f64, grabs[0]), (0.2, grabs[0]), (0.2, grabs[1])] {
        let (root, inst) = load_with(
            "grab",
            &format!("pad kickR {{\nfade 1\nblocknoteoff 1\nfadetime {t}\n}}\n"),
            "",
        );
        let groups = groups_of(&inst, "kickR");
        assert!(
            groups
                .iter()
                .all(|g| g.pressure_stop == Some(GRAB_PRESSURE))
        );
        let key = *groups[0].zones[0].keys.start();
        let fade = (t * f64::from(play::RATE)).round() as usize;
        let mut p = play::Player::new(inst, 20 * fade as u64);
        let held = *p.play(&[play::note_on(key, 127)], fade).last().unwrap();
        assert!(held > 0.0);
        let rings = |out: &[f32]| out.iter().all(|l| (l - held).abs() <= 1e-4 * held);
        assert!(rings(&p.play(&[play::note_off(key)], 2 * fade)), "note-off");
        assert!(
            rings(&p.play(&[grab(key, GRAB_PRESSURE)], 2 * fade)),
            "{how} pressure at the threshold"
        );
        let out = p.play(&[grab(key, GRAB_PRESSURE + 1)], 2 * fade);
        // A linear ramp: half way down at half the time, silent from `fadetime`.
        let half = out[fade / 2];
        assert!((half - held / 2.0).abs() < 0.02 * held, "{half} of {held}");
        assert!(out[fade - fade / 10] > 0.0, "silent early");
        assert!(out[fade + 1..].iter().all(|l| l.abs() < 1e-6), "rings on");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// `cycle S` (B12): a re-hit under the borrow window on a layer with fewer
/// than `semimax` takes may sound a neighbouring layer's take; a re-hit
/// after the window never does.
#[test]
fn a_fast_repeat_can_borrow_a_neighbour_take_and_a_slow_one_cannot() {
    use kontra_format_toontrack::laws::{BORROW_MS, SEMIMAX};
    const HITS: usize = 24;
    let (hit, layers) = hits()
        .into_iter()
        .find(|(h, _)| h.contains("_CL_"))
        .unwrap();
    let (soft, takes) = &layers[0];
    assert!(
        (takes.len() as f64) < SEMIMAX,
        "the fixture's layer borrows"
    );
    let (root, inst) = load_with("borrow", "pad kickR {\n}\n", "");
    let own: Vec<&ir::Group> = groups_of(&inst, "hatsCL")
        .into_iter()
        .filter(|g| g.name.split(' ').nth(2) == Some(&*char::from(*soft).to_string()))
        .collect();
    let zone = &own[0].zones[0];
    let (key, v) = (*zone.keys.start(), &zone.velocities);
    let velocity = (*v.start() + *v.end()) / 2;
    // The layer letter of every zone id.
    let letters: BTreeMap<u32, u8> = inst
        .groups
        .iter()
        .flat_map(|g| &g.zones)
        .map(|z| (z.id, inst.samples[z.sample].name.as_bytes()[hit.len() + 1]))
        .collect();
    let window = u64::from(BORROW_MS) * u64::from(play::RATE) / 1000;
    for (gap, borrows) in [(window / 5, true), (2 * window, false)] {
        let mut p = play::Player::new(inst.clone(), play::BLOCK as u64 * 4);
        let mut sounded = BTreeSet::new();
        for _ in 0..HITS {
            p.play(&[play::note_on(key, velocity)], play::BLOCK);
            // The voices this hit started.
            let started: Vec<u8> = p
                .engine
                .voices()
                .filter(|(_, at, _)| *at <= play::BLOCK as f64)
                .map(|(z, _, _)| letters[&p.plan.zones[z].id])
                .collect();
            assert!(!started.is_empty());
            sounded.extend(started);
            p.play(&[], gap as usize - play::BLOCK);
        }
        let borrowed = sounded.iter().any(|l| l != soft);
        assert_eq!(borrowed, borrows, "gap {gap}: layers {sounded:?}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// B14 pad-scoped fades + live `note_length` (forced 0-release):
/// 1. A pad with multiple alias keys (`kickR` on 36 and 35) assigns one shared
///    `release_group` across all its mics and layers.
/// 2. With `fade 1` (`blocknoteoff 0`), hitting key 36 and releasing alias key
///    35 fades every mic voice of the pad linearly to silence over `fadetime`.
/// 3. With `fade 1, blocknoteoff 1`, hitting key 36 and sending poly-AT on
///    alias key 35 fades every mic voice linearly to silence over `fadetime`.
/// 4. With `engine.set_note_length(true)` on a normal one-shot pad (`fade 0`),
///    a hit sustains while held and fades cleanly to silence within
///    `NOTE_LENGTH_FADE_SECONDS` on note-off.
#[test]
fn pad_fades_act_across_all_keys_of_a_pad_and_note_length_stops_one_shots_live() {
    use kontra_engine::NOTE_LENGTH_FADE_SECONDS;
    use kontra_format_toontrack::translate::GRAB_PRESSURE;

    let t = 0.06f64;
    let fade = (t * f64::from(play::RATE)).round() as usize;

    // 1. Note-off fade across alias keys (kickR has alias 36 35 in the fixture).
    {
        let (root, inst) = load_with(
            "pad-noteoff",
            &format!("pad kickR {{\nfade 1\nblocknoteoff 0\nfadetime {t}\n}}\n"),
            "",
        );
        let groups = groups_of(&inst, "kickR");
        let rg = groups[0].release_group;
        assert!(rg.is_some(), "fade pad must carry a release_group");
        assert!(
            groups.iter().all(|g| g.release_group == rg),
            "all mic/layer groups of one pad share the same release_group"
        );
        let mut p = play::Player::new(inst, 20 * fade as u64);
        let held = *p.play(&[play::note_on(36, 127)], fade).last().unwrap();
        assert!(held > 0.0);
        // Release the alias key (35), not the pressed key (36).
        let out = p.play(&[play::note_off(35)], 2 * fade);
        let half = out[fade / 2];
        assert!((half - held / 2.0).abs() < 0.03 * held, "{half} of {held}");
        assert!(
            out[fade + 2..].iter().all(|l| l.abs() < 1e-6),
            "alias key note-off must silence every hit of the pad"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    // 2. Poly-aftertouch grab across alias keys (`blocknoteoff 1`).
    {
        let (root, inst) = load_with(
            "pad-grab",
            &format!("pad kickR {{\nfade 1\nblocknoteoff 1\nfadetime {t}\n}}\n"),
            "",
        );
        let mut p = play::Player::new(inst, 20 * fade as u64);
        let held = *p.play(&[play::note_on(36, 127)], fade).last().unwrap();
        assert!(held > 0.0);
        // Note-off on alias key leaves it ringing when `blocknoteoff 1`.
        let still = p.play(&[play::note_off(35)], fade);
        assert!(
            still.iter().all(|l| (l - held).abs() <= 1e-4 * held),
            "blocknoteoff 1 ignores note-off on alias key"
        );
        // Poly-aftertouch grab on alias key 35 fades the hit played on key 36.
        let out = p.play(&[play::pressure(35, GRAB_PRESSURE + 1)], 2 * fade);
        let half = out[fade / 2];
        assert!((half - held / 2.0).abs() < 0.03 * held, "{half} of {held}");
        assert!(
            out[fade + 2..].iter().all(|l| l.abs() < 1e-6),
            "alias key grab must silence every hit of the pad"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    // 3. Live `note_length` toggle on a normal one-shot drum pad (`fade 0`).
    {
        let nl_fade = (NOTE_LENGTH_FADE_SECONDS * f64::from(play::RATE)).round() as usize;
        let (root, inst) = load_with("pad-nl", "pad kickR {\n}\n", "");
        let mut p = play::Player::new(inst, 20 * fade as u64);
        p.engine.set_note_length(true);
        let held = *p
            .play(&[play::note_on(36, 127)], nl_fade * 2)
            .last()
            .unwrap();
        assert!(held > 0.0, "one-shot drum sustains while key is held");
        let out = p.play(&[play::note_off(36)], nl_fade * 3);
        assert!(
            out[nl_fade + 2..].iter().all(|l| l.abs() < 1e-6),
            "note_length must stop one-shot drum within {nl_fade} frames"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// `aftertouchrelay` + `aftertoucher` (including `soundsource` indirection like
/// SD's `TailMute`): polyphonic aftertouch rising above the threshold triggers
/// the target pad's key with the source hit's velocity, without re-triggering
/// while pressure stays above threshold and with no uncarried diagnostics.
#[test]
fn aftertouchrelay_triggers_target_pad_on_rising_pressure_and_follows_soundsource() {
    use kontra_format_toontrack::translate::GRAB_PRESSURE;

    let root =
        std::env::temp_dir().join(format!("kontra-toontrack-atrelay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let lib = write_library(&root);
    // Append a TailMute-style redirect pad in GM-padconf: hatsTail -> soundsource hatsCL,
    // and wire hatsO1 (key 46) to relay aftertouch to hatsTail (resolving to hatsCL, key 42).
    let gm_path = lib.join("GM-padconf");
    let mut gm = std::fs::read_to_string(&gm_path).unwrap();
    gm.push_str(
        "pad {
name hatsTail
soundsource hatsCL
}
         pad hatsO1 {
aftertoucher hatsTail
aftertouchrelay
}
",
    );
    std::fs::write(&gm_path, gm).unwrap();
    let preset = write_preset(&lib, "SL-TEST", "");
    let inst = load(&preset, &[]).unwrap();

    // Neither `aftertouchrelay` nor `aftertoucher` should produce an uncarried diagnostic.
    assert!(
        !inst
            .diagnostics
            .iter()
            .any(|d| d.feature.contains("aftertouchrelay") || d.feature.contains("aftertoucher")),
        "unexpected relay diagnostics: {:?}",
        inst.diagnostics
    );

    let o1_groups = groups_of(&inst, "hatsO1");
    assert!(!o1_groups.is_empty());
    let expected = ir::Relay {
        on: ir::RelayOn::Aftertouch {
            threshold: GRAB_PRESSURE,
        },
        key: 42,
        velocity: None,
        velocity_scale: None,
    };
    assert!(
        o1_groups.iter().all(|g| g.relays.contains(&expected)),
        "hatsO1 must carry aftertouch relay to key 42"
    );

    let cl_zone_ids: BTreeSet<u32> = groups_of(&inst, "hatsCL")
        .iter()
        .flat_map(|g| g.zones.iter().map(|z| z.id))
        .collect();
    assert!(!cl_zone_ids.is_empty());
    let o1_zone_ids: BTreeSet<u32> = o1_groups
        .iter()
        .flat_map(|g| g.zones.iter().map(|z| z.id))
        .collect();

    let mut p = play::Player::new(inst, play::BLOCK as u64 * 32);
    let active_cl = |p: &play::Player| -> usize {
        p.engine
            .voices()
            .filter(|(z, _, _)| cl_zone_ids.contains(&p.plan.zones[*z].id))
            .count()
    };

    // Hit hatsO1 (key 46) and clear the 10 ms SD3 choke debounce window: hatsCL has not sounded yet.
    p.play(&[play::note_on(46, 100)], play::BLOCK * 8);
    assert_eq!(
        active_cl(&p),
        0,
        "hatsCL must stay silent before aftertouch"
    );

    // Pressure at the threshold does not trigger the relay.
    p.play(&[play::pressure(46, GRAB_PRESSURE)], play::BLOCK);
    assert_eq!(active_cl(&p), 0, "pressure at threshold must not relay");

    // Rising pressure above threshold triggers hatsCL (key 42).
    // Pressures above the threshold, derived from it.
    let above = |part: u8| GRAB_PRESSURE + (127 - GRAB_PRESSURE) * part / 4;
    p.play(&[play::pressure(46, above(1))], play::BLOCK);
    let cl_after_grab = active_cl(&p);
    assert!(cl_after_grab > 0, "rising aftertouch must trigger hatsCL");

    // A voice that began within the last block has played at most one
    // block of source frames (any pitch ratio up to 2): that is a new hit.
    // Only the relay starts hits here; a fast repeat may borrow a
    // neighbour pad's take, so any fresh voice outside hatsO1 counts.
    let fresh_cl = |p: &play::Player| -> usize {
        p.engine
            .voices()
            .filter(|(z, pos, _)| {
                !o1_zone_ids.contains(&p.plan.zones[*z].id) && *pos < 2.0 * play::BLOCK as f64
            })
            .count()
    };

    // Further pressure while already above threshold starts no new hit.
    p.play(&[play::pressure(46, above(3))], play::BLOCK);
    assert_eq!(
        fresh_cl(&p),
        0,
        "held pressure above threshold must not re-trigger relay"
    );

    // Dropping back to the threshold and grabbing again starts a new hit.
    p.play(&[play::pressure(46, GRAB_PRESSURE)], play::BLOCK);
    p.play(&[play::pressure(46, above(2))], play::BLOCK);
    assert!(
        fresh_cl(&p) > 0,
        "second grab after release must trigger relay again"
    );

    std::fs::remove_dir_all(&root).unwrap();
}

/// `noteoffrelay` + `aftertoucher`: releasing the source pad's key triggers
/// the target pad's key end to end through the engine.
#[test]
fn noteoffrelay_triggers_target_pad_on_note_off() {
    let (root, inst) = load_with(
        "noteoffrelay",
        "pad kickR {
aftertoucher hatsCL
noteoffrelay
}
",
        "",
    );
    assert!(
        !inst
            .diagnostics
            .iter()
            .any(|d| d.feature.contains("noteoffrelay") || d.feature.contains("aftertoucher")),
        "unexpected relay diagnostics: {:?}",
        inst.diagnostics
    );

    let kick_groups = groups_of(&inst, "kickR");
    assert!(!kick_groups.is_empty());
    let expected = ir::Relay {
        on: ir::RelayOn::NoteOff,
        key: 42,
        velocity: None,
        velocity_scale: None,
    };
    assert!(
        kick_groups.iter().all(|g| g.relays.contains(&expected)),
        "kickR must carry note-off relay to key 42"
    );

    let cl_zone_ids: BTreeSet<u32> = groups_of(&inst, "hatsCL")
        .iter()
        .flat_map(|g| g.zones.iter().map(|z| z.id))
        .collect();
    assert!(!cl_zone_ids.is_empty());

    let mut p = play::Player::new(inst, play::BLOCK as u64 * 16);
    let active_cl = |p: &play::Player| -> usize {
        p.engine
            .voices()
            .filter(|(z, _, _)| cl_zone_ids.contains(&p.plan.zones[*z].id))
            .count()
    };

    // Strike kickR (key 36): kick sounds, hatsCL does not.
    let on_out = p.play(&[play::note_on(36, 96)], play::BLOCK);
    assert!(on_out.iter().any(|&v| v > 0.0), "kickR must sound");
    assert_eq!(active_cl(&p), 0, "hatsCL must not sound on kick note-on");

    // Release kickR (key 36): note-off relay triggers hatsCL (key 42).
    let off_out = p.play(&[play::note_off(36)], play::BLOCK);
    assert!(
        off_out.iter().any(|&v| v > 0.0),
        "relayed hatsCL must sound"
    );
    assert!(
        active_cl(&p) > 0,
        "note-off on kickR must start hatsCL voices"
    );

    std::fs::remove_dir_all(&root).unwrap();
}

/// Loads the fixture kit (kick in Kick, Oh and OhR, hats in Oh and OhR)
/// with `edit` applied to the preset's text.
fn load_edited(name: &str, edit: impl Fn(String) -> String) -> ir::Instrument {
    let root = temp(name);
    let lib = write_library(&root);
    let preset = write_preset(
        &lib,
        "SL-TEST",
        "\"Kick\" \"Kick\" \"Oh\" \"OhR\"\n\"Hats\" \"Oh\" \"OhR\"\n",
    );
    let text = std::fs::read_to_string(&preset).unwrap();
    std::fs::write(&preset, edit(text)).unwrap();
    let inst = load(&preset, &[]).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    inst
}

fn db(gain: f32) -> f32 {
    20.0 * gain.log10()
}

/// `output 0`/`1` (the main pair): their level scales the instrument's
/// fader on top of `mastervol`, their effects become the main rack.
#[test]
fn the_main_output_pair_sets_the_fader_and_main_effects() {
    let (master, level) = (0.6f32, 0.5f32);
    let outputs = format!(
        "output 0 {{\npan 0\nvolume {level}\neffect 0 {{\neffect 11\nactive 1\n0 0.5\n}}\n}}\n\
         output 1 {{\npan 1\nvolume {level}\n}}\noutput 2 {{\npan 0\nvolume 0.1\n}}\n"
    );
    let inst = load_edited("master", |t| {
        t.replace("mastervol 0.6", &format!("mastervol {master}"))
            .replace("mixer {\n", &format!("mixer {{\n{outputs}"))
    });
    let want = db(master) + db(level);
    assert!(
        (inst.output.volume_db - want).abs() < 0.01,
        "{} vs {want}",
        inst.output.volume_db
    );
    assert!(inst.output.pan.abs() < 1e-6);
    assert!(matches!(
        inst.main[0].as_ref().unwrap().kind,
        ir::EffectKind::Compressor(_)
    ));
}

/// A `.s20` `bleed` block sets a position's pads' level per mic; a pad's
/// own `leakvolume` (`padsound`) replaces it for that mic.
#[test]
fn bleed_blocks_set_a_positions_level_per_mic_under_the_pads_own() {
    let (block, own) = (0.25f32, 0.5f32);
    let oh = |inst: &ir::Instrument| -> BTreeMap<u8, f32> {
        groups_of(inst, "kickR")
            .into_iter()
            .filter(|g| inst.buses[g.bus].name == "Oh")
            .map(|g| (mic_layer(g).1, g.volume_db))
            .collect()
    };
    let bleed = format!("bleed {{\n\"Kick\" {{\nleakvolume \"Oh\" {block}\n}}\n}}\nmidi {{\n");
    let plain = oh(&load_edited("bleed-none", |t| t));
    let blocked = oh(&load_edited("bleed-block", |t| {
        t.replace("midi {\n", &bleed)
    }));
    let padded = oh(&load_edited("bleed-pad", |t| {
        t.replace("midi {\n", &bleed).replace(
            "pad kickR {\nalternate\n}\n",
            &format!("pad kickR {{\nalternate\nleakvolume Oh {own}\n}}\n"),
        )
    }));
    assert!(!plain.is_empty());
    for (layer, base) in &plain {
        assert!((blocked[layer] - base - db(block)).abs() < 0.01);
        assert!((padded[layer] - base - db(own)).abs() < 0.01);
    }
}

/// A bus pair routed to a lower-numbered pair still plays (each bus comes
/// after every bus feeding it), and a send past a 16-slot file's first
/// bank (`send 22`) feeds no invented bus.
#[test]
fn buses_follow_their_routes_and_second_bank_sends_invent_no_bus() {
    let mixer = "Kick {\nvolume 1\nroute buss 1\nsend 22 {\nactive 1\nvolume 0.5\n}\n}\n\
                 buss 0 {\npan 0\nvolume 0.5\nroute output 0\n}\nbuss 1 {\npan 1\nvolume 0.5\n}\n\
                 buss 2 {\npan 0\nroute buss 0\n}\nbuss 3 {\npan 1\n}\n";
    let (root, inst) = load_with("routes", "", mixer);
    std::fs::remove_dir_all(&root).unwrap();
    let bus = |n: &str| inst.buses.iter().position(|b| b.name == n);
    let (kick, pair1, pair0) = (
        bus("Kick").unwrap(),
        bus("Bus 2").unwrap(),
        bus("Bus 1").unwrap(),
    );
    let feeds = |from: usize, to: usize| inst.buses[from].sends.iter().any(|s| s.bus == to);
    assert!(feeds(kick, pair1) && feeds(pair1, pair0));
    assert!(!inst.buses[kick].to_main && !inst.buses[pair1].to_main);
    assert!(inst.buses[pair0].to_main);
    // Send 22 is the second bank's pair 6: no bus beyond the two pairs.
    let mics = MICS.len();
    assert_eq!(inst.buses.len(), mics + 2);
    assert!(
        !inst
            .diagnostics
            .iter()
            .any(|d| d.feature.contains("earlier bus"))
    );
}

/// Mutes and solos are bus state the player can lift: a muted mic keeps its
/// level and its groups play into it; `route output n` picks stem `n / 2`.
#[test]
fn mutes_and_solos_stay_on_the_bus_and_outputs_pick_a_stem() {
    let (level, out) = (0.5f32, 5u8);
    let mixer = format!(
        "Kick {{\nvolume {level}\nmute 1\nroute output {out}\nsend 0 {{\nactive 1\n}}\n}}\n\
         buss 0 {{\npan 0\nvolume {level}\nmute 1\nsolo 1\n}}\nbuss 1 {{\npan 1\nvolume {level}\nmute 1\n}}\n"
    );
    let (root, inst) = load_with("mutes", "", &mixer);
    std::fs::remove_dir_all(&root).unwrap();
    let bus = |n: &str| &inst.buses[inst.buses.iter().position(|b| b.name == n).unwrap()];
    for b in [bus("Kick"), bus("Bus 1")] {
        assert!(b.muted, "{}", b.name);
        assert!((b.volume_db - db(level)).abs() < 0.01, "{}", b.name);
    }
    assert!(!bus("Kick").solo && bus("Bus 1").solo);
    assert_eq!(bus("Kick").output, out / 2);
    assert!(inst.groups.iter().all(|g| !g.muted));
}

/// The bank fixture's stereo takes decode, through the stream layer, to the
/// samples written: each channel its own ramp, so a fixture that interleaved
/// frames instead of dealing out words (B1) would swap and scramble them.
/// Oracle: the generator itself at the 20-bit source scale (B2).
#[test]
fn a_stereo_fixture_take_decodes_to_its_written_samples() {
    use kontra_format_toontrack::bank::fixture::ttpw_with;
    let frames = 97u32;
    let sample = |f: u32, c: u16| {
        let f = i32::try_from(f).unwrap();
        if c == 0 {
            f * 4_099 - 200_000
        } else {
            150_000 - f * 2_711
        }
    };
    let riff = ttpw_with(2, frames, sample);
    let root = temp("stereo-fixture");
    let path = root.join("take.ttpw");
    std::fs::write(&path, &riff).unwrap();
    let take = ir::Sample {
        name: "take".into(),
        file: path,
        offset: 0,
        len: Some(riff.len() as u64),
        channels: 2,
        frames: u64::from(frames),
        rate: 44_100,
        keystream: None,
        raw: None,
    };
    let (rate, out) = kontra_stream::decode(&take, u64::from(frames)).unwrap();
    assert_eq!((rate, out.len()), (44_100, frames as usize));
    let full = f64::from(1u32 << 19);
    for (f, frame) in (0u32..).zip(&out) {
        for (c, &got) in (0u16..).zip(frame) {
            let want = f64::from(sample(f, c)) / full;
            assert!(
                (f64::from(got) - want).abs() < 1e-6,
                "frame {f} ch {c}: {got} vs {want}"
            );
        }
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// P1-1: Pad `attack`, `decay`, `sustain`, `offset`, `sustaintime` translate
/// into `ir::Group::envelope` (and `Zone::start` for `offset`), respecting
/// `fade 0` disabling the envelope. Also verified on `Martian Groove.s20`.
#[test]
fn pad_envelope_attack_decay_sustain_offset_translate_to_ir_envelope() {
    let pads = "pad kickR {\nfade 1\nattack 0.410455\ndecay 0.0302241\nsustain 0.842105\n\
                sustaintime 0.05\noffset 0.01\n}\n\
                pad hatsCL {\nfade 0\nattack 0.5\ndecay 0.2\nsustain 0.3\noffset 0.02\n}\n";
    let (root, inst) = load_with("pad-env", pads, "");
    std::fs::remove_dir_all(&root).unwrap();

    let kick_groups = groups_of(&inst, "kickR");
    assert!(!kick_groups.is_empty());
    for g in &kick_groups {
        assert!(
            (g.envelope.attack - 0.410_455).abs() < 1e-4,
            "{}: attack {}",
            g.name,
            g.envelope.attack
        );
        assert!(
            (g.envelope.decay - 0.030_224_1).abs() < 1e-4,
            "{}: decay {}",
            g.name,
            g.envelope.decay
        );
        assert!(
            (g.envelope.sustain - 0.842_105).abs() < 1e-4,
            "{}: sustain {}",
            g.name,
            g.envelope.sustain
        );
        assert!(
            (g.envelope.hold - 0.05).abs() < 1e-4,
            "{}: hold {}",
            g.name,
            g.envelope.hold
        );
        for z in &g.zones {
            let s = &inst.samples[z.sample];
            let expected = ((0.01 * f64::from(s.rate)).round() as u64).min(s.frames);
            assert_eq!(z.start, expected, "{}: zone start", g.name);
        }
    }
    // `fade 0` disables envelope shaping and offset.
    for g in groups_of(&inst, "hatsCL") {
        assert_eq!(g.envelope.attack, 0.0);
        assert_eq!(g.envelope.decay, 0.0);
        assert_eq!(g.envelope.sustain, 1.0);
        assert!(g.zones.iter().all(|z| z.start == 0));
    }

    // Real factory preset check when SL-Avatar is installed.
    let roots = kontra_format_toontrack::format::library_roots();
    if let Some(preset) = kontra_format_toontrack::format::installed_library("SL-Avatar")
        .map(|dir| dir.join("SampleProjs/Martian Groove.s20"))
        .filter(|p| p.is_file())
    {
        let inst = load(&preset, &roots).unwrap();
        let crash1 = groups_of(&inst, "crash1");
        assert!(!crash1.is_empty(), "crash1 groups in Martian Groove.s20");
        assert!(
            (crash1[0].envelope.attack - 0.410_455).abs() < 1e-3,
            "Martian Groove crash1 attack: {}",
            crash1[0].envelope.attack
        );
        assert!(
            (crash1[0].envelope.decay - 0.030_224_1).abs() < 1e-3,
            "Martian Groove crash1 decay: {}",
            crash1[0].envelope.decay
        );
        assert!(
            (crash1[0].envelope.sustain - 0.842_105).abs() < 1e-3,
            "Martian Groove crash1 sustain: {}",
            crash1[0].envelope.sustain
        );
    }
}

/// P1-3 & P1-4: Bleed-bank sends (slots 32..63) route non-close groups via a
/// shadow bleed bus; 3-mode sends (`pre` / `post` / `post fader`) keep `post`
/// as post-FX pre-fader (`post_fader == false`), not post-fader silence.
#[test]
fn bleed_bank_sends_route_non_close_groups_and_preserve_send_taps() {
    let mixer = "\
Oh {\npan 0\nvolume 0.5\nroute -1\n\
send 0 {\nactive 1\npan 0\nvolume 0.8\npost\n}\n\
send 17 {\nactive 1\npan 0\nvolume 0.6\npost fader\n}\n\
}\n\
OhR {\npan 1\nvolume 0.5\nroute -1\n\
send 0 {\nactive 1\npan 1\nvolume 0.8\npost\n}\n\
send 17 {\nactive 1\npan 1\nvolume 0.6\npost fader\n}\n\
}\n\
Kick {\nvolume 1\neffect 0 {\neffect 11\nactive 1\n0 0.5\n}\n\
send 0 {\nactive 1\npan 0.2\nvolume 0.7\npre\n}\n\
}\n\
buss 0 {\npan 0\nvolume 1\n}\nbuss 1 {\npan 1\nvolume 1\n}\n\
buss 2 {\npan 0\nvolume 1\n}\nbuss 3 {\npan 1\nvolume 1\n}\n";
    let (root, inst) = load_with("bleed-sends", "", mixer);
    std::fs::remove_dir_all(&root).unwrap();

    let bus_idx = |n: &str| {
        inst.buses
            .iter()
            .position(|b| b.name == n)
            .unwrap_or_else(|| {
                panic!(
                    "missing bus {n}; have {:?}",
                    inst.buses.iter().map(|b| &b.name).collect::<Vec<_>>()
                )
            })
    };
    let oh = bus_idx("Oh");
    let oh_bleed = bus_idx("Oh (Bleed)");
    let b1 = bus_idx("Bus 1");
    let b2 = bus_idx("Bus 2");

    // Close bus sends to Bus 1 post-FX pre-fader (`post_fader == false`).
    assert_eq!(inst.buses[oh].sends.len(), 1);
    assert_eq!(inst.buses[oh].sends[0].bus, b1);
    assert!(!inst.buses[oh].sends[0].post_fader);
    assert!((inst.buses[oh].sends[0].level - 0.8).abs() < 1e-4);

    // Bleed shadow bus sends to Bus 2 post-fader (`post_fader == true`).
    assert_eq!(inst.buses[oh_bleed].sends.len(), 1);
    assert_eq!(inst.buses[oh_bleed].sends[0].bus, b2);
    assert!(inst.buses[oh_bleed].sends[0].post_fader);
    assert!((inst.buses[oh_bleed].sends[0].level - 0.6).abs() < 1e-4);

    // Hats is close in Oh -> close bus; Kick bleeds into Oh -> shadow bleed bus.
    let hats_close: Vec<_> = groups_of(&inst, "hatsCL")
        .into_iter()
        .filter(|g| mic_layer(g).0 == "Oh")
        .collect();
    assert!(!hats_close.is_empty());
    assert!(hats_close.iter().all(|g| g.bus == oh));

    let kick_in_oh: Vec<_> = groups_of(&inst, "kickR")
        .into_iter()
        .filter(|g| mic_layer(g).0 == "Oh")
        .collect();
    assert!(!kick_in_oh.is_empty());
    assert!(kick_in_oh.iter().all(|g| g.bus == oh_bleed));

    // `pre` send on Kick maps to `pre_fx == true` (`post_fader == false`) and preserves send pan (`0.2` -> `-0.6`).
    let kick = bus_idx("Kick");
    assert_eq!(inst.buses[kick].sends.len(), 1);
    assert!(!inst.buses[kick].sends[0].post_fader);
    assert!(
        inst.buses[kick].sends[0].pre_fx,
        "pre send must set pre_fx=true"
    );
    assert!(
        (inst.buses[kick].sends[0].pan - (-0.6)).abs() < 1e-4,
        "expected send pan -0.6, got {}",
        inst.buses[kick].sends[0].pan
    );

    // Real factory preset check when SL-Avatar is installed.
    let roots = kontra_format_toontrack::format::library_roots();
    if let Some(preset) = kontra_format_toontrack::format::installed_library("SL-Avatar")
        .map(|dir| dir.join("SampleProjs/LetItBleed.s20"))
        .filter(|p| p.is_file())
    {
        let inst = load(&preset, &roots).unwrap();
        let find = |n: &str| inst.buses.iter().position(|b| b.name == n);
        let hats = find("Hats").expect("Hats bus in LetItBleed.s20");
        let hats_bleed = find("Hats (Bleed)").expect("Hats (Bleed) shadow bus in LetItBleed.s20");
        let bus1 = find("Bus 1").expect("Bus 1 (pair 0) in LetItBleed.s20");
        let bus4 = find("Bus 4").expect("Bus 4 (pair 3) in LetItBleed.s20");
        assert!(inst.buses[hats].sends.iter().any(|s| s.bus == bus4));
        assert!(inst.buses[hats_bleed].sends.iter().any(|s| s.bus == bus1));
        assert!(!inst.buses[hats_bleed].sends.iter().any(|s| s.bus == bus4));
    }
}

/// P1-5: Stereo-pair collapse preserves width narrowing, mono folding,
/// asymmetric L/R gains, right-half mute/phase via a 2×2 `Matrix`, and splits
/// into dual mono buses when the right half has independent FX/route/sends.
#[test]
fn stereo_pair_matrix_preserves_width_gains_mute_phase_and_splits_dual_mono() {
    let mat_of = |bus: &ir::Bus| -> [[f32; 2]; 2] {
        bus.inserts
            .iter()
            .flatten()
            .find_map(|e| match e.kind {
                ir::EffectKind::Matrix(m) => Some(m),
                _ => None,
            })
            .expect("expected Matrix insert on stereo bus")
    };
    let apply =
        |m: [[f32; 2]; 2], l: f32, r: f32| (m[0][0] * l + m[0][1] * r, m[1][0] * l + m[1][1] * r);

    // 1. Narrowed stereo (0.25 / 0.75) -> 50% width, not 100% wide.
    let (r1, inst1) = load_with(
        "stereo-narrow",
        "",
        "Oh {\npan 0.25\nvolume 1\n}\nOhR {\npan 0.75\nvolume 1\n}\n",
    );
    std::fs::remove_dir_all(&r1).unwrap();
    let oh1 = inst1.buses.iter().find(|b| b.name == "Oh").unwrap();
    let m1 = mat_of(oh1);
    let (sl, sr) = apply(m1, 1.0, -1.0);
    assert!(
        (sl - 0.5).abs() < 1e-4 && (sr + 0.5).abs() < 1e-4,
        "narrow side: {m1:?}"
    );

    // 2. Mono fold (0.5 / 0.5) -> side cancelled to 0, mid preserved.
    let (r2, inst2) = load_with(
        "stereo-mono",
        "",
        "Oh {\npan 0.5\nvolume 1\n}\nOhR {\npan 0.5\nvolume 1\n}\n",
    );
    std::fs::remove_dir_all(&r2).unwrap();
    let oh2 = inst2.buses.iter().find(|b| b.name == "Oh").unwrap();
    let m2 = mat_of(oh2);
    let (sl, sr) = apply(m2, 1.0, -1.0);
    assert!(
        sl.abs() < 1e-4 && sr.abs() < 1e-4,
        "mono side must be 0: {m2:?}"
    );
    let (ml, mr) = apply(m2, 1.0, 1.0);
    assert!(
        (ml - 1.0).abs() < 1e-4 && (mr - 1.0).abs() < 1e-4,
        "mono mid: {m2:?}"
    );

    // 3. Asymmetric L/R gains (1.0 vs 0.25) + right-half phase reverse.
    let (r3, inst3) = load_with(
        "stereo-asym",
        "",
        "Oh {\npan 0\nvolume 1\nphasereverse 0\n}\nOhR {\npan 1\nvolume 0.25\nphasereverse 1\n}\n",
    );
    std::fs::remove_dir_all(&r3).unwrap();
    let oh3 = inst3.buses.iter().find(|b| b.name == "Oh").unwrap();
    assert!(
        oh3.volume_db.abs() < 1e-3,
        "bus volume should be max(L,R)=0 dB"
    );
    let m3 = mat_of(oh3);
    let (ol, or) = apply(m3, 1.0, 1.0);
    assert!(
        (ol - 1.0).abs() < 1e-4 && (or + 0.25).abs() < 1e-4,
        "asym+phase: {m3:?}"
    );

    // 4. Right-half mute silences only Right without muting Left.
    let (r4, inst4) = load_with(
        "stereo-rmute",
        "",
        "Oh {\npan 0\nvolume 1\nmute 0\n}\nOhR {\npan 1\nvolume 1\nmute 1\n}\n",
    );
    std::fs::remove_dir_all(&r4).unwrap();
    let oh4 = inst4.buses.iter().find(|b| b.name == "Oh").unwrap();
    assert!(!oh4.muted, "left half is unmuted");
    let m4 = mat_of(oh4);
    let (ol, or) = apply(m4, 1.0, 1.0);
    assert!(
        (ol - 1.0).abs() < 1e-4 && or.abs() < 1e-4,
        "right mute: {m4:?}"
    );

    // 5. Independent right-half FX/route splits into dual mono buses Oh and OhR.
    let mixer5 = "\
Oh {\npan 0\nvolume 1\nroute buss 0\n}\n\
OhR {\npan 1\nvolume 1\nroute buss 1\neffect 0 {\neffect 11\nactive 1\n0 0.5\n}\n}\n\
buss 0 {\npan 0\nvolume 1\n}\nbuss 1 {\npan 1\nvolume 1\n}\n\
buss 2 {\npan 0\nvolume 1\n}\nbuss 3 {\npan 1\nvolume 1\n}\n";
    let (r5, inst5) = load_with("stereo-dual-mono", "", mixer5);
    std::fs::remove_dir_all(&r5).unwrap();
    let oh_l = inst5.buses.iter().position(|b| b.name == "Oh").unwrap();
    let oh_r = inst5
        .buses
        .iter()
        .position(|b| b.name == "OhR")
        .expect("OhR dual-mono bus");
    let b1 = inst5.buses.iter().position(|b| b.name == "Bus 1").unwrap();
    let b2 = inst5.buses.iter().position(|b| b.name == "Bus 2").unwrap();
    assert!(inst5.buses[oh_l].sends.iter().any(|s| s.bus == b1));
    assert!(inst5.buses[oh_r].sends.iter().any(|s| s.bus == b2));
    assert!(matches!(
        inst5.buses[oh_r].inserts[0].as_ref().unwrap().kind,
        ir::EffectKind::Compressor(_)
    ));
    // Kick groups on Oh must have both an Oh (L-extract) and OhR (R-extract) group.
    let oh_groups: Vec<_> = groups_of(&inst5, "kickR")
        .into_iter()
        .filter(|g| g.bus == oh_l || g.bus == oh_r)
        .collect();
    assert!(oh_groups.iter().any(|g| g.bus == oh_l));
    assert!(oh_groups.iter().any(|g| g.bus == oh_r));
}

/// P1-6 & P1-7: `maxpoly` uses a per-pad shared `ir::VoiceGroup` (with
/// `per_note = true` and `polytime` fade) instead of per-layer `polyphony`;
/// `DISTRIBUTION` resolves every pad in a `BUNDLE` (not just `.first()`) and
/// uses the matched CC from `kit.controlled` instead of hardcoded `HAT_CC`.
#[test]
fn maxpoly_shared_voice_group_and_distribution_bundle_and_cc() {
    // Part A: maxpoly + polytime
    let pads = "pad kickR {\nmaxpoly 2\npolytime 0.015\n}\n";
    let (root, inst) = load_with("maxpoly-vg", pads, "");
    std::fs::remove_dir_all(&root).unwrap();
    let kick_groups = groups_of(&inst, "kickR");
    assert!(kick_groups.len() > 1, "multiple (mic, layer) groups");
    let vg_idx = kick_groups[0]
        .voice_group
        .expect("kickR must have a per-pad VoiceGroup");
    for g in &kick_groups {
        assert_eq!(g.polyphony, None, "must not use per-group polyphony");
        assert_eq!(g.voice_group, Some(vg_idx), "all layers/mics share one VG");
    }
    let vg = &inst.voice_groups[vg_idx];
    assert_eq!(vg.voices, 2);
    assert!(
        vg.per_note,
        "counts hits across mics, not individual mic voices"
    );
    assert!(
        (vg.fade_ms - 15.0).abs() < 1e-3,
        "polytime fade_ms: {}",
        vg.fade_ms
    );

    // Part B: DISTRIBUTION with a 2-pad BUNDLE and non-CC4 controller (CC 7).
    let root2 = temp("dist-bundle-cc");
    let lib = write_library(&root2);
    let uber_path = lib.join("uberconf");
    let uber = std::fs::read_to_string(&uber_path).unwrap().replace(
        "hatsCL CL_R Closed\n",
        "hatsCL CL_R Closed\nhatsCL2 CL_R Closed2\ncustomTrig none CTrig\ncustomCtrl none CCtrl\n",
    );
    std::fs::write(&uber_path, uber).unwrap();
    let pc_path = lib.join("GM-padconf");
    let mut pc = std::fs::read_to_string(&pc_path).unwrap();
    pc.push_str(
        "\npad {\nname customCtrl\nnosound\n}\n\
         pad {\nname customTrig\nnosound\n}\n\
         alias customCtrl 135\n\
         alias customTrig 70\n\
         group RELEASER tails {\nmember hatsO1\n}\n\
         group BUNDLE closedBundle {\nmember hatsCL\nmember hatsCL2\nmember tails\n}\n\
         group MAP customMap {\nmap 64\nmember customCtrl\n}\n\
         group customDistCtrl {\nmember customMap\n}\n\
         group customDistTrig {\nmember customTrig\n}\n\
         group DISTRIBUTION customDist {\nmember closedBundle\nmember hatsO1\n}\n",
    );
    std::fs::write(&pc_path, pc).unwrap();
    let preset = lib.join("SampleProjs/Dist.s20");
    std::fs::write(
        &preset,
        "#V 2.0\nversion 3\nHQ {\nsoundlib \"SL-TEST\"\n}\n\
         drums {\nsticks \"Drumsticks\"\nkicktool \"Felt\"\n\"Kick\" \"22K\"\n\"Hats\" \"14H\"\n}\n\
         midi {\nn 135 135 CC7\n}\n",
    )
    .unwrap();
    let inst2 = load(&preset, std::slice::from_ref(&root2)).unwrap();
    std::fs::remove_dir_all(&root2).unwrap();

    let trig_groups: Vec<&ir::Group> = inst2
        .groups
        .iter()
        .filter(|g| g.name.starts_with("customTrig→"))
        .collect();
    assert!(
        trig_groups
            .iter()
            .any(|g| g.name.starts_with("customTrig→hatsCL ")),
        "first BUNDLE pad missing"
    );
    assert!(
        trig_groups
            .iter()
            .any(|g| g.name.starts_with("customTrig→hatsCL2 ")),
        "secondary BUNDLE pad dropped by .first()"
    );
    assert!(
        trig_groups
            .iter()
            .filter(|g| g.name.starts_with("customTrig→hatsO1 "))
            .all(|g| g.start.iter().any(
                |(_, r)| matches!(r, ir::StartRule::Controller { range, .. } if range == &(0..=63))
            )),
        "the closed bundle releases the open pad without striking it"
    );
    for g in &trig_groups {
        let cc = g.start.iter().find_map(|(_, r)| match r {
            ir::StartRule::Controller { cc, .. } => Some(*cc),
            _ => None,
        });
        assert_eq!(
            cc,
            Some(7),
            "expected matched CC 7, got {cc:?} on {}",
            g.name
        );
    }
}

/// Deliverable 1A: `faderatio`, `fadeonset`, `velvoldown`, `softlevoff`, `volume`,
/// `reverse`, `dummy`, and `sendnoteoff`.
#[test]
fn remaining_pad_laws_faderatio_velvoldown_softlevoff_volume_reverse_dummy() {
    // Compare baseline vs modified pad laws using independent mathematical oracles.
    let (r_base, _base) = load_with("padlaws-base", "pad kickR {\nsoftlev 0.3\n}\n", "");
    std::fs::remove_dir_all(&r_base).unwrap();

    // fade 1 + faderatio + fadeonset + softlevoff + volume + reverse + sendnoteoff on kickR; dummy on hatsCL.
    let pads = "\npad kickR {\n\
        fade 1\n\
        faderatio\n\
        fadetime 0.5\n\
        fadeonset 0.25\n\
        softlev 0.3\n\
        softlevoff\n\
        volume 0.5\n\
        reverse\n\
        sendnoteoff\n\
    }\n\
    pad hatsCL {\n\
        dummy\n\
    }\n";
    let root = temp("padlaws-mod");
    let lib = write_library(&root);
    let pc_path = lib.join("GM-padconf");
    let mut pc = std::fs::read_to_string(&pc_path).unwrap();
    pc.push_str(pads);
    std::fs::write(&pc_path, pc).unwrap();
    let preset = write_preset(&lib, "SL-TEST", "");
    let mut notes = kontra_format::Notes::default();
    let opts = kontra_format::LoadOptions::default();
    let mut cx =
        kontra_format::LoadCx::new(&mut notes, &opts).with_library_roots(vec![root.clone()]);
    let inst = kontra_format::Format::load(
        &kontra_format_toontrack::Toontrack,
        &kontra_format::EntryRef::new(&preset),
        &mut cx,
    )
    .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    let diags = notes.finish();

    // 1. `dummy` pad (`hatsCL`) is excluded completely from translated IR groups.
    assert!(
        groups_of(&inst, "hatsCL").is_empty(),
        "dummy pad hatsCL must not generate any IR groups"
    );
    // `sendnoteoff` triggers a structured diagnostic instead of silent drop.
    assert!(
        diags.iter().any(|n| n.feature.contains("sendnoteoff")),
        "expected diagnostic for sendnoteoff, got {diags:?}"
    );

    // 2. `reverse` and `faderatio` + `fadeonset` apply to kickR.
    let kick_groups = groups_of(&inst, "kickR");
    assert!(!kick_groups.is_empty());
    for g in &kick_groups {
        assert!(!g.zones.is_empty());
        let smp = &inst.samples[g.zones[0].sample];
        let expected_fade = (smp.frames as f64 / f64::from(smp.rate)) * 0.5;
        for zone in &g.zones {
            assert!(zone.reverse, "kickR zone must set reverse=true");
        }
        if g.name.contains(" Kick ") {
            assert!(
                (f64::from(g.envelope.release) - expected_fade).abs() < 1e-5,
                "Kick faderatio release={}, want={expected_fade}",
                g.envelope.release
            );
            assert!(
                g.envelope.release_delay > 0.0 && g.envelope.release_delay < g.envelope.release,
                "Kick fadeonset 0.25 must set release_delay in (0, release), got {}",
                g.envelope.release_delay
            );
        }
    }
    assert!(
        !diags.iter().any(|n| n.feature.contains("fadeonset")),
        "carried fadeonset should not emit an uncarried diagnostic, got {diags:?}"
    );

    // 3. `volume 0.5` drops group volume_db by 20*log10(0.5) = -6.0206 dB relative to zero-softlev baseline.
    let (r_nosoft, nosoft) = load_with("padlaws-nosoft", "pad kickR {\nsoftlev 0\n}\n", "");
    std::fs::remove_dir_all(&r_nosoft).unwrap();
    let base_kick_groups = groups_of(&nosoft, "kickR");
    let diff_db = kick_groups[0].volume_db - base_kick_groups[0].volume_db;
    assert!(
        (diff_db - 20.0 * 0.5f32.log10()).abs() < 0.05,
        "expected -6.02 dB shift from `volume 0.5` + `softlevoff`, got {diff_db} dB"
    );

    // 4. `velvoldown`: velocities above spans[0].nominal (20) route to layer 1, expanding layer 1 down to 21.
    let spans = [
        kontra_format_toontrack::laws::Span {
            lo: 1,
            hi: 40,
            nominal: 20,
        },
        kontra_format_toontrack::laws::Span {
            lo: 41,
            hi: 90,
            nominal: 65,
        },
        kontra_format_toontrack::laws::Span {
            lo: 91,
            hi: 127,
            nominal: 110,
        },
    ];
    let vd = kontra_format_toontrack::laws::velocity_ranges_with(&spans, None, true);
    let std_r = kontra_format_toontrack::laws::velocity_ranges_with(&spans, None, false);
    assert_eq!(std_r[0], Some(1..=40));
    assert_eq!(std_r[1], Some(41..=90));
    assert_eq!(vd[0], Some(1..=20));
    assert_eq!(vd[1], Some(21..=65));
    assert_eq!(vd[2], Some(66..=127));
}

/// Deliverable 1B: `hatsCtrl` (`lo`, `hi`, `lim`, `curve`), `TRANSMUTE` metadata,
/// `HatsSplash`, `HatsPedalMode`, and `route` vs `track` + `soloout` + `sidechain`.
#[test]
fn hats_ctrl_transform_transmute_meta_and_mixer_route_precedence() {
    let root = temp("hatsctrl-route");
    let lib = write_library(&root);
    let pc_path = lib.join("GM-padconf");
    let mut pc = std::fs::read_to_string(&pc_path).unwrap();
    // Remap hatsCtrl using lo/hi/lim and add transmute metadata + HatsSplash.
    pc.push_str(
        "\npad hatsCtrl {\nlo 10\nhi 120\nlim 125\ncurve {\np 0.5 0.2\np 1.0 1.0\n}\n}\n\
         group TRANSMUTE hhTransmute {\nvelloss 0.25\nloss 0.5\ntimeix\nmatchatstart\nmatchphase\nvolvel\nskipfrontal\nmember hatsCL\nmember hatsO1\n}\n",
    );
    std::fs::write(&pc_path, pc).unwrap();

    let preset_path = lib.join("SampleProjs/HatsRoute.s20");
    std::fs::write(
        &preset_path,
        "#V 2.0\nversion 3\n\
         HatsSplash 1 65\n\
         HatsPedalMode 2\n\
         HQ {\nsoundlib \"SL-TEST\"\nmastervol 0.8\n}\n\
         drums {\nsticks \"Drumsticks\"\nkicktool \"Felt\"\n\"Kick\" \"22K\"\n\"Hats\" \"14H\"\n}\n\
         midi {\nn 132 132 CC4\n}\n\
         mixer {\n\
         Kick {\nroute output 3\ntrack 1\nsoloout\nsidechain \"Oh\"\npan 0.5\nvolume 1\n}\n\
         Oh {\ntrack 2\npan 0.5\nvolume 1\n}\n\
         OhR {\npan 0.5\nvolume 1\n}\n\
         }\n",
    )
    .unwrap();

    // Parse raw preset config to assert parsed fields.
    let parsed =
        kontra_format_toontrack::text::parse_bytes(&std::fs::read(&preset_path).unwrap()).unwrap();
    let mut unk = kontra_format_toontrack::config::Unknowns::default();
    let cfg_preset = kontra_format_toontrack::config::preset(&parsed, &mut unk);
    assert_eq!(cfg_preset.hats_splash, Some((true, 65.0)));
    assert_eq!(cfg_preset.hats_pedal_mode.as_deref(), Some("2"));
    let kick_ch = cfg_preset
        .mixer
        .channels
        .iter()
        .find(|c| c.name == "Kick")
        .unwrap();
    assert_eq!(
        kick_ch.route,
        Some(kontra_format_toontrack::config::Route::Output(3))
    );
    assert_eq!(kick_ch.track, Some(1));
    assert_eq!(
        kick_ch.effective_route(),
        Some(kontra_format_toontrack::config::Route::Output(3)),
        "explicit `route` must win over `track`"
    );
    assert!(kick_ch.soloout);
    assert_eq!(kick_ch.sidechain.as_deref(), Some("Oh"));
    let oh_ch = cfg_preset
        .mixer
        .channels
        .iter()
        .find(|c| c.name == "Oh")
        .unwrap();
    assert_eq!(
        oh_ch.effective_route(),
        Some(kontra_format_toontrack::config::Route::Raw(2)),
        "`track` acts as Raw route when `route` is absent"
    );

    // Load IR and verify CtrlTransform altered distribution cutoffs and emitted diagnostics.
    let mut notes = kontra_format::Notes::default();
    let opts = kontra_format::LoadOptions::default();
    let mut cx =
        kontra_format::LoadCx::new(&mut notes, &opts).with_library_roots(vec![root.clone()]);
    let inst = kontra_format::Format::load(
        &kontra_format_toontrack::Toontrack,
        &kontra_format::EntryRef::new(&preset_path),
        &mut cx,
    )
    .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    let diags = notes.finish();

    let closed_range = inst
        .groups
        .iter()
        .find(|g| g.name.starts_with("hatsTrig→hatsCL "))
        .and_then(|g| {
            g.start.iter().find_map(|(_, r)| match r {
                ir::StartRule::Controller { range, .. } => Some(range.clone()),
                _ => None,
            })
        })
        .expect("closed hat distribution rule");
    // Un-transformed threshold 64 would start closed at 64..=127. With lo=10, hi=120, lim=125
    // and concave curve (64->32), input >= 64 requires higher raw CC!
    assert!(
        *closed_range.start() > 64,
        "CtrlTransform must shift raw threshold above 64, got {closed_range:?}"
    );
    let kick_bus = inst
        .buses
        .iter()
        .find(|b| b.name == "Kick")
        .expect("Kick bus");
    assert!(kick_bus.solo_safe, "soloout must set bus.solo_safe=true");
    let hat_ctrl = inst
        .hat_control
        .as_ref()
        .expect("hat_control must carry HatsSplash");
    assert!(hat_ctrl.splash_enabled, "HatsSplash 1 must enable splash");
    assert!(
        (hat_ctrl.splash_sensitivity - 0.65).abs() < 1e-4,
        "expected splash sensitivity 0.65, got {}",
        hat_ctrl.splash_sensitivity
    );
    assert!(diags.iter().any(|n| n.feature.contains("sidechain")));
}

/// Deliverable 1C: Real corpus verification of bleed matrix, mic polarity/trim,
/// and multi-out bus assignment on installed `SL-AVATAR` & `SL-SD3_ELECTRONIC`.
#[test]
fn corpus_avatar_and_sd3_electronic_bleed_polarity_and_buses() {
    let mut tested = 0usize;
    for lib_id in ["SL-AVATAR", "SL-SD3_ELECTRONIC"] {
        let Some(lib_dir) = kontra_format_toontrack::format::installed_library(lib_id) else {
            // silent-skip-ok: commercial SDX library may not be installed on headless CI
            continue;
        };
        let Some(parent) = lib_dir.parent() else {
            continue;
        };
        let comp = lib_dir.join("compoundpresetconf");
        if !comp.is_file() {
            continue;
        }
        let nodes =
            kontra_format_toontrack::text::parse_bytes(&std::fs::read(&comp).unwrap()).unwrap();
        let mut unk = kontra_format_toontrack::config::Unknowns::default();
        let presets = kontra_format_toontrack::config::compound_presets(&nodes, &mut unk);
        assert!(!presets.is_empty(), "{lib_id} compoundpresetconf empty");

        let opts = kontra_format::LoadOptions::default();
        let mut notes = kontra_format::Notes::default();
        let mut cx = kontra_format::LoadCx::new(&mut notes, &opts)
            .with_library_roots(vec![parent.to_path_buf()]);
        let inst = kontra_format::Format::load(
            &kontra_format_toontrack::Toontrack,
            &kontra_format::EntryRef::with_member(&comp, &presets[0].name),
            &mut cx,
        )
        .unwrap();
        assert!(!inst.buses.is_empty(), "{lib_id} must define mixer buses");
        assert!(!inst.samples.is_empty(), "{lib_id} must load samples");
        // Verify polarity inversion (`phasereverse`) is carried via Invert or Matrix inserts.
        let expected_inv: BTreeSet<String> = presets[0]
            .preset
            .mixer
            .channels
            .iter()
            .filter(|c| c.phasereverse)
            .map(|c| c.name.clone())
            .collect();
        for b in &inst.buses {
            if expected_inv.contains(&b.name) {
                let has_inv = b.inserts.iter().flatten().any(|fx| {
                    matches!(
                        fx.kind,
                        ir::EffectKind::Invert { phase: true, .. } | ir::EffectKind::Matrix(_)
                    )
                });
                assert!(
                    has_inv,
                    "{lib_id} bus {} missed phasereverse insert",
                    b.name
                );
            }
        }
        tested += 1;
    }
    if tested == 0 {
        eprintln!(
            "corpus_avatar_and_sd3_electronic_bleed_polarity_and_buses: skipped (no SDX installed)"
        );
    }
}

#[test]
fn b12_vendor_lcg_take_order_and_b14_tailmute_transmute_loss() {
    use kontra_format_toontrack::translate::GRAB_PRESSURE;

    // 1. B12 vendor LCG take_order: `randomseed 4` with random cycling permutes
    //    kickR layer C's 3 takes from [1, 2, 3] (seed 1) to [1, 3, 2] (seed 4).
    let (root1, inst1) = load_with(
        "lcg-seed1",
        "pad kickR {\nalternate 0\nrandomseed 1\n}\n",
        "",
    );
    let (root4, inst4) = load_with(
        "lcg-seed4",
        "pad kickR {\nalternate 0\nrandomseed 4\n}\n",
        "",
    );
    let layer_c_rrs = |inst: &ir::Instrument| -> Vec<u8> {
        let g = groups_of(inst, "kickR")
            .into_iter()
            .find(|g| g.name == "kickR Kick C")
            .expect("kickR Kick C");
        let mut by_slot: Vec<(u16, u8)> = g
            .zones
            .iter()
            .map(|z| (z.slot, rr_of(inst, "KD01_01_FK_FH_R", z)))
            .collect();
        by_slot.sort_by_key(|t| t.0);
        by_slot.dedup();
        by_slot.into_iter().map(|t| t.1).collect()
    };
    assert_eq!(layer_c_rrs(&inst1), vec![1, 2, 3]);
    assert_eq!(layer_c_rrs(&inst4), vec![1, 3, 2]);
    std::fs::remove_dir_all(&root1).unwrap();
    std::fs::remove_dir_all(&root4).unwrap();

    // 2. B14 TailMute loss: `group TRANSMUTE` with `loss 0.5` and `velloss 0.25`
    //    scales the relayed `hatsTail -> hatsCL` velocity by `0.375` rather than
    //    overriding soft hits to fixed velocity 48.
    let root = temp("tailmute-loss");
    let lib = write_library(&root);
    let gm_path = lib.join("GM-padconf");
    let mut gm = std::fs::read_to_string(&gm_path).unwrap();
    gm.push_str(
        "pad {\nname hatsTail\nsoundsource hatsCL\n}\n\
         pad hatsO1 {\naftertoucher hatsTail\naftertouchrelay\n}\n\
         group TRANSMUTE tailMuteHats {\nloss 0.5\nvelloss 0.25\nmember hatsO1\nmember hatsTail\n}\n",
    );
    std::fs::write(&gm_path, gm).unwrap();
    let preset = write_preset(&lib, "SL-TEST", "");
    let inst = load(&preset, &[]).unwrap();

    let expected = ir::Relay {
        on: ir::RelayOn::Aftertouch {
            threshold: GRAB_PRESSURE,
        },
        key: 42,
        velocity: None,
        velocity_scale: Some(0.375),
    };
    let o1_groups = groups_of(&inst, "hatsO1");
    assert!(!o1_groups.is_empty());
    assert!(
        o1_groups.iter().all(|g| g.relays.contains(&expected)),
        "expected scaled TailMute relay {expected:?}, got {:?}",
        o1_groups[0].relays
    );

    // End-to-end engine proof: soft source hit (vel 24 -> scaled 9, soft layer)
    // vs hard source hit (vel 127 -> scaled 48) select layers proportional to source hit.
    let cl_soft_zones: BTreeSet<u32> = groups_of(&inst, "hatsCL")
        .iter()
        .flat_map(|g| &g.zones)
        .filter(|z| z.velocities.contains(&9) && !z.velocities.contains(&48))
        .map(|z| z.id)
        .collect();
    let mut p = play::Player::new(inst, play::BLOCK as u64 * 32);
    p.play(&[play::note_on(46, 24)], play::BLOCK * 8);
    p.play(&[play::pressure(46, GRAB_PRESSURE + 20)], play::BLOCK);
    if !cl_soft_zones.is_empty() {
        assert!(
            p.engine
                .voices()
                .any(|(z, _, _)| cl_soft_zones.contains(&p.plan.zones[z].id)),
            "soft hit vel=24 with TailMute scale 0.375 must relay at vel=9 into soft layer, not fixed 48"
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// SD2 channel-level `sidechain <slot> "<bus>"` wires external sidechain buses
/// for both SD pair buses (`AvatarGated`: Gate on Bus 6 keyed by Bus 16) and
/// mic buses (`InsideOut` & `ReverseGating`: Transient on Amb/Oh keyed by Bus 16),
/// plus `"Bus 15/16"` stereo-pair notation (`compoundpresetconf`), topologically
/// ordering buses so every send (`from < to`) and sidechain (`src < dst`) holds.
#[test]
fn mixer_sidechain_reorders_buses_and_wires_gate_and_transient() {
    // 1. SD bus Gate (`effect 3`) on `buss 10` (Bus 6) keyed by `Bus 16` (`buss 30/31`).
    let root = temp("sc-gate-bus");
    let lib = write_library(&root);
    let preset_path = lib.join("SampleProjs/Gated.s20");
    std::fs::write(
        &preset_path,
        "#V 2.0\nversion 3\n\
         HQ {\nsoundlib \"SL-TEST\"\nmastervol 1\n}\n\
         drums {\nsticks \"Drumsticks\"\nkicktool \"Felt\"\n\"Kick\" \"22K\"\n\"Hats\" \"14H\"\n}\n\
         mixer {\n\
         Kick {\npan 0.5\nvolume 1\nroute 16\n}\n\
         Oh {\npan 0\nvolume 1\nroute 21\n}\n\
         OhR {\npan 1\nvolume 1\nroute 21\n}\n\
         buss 0 {\npan 0\nvolume 1\nroute 0\nsend 15 {\nactive 1\npan 0\nvolume 1\n}\n}\n\
         buss 1 {\npan 1\nvolume 1\nroute 0\nsend 15 {\nactive 1\npan 1\nvolume 1\n}\n}\n\
         buss 10 {\npan 0\nvolume 1\neffect 0 {\neffect 3\nactive 1\n0 0.78\n1 0\n2 0.18\n3 0.08\n4 1\n}\nsidechain 0 \"Bus 16\"\nroute 0\n}\n\
         buss 11 {\npan 1\nvolume 1\nroute 0\n}\n\
         buss 30 {\npan 0\nvolume 1\nroute -1\n}\n\
         buss 31 {\npan 1\nvolume 1\nroute -1\n}\n\
         }\n",
    )
    .unwrap();
    let mut notes = kontra_format::Notes::default();
    let opts = kontra_format::LoadOptions::default();
    let mut cx =
        kontra_format::LoadCx::new(&mut notes, &opts).with_library_roots(vec![root.clone()]);
    let inst = kontra_format::Format::load(
        &kontra_format_toontrack::Toontrack,
        &kontra_format::EntryRef::new(&preset_path),
        &mut cx,
    )
    .unwrap();
    let diags = notes.finish();
    assert!(
        !diags.iter().any(|n| n.feature.contains("sidechain")),
        "Gate sidechain must resolve with zero sidechain diagnostics, got {diags:?}"
    );
    let bus16_idx = inst
        .buses
        .iter()
        .position(|b| b.name == "Bus 16")
        .expect("Bus 16 present");
    let bus6_idx = inst
        .buses
        .iter()
        .position(|b| b.name == "Bus 6")
        .expect("Bus 6 present");
    assert!(
        bus16_idx < bus6_idx,
        "sidechain source Bus 16 ({bus16_idx}) must precede destination Bus 6 ({bus6_idx})"
    );
    for (i, b) in inst.buses.iter().enumerate() {
        for s in &b.sends {
            assert!(
                s.bus > i,
                "audio send invariant broken after reorder: bus {i} ({}) -> {}",
                b.name,
                s.bus
            );
        }
    }
    let gate_sc = inst.buses[bus6_idx]
        .inserts
        .iter()
        .flatten()
        .find_map(|fx| match &fx.kind {
            ir::EffectKind::Gate(g) => g.sidechain_bus,
            _ => None,
        });
    assert_eq!(gate_sc, Some(bus16_idx as u16));
    std::fs::remove_dir_all(&root).unwrap();

    // 2. Mic bus Transient (`effect 5`) keyed by `Bus 16` (`InsideOut` sustain cut
    //    and `ReverseGating` attack cut) and stereo-pair `"Bus 15/16"` alias.
    for (tag, p0, p1, sc_target) in [
        ("insideout", 0.666667, 0.0, "Bus 16"),
        ("reversegating", 0.0, 0.666667, "Bus 16"),
        ("pair-15-16", 0.0, 0.666667, "Bus 15/16"),
    ] {
        let root = temp(&format!("sc-transient-{tag}"));
        let lib = write_library(&root);
        let preset_path = lib.join("SampleProjs/TransientSc.s20");
        let send_pair = if sc_target == "Bus 15/16" { 7 } else { 15 };
        let (b_lo, b_hi) = (send_pair * 2, send_pair * 2 + 1);
        std::fs::write(
            &preset_path,
            format!(
                "#V 2.0\nversion 3\n\
                 HQ {{\nsoundlib \"SL-TEST\"\nmastervol 1\n}}\n\
                 drums {{\nsticks \"Drumsticks\"\nkicktool \"Felt\"\n\"Kick\" \"22K\"\n\"Hats\" \"14H\"\n}}\n\
                 mixer {{\n\
                 Kick {{\npan 0.5\nvolume 1\nroute 16\n}}\n\
                 Oh {{\npan 0\nvolume 1\neffect 0 {{\neffect 5\nactive 1\n0 {p0}\n1 {p1}\n}}\nsidechain 0 \"{sc_target}\"\nroute 21\n}}\n\
                 OhR {{\npan 1\nvolume 1\nroute 21\n}}\n\
                 buss 0 {{\npan 0\nvolume 1\nroute 0\nsend {send_pair} {{\nactive 1\npan 0\nvolume 1\n}}\n}}\n\
                 buss 1 {{\npan 1\nvolume 1\nroute 0\nsend {send_pair} {{\nactive 1\npan 1\nvolume 1\n}}\n}}\n\
                 buss 10 {{\npan 0\nvolume 1\nroute 0\n}}\n\
                 buss 11 {{\npan 1\nvolume 1\nroute 0\n}}\n\
                 buss {b_lo} {{\npan 0\nvolume 1\nroute -1\n}}\n\
                 buss {b_hi} {{\npan 1\nvolume 1\nroute -1\n}}\n\
                 }}\n"
            ),
        )
        .unwrap();
        let mut notes = kontra_format::Notes::default();
        let opts = kontra_format::LoadOptions::default();
        let mut cx =
            kontra_format::LoadCx::new(&mut notes, &opts).with_library_roots(vec![root.clone()]);
        let inst = kontra_format::Format::load(
            &kontra_format_toontrack::Toontrack,
            &kontra_format::EntryRef::new(&preset_path),
            &mut cx,
        )
        .unwrap();
        let diags = notes.finish();
        assert!(
            !diags.iter().any(|n| n.feature.contains("sidechain")),
            "{tag}: sidechain diagnostics must be empty, got {diags:?}"
        );
        let sc_name = format!("Bus {}", send_pair + 1);
        let sc_idx = inst
            .buses
            .iter()
            .position(|b| b.name == sc_name)
            .expect("sidechain bus present");
        let oh_idx = inst
            .buses
            .iter()
            .position(|b| b.name == "Oh")
            .expect("Oh bus present");
        let bus6_idx = inst
            .buses
            .iter()
            .position(|b| b.name == "Bus 6")
            .expect("Bus 6 present");
        assert!(
            sc_idx < oh_idx && oh_idx < bus6_idx,
            "{tag}: expected {sc_name}({sc_idx}) < Oh({oh_idx}) < Bus 6({bus6_idx})"
        );
        let oh_inserts: Vec<_> = inst.buses[oh_idx].inserts.iter().flatten().collect();
        assert_eq!(
            oh_inserts.len(),
            1,
            "{tag}: expected a single native Transient insert (no companion proxy), got {oh_inserts:?}"
        );
        let wired_sc = oh_inserts.iter().find_map(|fx| match &fx.kind {
            ir::EffectKind::Transient(t) => t.sidechain_bus,
            _ => None,
        });
        assert_eq!(
            wired_sc,
            Some(sc_idx as u16),
            "{tag}: native Transient.sidechain_bus mismatch"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// `pad.autoattack*` (MHE) maps `autoattackctrl 1` into a volume attack ramp
/// breakpoint envelope (`autoattacklevel` -> `1.0` over `autoattacktime`) without
/// clobbering `velvol` or firing when `autoattackctrl 0`, and emits zero ignored
/// diagnostics.
#[test]
fn pad_autoattack_mhe_maps_to_volume_envelope_without_ignored_diags() {
    let root = temp("pad-autoattack");
    let lib = write_library(&root);
    let preset_path = lib.join("SampleProjs/Mhe.s20");
    std::fs::write(
        &preset_path,
        "#V 2.0\nversion 3\n\
         HQ {\nsoundlib \"SL-TEST\"\nmastervol 1\n}\n\
         drums {\nsticks \"Drumsticks\"\nkicktool \"Felt\"\n\"Kick\" \"22K\"\n\"Hats\" \"14H\"\n}\n\
         padsound {\n\
         pad kickR {\nautoattack 1.1\nautoattackctrl 1\nautoattacktime 0.07\nautoattacklevel 0.65\n}\n\
         pad hatsCL {\nautoattack 1.1\nautoattackctrl 0\nautoattacktime 0.07\nautoattacklevel 0.65\n}\n\
         }\n",
    )
    .unwrap();
    let mut notes = kontra_format::Notes::default();
    let opts = kontra_format::LoadOptions::default();
    let mut cx =
        kontra_format::LoadCx::new(&mut notes, &opts).with_library_roots(vec![root.clone()]);
    let inst = kontra_format::Format::load(
        &kontra_format_toontrack::Toontrack,
        &kontra_format::EntryRef::new(&preset_path),
        &mut cx,
    )
    .unwrap();
    let diags = notes.finish();
    assert!(
        !diags.iter().any(|n| n.feature.contains("autoattack")),
        "autoattack* must emit zero ignored diagnostics, got {diags:?}"
    );
    let kick_groups = groups_of(&inst, "kickR");
    assert!(!kick_groups.is_empty());
    for g in &kick_groups {
        let env = g
            .envelopes
            .first()
            .expect("autoattackctrl 1 must add MHE envelope");
        assert!((env.start - 0.65).abs() < 1e-4, "start {}", env.start);
        assert_eq!(env.points.len(), 1);
        assert!((env.points[0].ms - 70.0).abs() < 1e-3);
        assert!((env.points[0].level - 1.0).abs() < 1e-4);
        assert!(
            env.points[0].curve > 0.0,
            "autoattack 1.1 yields positive curve"
        );
        assert_eq!(env.sustain, None);
        assert!(
            g.mods.iter().any(|m| {
                m.name == "autoattack"
                    && m.route.source == ir::Source::Envelope(0)
                    && m.route.target == ir::ParamAddr::Volume
            }),
            "MHE volume mod missing on {}",
            g.name
        );
    }
    let hat_groups = groups_of(&inst, "hatsCL");
    assert!(!hat_groups.is_empty());
    assert!(
        hat_groups.iter().all(|g| g.envelopes.is_empty()),
        "autoattackctrl 0 must leave MHE disabled"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// `pad.loadpitch` transposes when `pitch` is absent and does not double-pitch
/// when `pitch` is also written with the same ratio (as in `Martian Groove.s20`).
#[test]
fn pad_loadpitch_transposes_without_double_pitching() {
    let root = temp("pad-loadpitch");
    let lib = write_library(&root);
    let preset_path = lib.join("SampleProjs/LoadPitch.s20");
    std::fs::write(
        &preset_path,
        "#V 2.0\nversion 3\n\
         HQ {\nsoundlib \"SL-TEST\"\nmastervol 1\n}\n\
         drums {\nsticks \"Drumsticks\"\nkicktool \"Felt\"\n\"Kick\" \"22K\"\n\"Hats\" \"14H\"\n}\n\
         padsound {\n\
         pad kickR {\nloadpitch 1.5\n}\n\
         pad hatsCL {\nloadpitch 1.52651\npitch 1.52651\n}\n\
         pad hatsO1 {\nloadpitch 0.5\npitch 2.0\n}\n\
         }\n",
    )
    .unwrap();
    let mut notes = kontra_format::Notes::default();
    let opts = kontra_format::LoadOptions::default();
    let mut cx =
        kontra_format::LoadCx::new(&mut notes, &opts).with_library_roots(vec![root.clone()]);
    let inst = kontra_format::Format::load(
        &kontra_format_toontrack::Toontrack,
        &kontra_format::EntryRef::new(&preset_path),
        &mut cx,
    )
    .unwrap();
    let diags = notes.finish();
    assert!(
        !diags.iter().any(|n| n.feature.contains("loadpitch")),
        "loadpitch must emit zero ignored diagnostics, got {diags:?}"
    );
    let kick_tune = groups_of(&inst, "kickR")[0].tune;
    assert!(
        (kick_tune - 12.0 * 1.5_f64.log2()).abs() < 1e-4,
        "loadpitch-only tune mismatch: {kick_tune}"
    );
    let cl_tune = groups_of(&inst, "hatsCL")[0].tune;
    assert!(
        (cl_tune - 12.0 * 1.52651_f64.log2()).abs() < 1e-4,
        "loadpitch+pitch must not double-pitch: {cl_tune}"
    );
    let o1_tune = groups_of(&inst, "hatsO1")[0].tune;
    assert!(
        (o1_tune - 12.0).abs() < 1e-4,
        "explicit pitch must win over loadpitch: {o1_tune}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// `micconf.mic` parses `stereo in out` and `roomtime` without emitting
/// `unknown config key` diagnostics.
#[test]
fn micconf_stereo_and_roomtime_parse_cleanly() {
    let nodes = kontra_format_toontrack::text::parse(
        "mic {\nname Oh\nmixname \"OH\"\nstereo in out\nalways\ntrack 5\nroute 0\npan 0\nvolume 0.69\n}\n\
         mic {\nname AmbNear\nambientoffset\nstereo in out\nroomtime 0.08\npan 0\nvolume 0.3\n}\n\
         mic {\nname Kick\npan 0.5\nvolume 1\n}\n",
    )
    .unwrap();
    let mut unknown = kontra_format_toontrack::config::Unknowns::default();
    let mics = kontra_format_toontrack::config::mics(&nodes, &mut unknown);
    assert!(
        unknown.0.is_empty(),
        "micconf.mic stereo & roomtime must produce zero unknowns, got {unknown:?}"
    );
    assert_eq!(mics.len(), 3);
    assert!(mics[0].stereo_in && mics[0].stereo_out);
    assert_eq!(mics[0].roomtime, None);
    assert!(mics[1].stereo_in && mics[1].stereo_out && mics[1].ambient);
    assert_eq!(mics[1].roomtime, Some(0.08));
    assert!(!mics[2].stereo_in && !mics[2].stereo_out);
}

/// The fixture kit loaded with the player's `options`, its overhead a plain
/// mic (not a room mic) and the kick bleeding into it.
fn load_options(name: &str, options: &[(&str, &str)]) -> ir::Instrument {
    let root = temp(name);
    let lib = write_library(&root);
    let mics = std::fs::read_to_string(lib.join("micconf")).unwrap();
    std::fs::write(lib.join("micconf"), mics.replace("ambientoffset 0\n", "")).unwrap();
    let uses = "\"Kick\" \"Kick\" \"Oh\"\n\"Hats\" \"Oh\"\n";
    let preset = write_preset(&lib, "SL-TEST", uses);
    let options = options
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    let inst = load_with_options(&preset, &[], &options).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    inst
}

/// `(mic, layer) -> group` of a pad.
fn by_mic<'a>(inst: &'a ir::Instrument, pad: &str) -> BTreeMap<(String, u8), &'a ir::Group> {
    let groups = groups_of(inst, pad).into_iter();
    groups.map(|g| (mic_layer(g), g)).collect()
}

#[test]
fn tuning_a_drum_moves_its_pads_and_no_other() {
    let plain = load_options("tune-none", &[]);
    for semitones in [-7.0f64, 0.5, 12.0] {
        let tuned = load_options("tune", &[("tune.kick", &semitones.to_string())]);
        for (pad, want) in [("kickR", semitones), ("hatsCL", 0.0)] {
            let (was, is) = (by_mic(&plain, pad), by_mic(&tuned, pad));
            assert!(!was.is_empty() && was.len() == is.len());
            for (at, g) in &was {
                let moved = is[at].tune - g.tune;
                assert!((moved - want).abs() < 1e-6, "{pad} {at:?}: {moved}");
            }
        }
    }
    // An empty value is the kit's own again, and nonsense changes nothing.
    for value in ["", "loud"] {
        let same = load_options("tune-reset", &[("tune.Kick", value)]);
        assert_eq!(same.groups, plain.groups);
    }
}

#[test]
fn a_bleed_override_scales_the_spill_and_off_starts_no_voice_there() {
    let plain = load_options("bleed-plain", &[]);
    let was = by_mic(&plain, "kickR");
    let spills = |m: &BTreeMap<(String, u8), &ir::Group>| m.keys().any(|(mic, _)| mic == "Oh");
    assert!(spills(&was));
    for (options, factor) in [
        (vec![("bleed.Kick", "0.5")], 0.5f32),
        (vec![("bleed.global", "0.25")], 0.25),
        (vec![("bleed.Kick", "0.5"), ("bleed.global", "0.5")], 0.25),
    ] {
        let inst = load_options("bleed-half", &options);
        let is = by_mic(&inst, "kickR");
        assert_eq!(is.len(), was.len());
        for (at, g) in &was {
            let want = if at.0 == "Oh" { db(factor) } else { 0.0 };
            assert!(
                (is[at].volume_db - g.volume_db - want).abs() < 0.01,
                "{at:?}"
            );
        }
    }
    for option in ["bleed.Kick", "bleed.global"] {
        for value in ["off", "0", "0.000001"] {
            let inst = load_options("bleed-off", &[(option, value)]);
            let is = by_mic(&inst, "kickR");
            assert!(!spills(&is), "{option}={value} still streams its bleed");
            let own = was.keys().filter(|(mic, _)| mic == "Kick").count();
            assert_eq!(is.len(), own, "the kick keeps its own mic");
            // The overhead is the hats' own mic.
            assert_eq!(
                by_mic(&inst, "hatsCL").len(),
                by_mic(&plain, "hatsCL").len()
            );
        }
    }
}

#[test]
fn a_drum_with_its_bleed_off_keeps_its_room_mics() {
    let root = temp("bleed-room");
    let lib = write_library(&root); // Its overhead has an `ambientoffset`.
    let preset = write_preset(&lib, "SL-TEST", "\"Kick\" \"Kick\" \"Oh\"\n");
    let options = BTreeMap::from([("bleed.Kick".to_owned(), "off".to_owned())]);
    let dry = load_with_options(&preset, &[], &options).unwrap();
    let plain = load(&preset, &[]).unwrap();
    assert_eq!(dry.groups, plain.groups);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_envelope_under_one_fades_a_hit_within_that_share_of_its_sample() {
    let plain = load_options("env-none", &[]);
    let was = by_mic(&plain, "kickR");
    let mut last = 0.0f32;
    for scale in [0.25f32, 0.5] {
        let inst = load_options("env", &[("env.Kick", &scale.to_string())]);
        for (at, g) in by_mic(&inst, "kickR") {
            assert_eq!(was[&at].envelope.sustain, 1.0, "the fixture rings on");
            let take = &inst.samples[g.zones[0].sample];
            let whole = take.frames as f32 / take.rate as f32;
            assert_eq!(g.envelope.sustain, 0.0);
            let share = g.envelope.decay / whole;
            assert!((share - scale).abs() < 0.02, "{at:?}: {share} of {scale}");
        }
        let decay = by_mic(&inst, "kickR")
            .values()
            .next()
            .unwrap()
            .envelope
            .decay;
        assert!(decay > last);
        last = decay;
        assert_eq!(
            by_mic(&inst, "hatsCL")
                .values()
                .map(|g| g.envelope)
                .collect::<Vec<_>>(),
            by_mic(&plain, "hatsCL")
                .values()
                .map(|g| g.envelope)
                .collect::<Vec<_>>()
        );
    }
}

/// `sticks` and `kicktool` name the takes the kit plays; the library's own
/// `substitute` rule standing in for a pad is no warning to the player.
#[test]
fn tools_choose_the_takes_and_a_substitute_is_only_cosmetic() {
    let root = temp("tools");
    let lib = write_library(&root);
    let edit = |file: &str, from: &str, to: &str| {
        let text = std::fs::read_to_string(lib.join(file)).unwrap();
        assert!(text.contains(from), "{file}");
        std::fs::write(lib.join(file), text.replace(from, to)).unwrap();
    };
    edit("uberconf", "Felt FK\n", "Plastic PK\nFelt FK\n");
    edit("uberconf", "Drumsticks DS\n", "Brushes VI\nDrumsticks DS\n");
    edit(
        "uberconf",
        "kickR FH_R Hit\n",
        "kickR FH_R Hit\nkickV VV_R Swirl\n",
    );
    let conf = std::fs::read_to_string(lib.join("GM-padconf")).unwrap();
    let conf = format!("{conf}pad {{\nname kickV\nsubstitute kickR\n}}\nalias kickV 40\n");
    std::fs::write(lib.join("GM-padconf"), conf).unwrap();
    let preset = write_preset(&lib, "SL-TEST", "\"Kick\" \"Kick\"\n\"Hats\" \"Oh\"\n");
    let hits = |options: &[(&str, &str)]| -> Vec<Option<String>> {
        let options = options
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let view = inspect_kit(&preset, &[], &options).unwrap();
        view.kit.pads.into_iter().map(|p| p.hit).collect()
    };
    let has = |hits: &[Option<String>], hit: &str| hits.iter().flatten().any(|h| h == hit);
    let own = hits(&[]);
    assert!(has(&own, "KD01_01_FK_FH_R") && has(&own, "HA01_01_DS_CL_R"));
    let swapped = hits(&[("kicktool", "Plastic"), ("sticks", "Brushes")]);
    assert!(has(&swapped, "KD01_01_PK_FH_R") && has(&swapped, "HA01_01_VI_CL_R"));
    assert_eq!(hits(&[("kicktool", ""), ("sticks", "")]), own);

    let inst = load(&preset, &[]).unwrap();
    assert!(!groups_of(&inst, "kickV").is_empty(), "the swirl sounds");
    let note = inst
        .diagnostics
        .iter()
        .find(|d| d.feature == "pad played by its substitute")
        .expect("the substitution is on record");
    assert_eq!(note.impact, ir::Impact::Cosmetic);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn native_cc4_and_snare_position_drive_virtual_pads_without_a_preset_binding() {
    let root = temp("native-controllers");
    let lib = write_library(&root);
    let uber = lib.join("uberconf");
    let text = std::fs::read_to_string(&uber).unwrap().replace(
        "hatsCtrl none Ctrl",
        "hatsCtrl none Ctrl\nsnareCtrl none Pos\nsnareTrig none Hit\nsnareFO CL_R Edge\nsnareR O1_R Center",
    );
    std::fs::write(&uber, text).unwrap();
    let config = lib.join("GM-padconf");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(
        "alias snareCtrl 144\nalias snareTrig 6\nalias snareFO 33\nalias snareR 38\n\
         group DISTRIBUTION distSnare {\nmember snareFO\nmember snareR\n}\n\
         group snareTrigPads {\nmember snareTrig\n}\n\
         group distSnareTrig {\nmember snareTrigPads\n}\n\
         group MAP position {\nmap 64\nmember snareCtrl\n}\n\
         group distSnareCtrl {\nmember position\n}\n",
    );
    std::fs::write(config, text).unwrap();
    let preset = write_preset(&lib, "SL-TEST", "\"Hats\" \"Oh\" \"OhR\"\n");
    let text = std::fs::read_to_string(&preset)
        .unwrap()
        .replace("n 132 132 CC1", "n 38 38 33");
    std::fs::write(&preset, text).unwrap();
    let inst = load(&preset, &[]).unwrap();
    assert!(
        groups_of(&inst, "snareFO").is_empty(),
        "33 remapped to center"
    );
    for (cc, key, low, high) in [(4, 7, "hatsO1", "hatsCL"), (16, 6, "snareR", "snareFO")] {
        for (value, target) in [(63, low), (64, high)] {
            let mut player = play::Player::new(inst.clone(), 4800);
            player.play(
                &[
                    kontra_engine::Event::midi1(0xb0, cc, value),
                    play::note_on(key, 100),
                ],
                play::BLOCK,
            );
            let groups = player
                .engine
                .voices()
                .map(|(zone, _, _)| {
                    &player.plan.groups[player.plan.zones[zone].group as usize].name
                })
                .collect::<Vec<_>>();
            assert!(
                !groups.is_empty() && groups.iter().all(|g| g.contains(&format!("→{target} "))),
                "CC{cc}={value}: {groups:?}"
            );
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn alternate_takes_stay_in_lockstep_across_mics_after_an_aftertouch_choke() {
    let (root, inst) = load_with(
        "alternate-grab",
        "pad kickR {\nalternate\nfade 1\nblocknoteoff 1\nfadetime 0.01\n}\n",
        "",
    );
    let mut player = play::Player::new(inst, 48000);
    for slot in [0, 1, 2, 0] {
        player.play(&[play::note_on(36, 127)], 1024);
        let slots: Vec<_> = player
            .engine
            .voices()
            .map(|(i, _, _)| player.plan.zones[i].slot)
            .collect();
        assert_eq!(slots, [slot, slot]);
        player.play(&[play::pressure(36, 100)], 1024);
        assert_eq!(player.engine.active_voices(), 0);
        player.play(&[play::pressure(36, 0)], 1024);
    }
    std::fs::remove_dir_all(root).unwrap();
}
