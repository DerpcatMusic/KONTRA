//! Native declarations are compiled at load, including folder and bundle paths.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use kontra_format_native::{self as native, BuilderSpec, InstrumentSpec};
use kontra_ir::{CrossfadeControl, CrossfadeLaw};
use std::path::Path;

const PATCH: &str = r#"
local K = require("@kontra/v1")
local bank = K.zones { section = { "violas", "violins" } }
local trims = {}
for _, mic in ipairs(bank:distinct("mic")) do
    table.insert(trims, K.bind {
        target = bank:where { mic = mic },
        property = "gainDb",
        value = mic == "room" and -6 or -2,
    })
end
return K.instrument {
    id = "strings", source = bank, bindings = trims,
    dynamics = K.blend { input = K.cc(1), layers = { "p", "mf", "f" } },
}
"#;

fn project() -> InstrumentSpec {
    let mut spec: InstrumentSpec = toml::from_str(
        r#"
version = 3
[[groups]]
name = "main"
[[groups.zones]]
sample = "unselected.wav"
tags = { section = "brass" }
[[groups.zones]]
sample = "tone.wav"
volume_db = -1
tags = { section = "violas", mic = "room", layer = "p" }
[[groups.zones]]
sample = "tone.wav"
tags = { section = "violas", mic = "room", layer = "mf" }
[[groups.zones]]
sample = "tone.wav"
tags = { section = "violas", mic = "room", layer = "f" }
"#,
    )
    .unwrap();
    spec.builder = Some(BuilderSpec::Source(PATCH.to_owned()));
    spec
}

#[test]
fn builder_preserves_a_separate_performance_script_through_packing() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("controls.kontra.d");
    std::fs::create_dir_all(&dir).unwrap();
    super::native::write_wav(&dir.join("tone.wav"), 4800);
    let mut spec = project();
    let source = include_str!("../../../../../assets/scripts/velocity.luau");
    let mut script: native::schema::ScriptSpec = toml::from_str("name = 'Velocity'").unwrap();
    script.source = source.into();
    spec.scripts.push(script);
    native::write_folder(&dir, &spec, None, None).unwrap();
    let folder = native::read_folder(&dir).unwrap();
    assert_eq!(folder.instrument.scripts[0].source, source);
    let packed = dir.with_extension("packed");
    native::pack_folder_to_bundle(&dir, &packed).unwrap();
    let result = native::load(&packed).unwrap();
    assert_eq!(result.groups[0].zones.len(), 3);
    assert_eq!(result.scripts.len(), 1);
    assert_eq!(result.scripts[0].source, source);
    let mut linked = folder.spec;
    linked.builder = Some(BuilderSpec::Entry("instrument.luau".into()));
    linked.scripts[0].source.clear();
    native::pack_bundle(&packed, &linked, None, &dir).unwrap();
    let flat = native::decode_bytes(&std::fs::read(&packed).unwrap()).unwrap();
    assert_eq!(flat.scripts[0].source, source);
    assert!(flat.scripts[0].source_path.is_none());
    linked.scripts[0].source_path = Some("missing.luau".into());
    let error = native::pack_bundle(&packed, &linked, None, &dir)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Velocity") && error.contains("missing.luau"),
        "{error}"
    );
    spec.scripts[0].dialect = native::schema::DialectSpec::Ksp;
    assert!(native::to_ir(&spec, &dir).is_err());
}

