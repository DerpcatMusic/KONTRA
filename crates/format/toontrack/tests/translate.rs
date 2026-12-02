//! The translator on a synthetic library written by the test: a kick and a
//! hi-hat in two mics, layers and round robins of known shape. Expectations
//! are derived from the fixture's own inputs (layer and round-robin counts,
//! intensities, aliases), never from the translator's code paths.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kontra_format_toontrack::bank::fixture::{TakeBytes, bank, ttpw};
use kontra_format_toontrack::format::load;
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
        "mic {\nname Kick\nvolume 1\npan 0.5\n}\nmic {\nname Oh\n}\nmic {\nname OhR\n}\n",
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
                assert_eq!(g.polyphony, Some(4));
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
    assert_eq!(
        inst.voice_groups[cl].exclusive,
        inst.voice_groups[o1].exclusive
    );
    assert!(inst.voice_groups[cl].exclusive.is_some());
    assert!(
        groups_of(&inst, "kickR")
            .iter()
            .all(|g| g.voice_group.is_none())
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
    for t in [0.05f32, 0.2, 0.35, 0.8] {
        let (root, inst) = load_with(
            "fade",
            &format!("pad kickR {{\nfade 1\nfadetime {t}\nfadexambient 0.5\n}}\n"),
            "",
        );
        for g in groups_of(&inst, "kickR") {
            assert!(!g.one_shot, "{}", g.name);
            assert_eq!(g.envelope.release_shape, 0.0);
            assert_eq!(g.envelope.sustain, 1.0);
            assert!((g.envelope.release - t).abs() < 1e-6, "{}", g.name);
        }
        std::fs::remove_dir_all(&root).unwrap();
        let (root, inst) = load_with(
            "fadestart",
            &format!("pad kickR {{\nfade 1\nfadestart 1\nfadetime {t}\n}}\n"),
            "",
        );
        for g in groups_of(&inst, "kickR") {
            assert!(g.envelope.one_shot && g.envelope.sustain == 0.0);
            assert!((g.envelope.decay - t).abs() < 1e-6);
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

/// One installed SDX library, when present: every kit of it loads, and per
/// (pad, mic) the layer groups' velocity ranges are disjoint, every mic of a
/// layer has the same takes in the same slots. Skipped when none is found
/// (`KONTRA_TOONTRACK_PATH` or the default roots; `KONTRA_TOONTRACK_REQUIRE`
/// fails instead).
#[test]
fn an_installed_library_keeps_the_layer_and_lockstep_laws() {
    let roots = kontra_format_toontrack::format::library_roots();
    let preset = roots.iter().find_map(|r| {
        let walk = |d: &Path| -> Vec<PathBuf> {
            std::fs::read_dir(d)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .collect()
        };
        let mut dirs = vec![r.clone()];
        for _ in 0..3 {
            let mut next = Vec::new();
            for d in &dirs {
                let projs = d.join("SampleProjs");
                if let Some(p) = walk(&projs)
                    .into_iter()
                    .find(|p| p.extension().is_some_and(|e| e == "s20"))
                {
                    return Some(p);
                }
                next.extend(walk(d).into_iter().filter(|p| p.is_dir()));
            }
            dirs = next;
        }
        None
    });
    let Some(preset) = preset else {
        // `KONTRA_TOONTRACK_REQUIRE=1` makes a missing library a failure.
        assert!(
            std::env::var_os("KONTRA_TOONTRACK_REQUIRE").is_none(),
            "no installed Toontrack library under {roots:?}"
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
}

/// `blocknoteoff 1` (B14, G1, the cymbal grab): a note-off leaves the hit
/// ringing, pressure at the grab threshold too; pressure above it fades
/// the hit linearly to silence at `fadetime`.
#[test]
fn a_grab_fades_a_blocknoteoff_pad_to_silence_at_fadetime() {
    use kontra_format_toontrack::translate::GRAB_PRESSURE;
    for t in [0.05f64, 0.2] {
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
            rings(&p.play(&[play::pressure(key, GRAB_PRESSURE)], 2 * fade)),
            "pressure at the threshold"
        );
        let out = p.play(&[play::pressure(key, GRAB_PRESSURE + 1)], 2 * fade);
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
         buss 0 {{\npan 0\nvolume {level}\nmute 1\nsolo 1\n}}\nbuss 1 {{\npan 1\nvolume {level}\n}}\n"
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
