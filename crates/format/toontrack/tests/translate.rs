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

fn groups_of<'a>(inst: &'a ir::Instrument, pad: &str) -> Vec<&'a ir::Group> {
    inst.groups
        .iter()
        .filter(|g| g.name.split(' ').next() == Some(pad))
        .collect()
}

#[test]
fn every_pad_sounds_in_its_mics_with_layers_and_round_robins_from_soundstats() {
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
        let slots = layers.iter().map(|(_, r)| r.len()).max().unwrap();
        // Layers by mean intensity, softest first: the oracle for velocity order.
        let mut order: Vec<(f32, u8)> = layers
            .iter()
            .map(|(l, r)| (r.iter().sum::<f32>() / r.len() as f32, *l))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut shapes = Vec::new();
        for g in groups_of(&inst, pad) {
            assert_eq!(g.polyphony, Some(4));
            assert!(g.one_shot);
            assert_eq!(g.keytrack, 0.0);
            let keys: BTreeSet<u8> = g.zones.iter().flat_map(|z| z.keys.clone()).collect();
            assert_eq!(keys, notes, "{}", g.name);
            // layers × slots zones; every pad's notes form one key run here.
            assert_eq!(g.zones.len(), layers.len() * slots, "{}", g.name);
            // Velocity: ranges tile 1..=127, louder layer higher.
            let mut by_layer: BTreeMap<u8, (u8, u8)> = BTreeMap::new();
            for z in &g.zones {
                let name = &inst.samples[z.sample].name;
                let layer = name.as_bytes()[hit.len() + 1];
                let e = by_layer
                    .entry(layer)
                    .or_insert((*z.velocities.start(), *z.velocities.end()));
                assert_eq!(*e, (*z.velocities.start(), *z.velocities.end()));
            }
            let edges: Vec<(u8, u8)> = order.iter().map(|(_, l)| by_layer[l]).collect();
            assert_eq!(edges.first().unwrap().0, 1);
            assert_eq!(edges.last().unwrap().1, 127);
            for w in edges.windows(2) {
                assert_eq!(w[0].1 + 1, w[1].0);
            }
            // The (velocity, slot) → (layer, rr) shape every mic must share.
            let mut shape: Vec<(u8, u16, String)> = g
                .zones
                .iter()
                .map(|z| {
                    let n = &inst.samples[z.sample].name;
                    (
                        *z.velocities.start(),
                        z.slot,
                        n[hit.len() + 1..hit.len() + 3].to_owned(),
                    )
                })
                .collect();
            shape.sort();
            shapes.push((g.start.clone(), shape));
        }
        // Round robin per pad: every mic group has the same zones and rule.
        assert!(shapes.windows(2).all(|w| w[0] == w[1]), "{pad} mics differ");
        // Each layer cycles through all its own round robins.
        for (layer, rrs) in &layers {
            let used: BTreeSet<String> = shapes[0]
                .1
                .iter()
                .filter(|s| s.2.as_bytes()[0] == *layer)
                .map(|s| s.2.clone())
                .collect();
            assert_eq!(used.len(), rrs.len(), "{pad} layer {}", char::from(*layer));
        }
    }
    // `alternate` → in turn; the default → at random.
    let rule = |pad: &str| groups_of(&inst, pad)[0].start.last().cloned();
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
    assert_eq!(groups_of(&inst, "kickR")[0].voice_group, None);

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
fn a_nobleed_channel_gets_no_bleed_and_leakvol_scales_it() {
    let root = temp("bleed");
    let lib = write_library(&root);
    // Kick sounds in Oh, the hats' close mic: bleed.
    let preset = write_preset(
        &lib,
        "SL-TEST",
        "\"Kick\" \"Kick\" \"Oh\"\n\"Hats\" \"Oh\"\n",
    );
    let text = std::fs::read_to_string(&preset).unwrap();
    std::fs::write(
        &preset,
        text.replace("Oh {\npan 0", "Oh {\nleakvol 0.5\npan 0"),
    )
    .unwrap();
    let inst = load(&preset, &[]).unwrap();
    let oh = groups_of(&inst, "kickR")
        .into_iter()
        .find(|g| inst.buses[g.bus].name == "Oh")
        .unwrap();
    assert!((oh.volume_db + 6.02).abs() < 0.01, "{}", oh.volume_db);
    std::fs::write(
        &preset,
        text.replace("Oh {\npan 0", "Oh {\nnobleed 1\npan 0"),
    )
    .unwrap();
    let inst = load(&preset, &[]).unwrap();
    assert!(
        groups_of(&inst, "kickR")
            .iter()
            .all(|g| inst.buses[g.bus].name != "Oh")
    );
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
    assert_eq!(kick.len(), 1);
    let files: BTreeSet<&std::path::Path> = kick[0]
        .zones
        .iter()
        .map(|z| inst.samples[z.sample].file.as_path())
        .collect();
    assert_eq!(
        files,
        BTreeSet::from([lib.join("Sounds/soundb1.obw").as_path()])
    );
    std::fs::remove_dir_all(&root).unwrap();
}