#[test]
fn declarations_lower_once_and_pack_without_author_source() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("builder.kontra.d");
    std::fs::create_dir_all(&dir).unwrap();
    super::native::write_wav(&dir.join("tone.wav"), 4800);
    let project = project();
    native::write_folder(&dir, &project, None, None).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("instrument.luau")).unwrap(),
        PATCH
    );
    let report = native::lint_folder(&dir).unwrap();
    assert!(report.is_ok(), "{report:?}");
    let loaded = native::read_folder(&dir).unwrap();
    assert_eq!(loaded.spec, project);
    let mut with_author = project.clone();
    with_author.metadata = Some(native::InstrumentMetadataSpec {
        author: Some("Performer".into()),
        ..Default::default()
    });
    assert_eq!(native::to_ir(&with_author, &dir).unwrap().name, "strings");
    assert!(loaded.instrument.scripts.is_empty());
    assert_eq!(loaded.instrument.samples.len(), 1);
    let zones = &loaded.instrument.groups[0].zones;
    assert_eq!(zones.len(), 3);
    assert_eq!(zones[0].id, 1);
    assert_eq!(zones[0].volume_db, -7.0);
    let fade = &zones[1].crossfades[0];
    assert_eq!(fade.law, CrossfadeLaw::EqualPower);
    assert_eq!(fade.control, CrossfadeControl::Cc(1));
    assert_eq!(fade.fade_in, Some((0, 64)));
    assert_eq!(fade.fade_out, Some((64, 127)));

    let mut linked = project.clone();
    linked.builder = Some(BuilderSpec::Entry("instrument.luau".into()));
    let direct = dir.with_extension("direct");
    native::pack_bundle(&direct, &linked, None, &dir).unwrap();
    assert_eq!(native::load(&direct).unwrap().groups[0].zones, *zones);
    let file = dir.with_extension("packed");
    native::pack_folder_to_bundle(&dir, &file).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    let flat = native::decode_bytes(&bytes).unwrap();
    assert_eq!(flat.version, 2);
    assert!(flat.builder.is_none());
    assert!(!bytes.windows(10).any(|w| w == b"@kontra/v1"));
    assert_eq!(native::load(&file).unwrap().groups[0].zones, *zones);
}

#[test]
fn linked_builder_is_copied_and_size_checked_before_utf8_decoding() {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("linked-builder");
    let out = base.join("out.kontra.d");
    std::fs::create_dir_all(&base).unwrap();
    let mut spec = project();
    spec.groups.clear();
    spec.builder = Some(BuilderSpec::Entry("instrument.luau".to_owned()));
    std::fs::write(base.join("instrument.luau"), PATCH).unwrap();
    native::write_folder(&out, &spec, None, Some(&base)).unwrap();
    assert_eq!(
        std::fs::read_to_string(out.join("instrument.luau")).unwrap(),
        PATCH
    );
    std::fs::write(out.join("instrument.luau"), " ".repeat(256 * 1024) + "é").unwrap();
    assert!(
        matches!(native::read_folder(&out), Err(native::Error::Builder(msg)) if msg.contains("256 KiB"))
    );
}

#[test]
fn one_rule_tracks_a_growing_collection() {
    let mut spec = project();
    let mut zone = spec.groups[0].zones[1].clone();
    spec.groups[0].zones.truncate(1);
    spec.builder = Some(BuilderSpec::Source(
        PATCH.replace("\"p\", \"mf\", \"f\"", "\"pp\", \"mp\", \"mf\", \"ff\""),
    ));
    for key in 48..=73 {
        zone.root = key;
        zone.keys = [key, key];
        for role in ["soft", "hard", "rebow", "short", "long"] {
            zone.tags.insert("role".into(), role.into());
            for layer in ["pp", "mp", "mf", "ff"] {
                zone.tags.insert("layer".into(), layer.into());
                for take in 1..=5 {
                    zone.tags.insert("take".into(), take.to_string());
                    for mic in ["close", "room"] {
                        zone.tags.insert("mic".into(), mic.into());
                        spec.groups[0].zones.push(zone.clone());
                    }
                }
            }
        }
        if key >= 72 {
            let ir = native::to_ir(&spec, Path::new(".")).unwrap();
            let zones = &ir.groups[0].zones;
            assert_eq!(zones.len(), if key == 72 { 5000 } else { 5200 });
            for [close, room] in zones.as_chunks::<2>().0 {
                assert_eq!(close.volume_db, -3.0);
                assert_eq!(room.volume_db, -7.0);
            }
        }
    }
    spec.groups[0].zones.pop();
    assert!(
        native::to_ir(&spec, Path::new("."))
            .unwrap_err()
            .to_string()
            .contains("incomplete blend")
    );
}

#[test]
fn morph_and_dynamics_share_the_existing_zone_crossfades() {
    let mut spec = project();
    let zones = &mut spec.groups[0].zones;
    for i in 1..=3 {
        zones[i].tags.insert("color".into(), "normal".into());
        let mut glass = zones[i].clone();
        glass.tags.insert("color".into(), "glass".into());
        zones.push(glass);
    }
    let source = PATCH.replace("dynamics =", r#"morph = K.morph { tag = "color", input = K.cc(74), stops = { "normal","glass" }, law = "linear" }, dynamics ="#);
    spec.builder = Some(BuilderSpec::Source(source.clone()));
    let ir = native::to_ir(&spec, Path::new(".")).unwrap();
    let fades = &ir.groups[0].zones[4].crossfades;
    assert_eq!(fades.len(), 2);
    assert_eq!(fades[1].control, CrossfadeControl::Cc(74));
    assert_eq!(fades[1].law, CrossfadeLaw::Linear);
    assert_eq!(fades[1].fade_in, Some((0, 127)));
    spec.builder = Some(BuilderSpec::Source(source.replace("cc(74)", "cc(1)")));
    assert!(
        native::to_ir(&spec, Path::new("."))
            .unwrap_err()
            .to_string()
            .contains("duplicate CC1")
    );
}

#[test]
fn independent_groups_and_takes_cannot_mask_missing_or_duplicate_layers() {
    let mut spec = project();
    let mut other = spec.groups[0].clone();
    other.zones = spec.groups[0].zones.split_off(3);
    spec.groups.push(other);
    assert!(
        native::to_ir(&spec, Path::new("."))
            .unwrap_err()
            .to_string()
            .contains("incomplete blend")
    );
    let mut spec = project();
    let duplicate = spec.groups[0].zones[1].clone();
    spec.groups[0].zones.push(duplicate);
    assert!(
        native::to_ir(&spec, Path::new("."))
            .unwrap_err()
            .to_string()
            .contains("duplicate blend corner")
    );
}

#[test]
fn invalid_rules_fail_before_sample_resolution() {
    for (src, expected) in [
        ("while true do end".to_owned(), "execution budget"),
        ("return require('os')".to_owned(), "only @kontra/v1"),
        ("return io.open('unused')".to_owned(), "nil"),
        ("return {}".to_owned(), "return K.instrument"),
        (
            PATCH.replace(
                "bindings = trims",
                "bindings = {trims[1], [3] = trims[1], [6] = trims[1]}",
            ),
            "sparse list",
        ),
        (PATCH.replace("K.cc(1)", "K.cc(120)"), "CC 0..119"),
        (PATCH.replace("violas", "cellos"), "matched nothing"),
        (
            PATCH.replace("dynamics =", "unknown ="),
            "unsupported field",
        ),
        (
            PATCH.replace("bindings = trims", "bindings = {trims[1], trims[1]}"),
            "duplicate gainDb",
        ),
        (
            PATCH.replace("\"mf\", \"f\"", "\"mf\", \"f\", \"ff\""),
            "missing layer stop",
        ),
    ] {
        let mut spec = project();
        spec.builder = Some(BuilderSpec::Source(src));
        let err = native::to_ir(&spec, Path::new("."))
            .unwrap_err()
            .to_string();
        assert!(err.contains(expected), "{expected}: {err}");
    }
    let mut legacy = project();
    legacy.version = 2;
    assert!(
        native::to_ir(&legacy, Path::new("."))
            .unwrap_err()
            .to_string()
            .contains("version = 3")
    );
}
