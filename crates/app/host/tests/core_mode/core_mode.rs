//! Core-mode (zero-DRM, `--no-default-features`) end-to-end verification for
//! `kontra-host`, `kontra-face`, `kontra-library`, and `kontra-ui-pictures`.
//!
//! Runs in BOTH `--no-default-features` and default (`compat`) builds:
//! - Proves `Rack::create_empty_instrument` + loading `.kontra` v2, `.sfz`, and
//!   `.dspreset` (DecentSampler) instruments + triggering MIDI notes renders
//!   non-silent finite stereo audio with zero compat features.
//! - Under `--no-default-features` (`not(feature = "compat")`), proves
//!   attempting to load `.nki` or `.ufs` returns a clean
//!   `Error::Format(FormatError::Unsupported { .. })` without panicking or
//!   installing a stub part.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::support::{TempDir, new_offline_rack, pump, render_stereo_note, write_sine_wav};
#[cfg(not(feature = "compat"))]
use kontra_format::FormatError;
#[cfg(not(feature = "compat"))]
use kontra_host::Error;
#[cfg(not(feature = "compat"))]
use kontra_host::rack::Rack;

fn peak_stereo(frames: &[[f32; 2]]) -> f32 {
    let mut peak = 0.0f32;
    for &[l, r] in frames {
        assert!(
            l.is_finite() && r.is_finite(),
            "non-finite sample: [{l}, {r}]"
        );
        peak = peak.max(l.abs()).max(r.abs());
    }
    peak
}

#[test]
fn create_empty_instrument_and_render_in_core_mode() {
    let (mut rack, mut audio) = new_offline_rack();
    rack.create_empty_instrument(0, "Blank Core Synth")
        .expect("create_empty_instrument succeeds in core mode");
    pump(&mut rack, &mut audio, 4);

    let part = rack.parts()[0]
        .as_ref()
        .expect("empty instrument installed in part 0");
    assert_eq!(part.name, "Blank Core Synth");
    assert_eq!(part.editor_state.format_tag, "KONTRA");
    assert!(part.modified);

    let out = render_stereo_note(&mut rack, &mut audio, 60, 100, 4);
    // An empty instrument has no zones, so it renders finite silence cleanly.
    assert_eq!(peak_stereo(&out), 0.0);
}

#[test]
fn load_and_play_kontra_v2_sfz_and_dspreset_end_to_end() {
    let dir = TempDir::new("core_mode_open_formats");
    let lib_dir = dir.join("MyCoreLib");
    std::fs::create_dir_all(&lib_dir).expect("create MyCoreLib");
    let wav = lib_dir.join("tone.wav");
    write_sine_wav(&wav, 440.0, 0.7, 24_000, &[]);

    // 1. Native `.kontra` v2 instrument
    let kontra_path = lib_dir.join("CoreV2.kontra");
    std::fs::write(
        &kontra_path,
        r#"version = 2
name = "Core V2 Tone"

[[groups]]
name = "Main"

[groups.envelope]
attack = 0.001
release = 0.05

[[groups.zones]]
sample = "tone.wav"
keys = [0, 127]
root = 60
"#,
    )
    .expect("write .kontra v2");

    // 2. `.sfz` instrument with `<control>` (builds SFZ face)
    let sfz_path = lib_dir.join("CoreTone.sfz");
    std::fs::write(
        &sfz_path,
        r#"<control>
set_cc7=100
label_cc7=Volume
<group>
ampeg_attack=0.001
ampeg_release=0.05
<region>
sample=tone.wav
pitch_keycenter=60
lokey=0
hikey=127
"#,
    )
    .expect("write .sfz");

    // 3. `.dspreset` (DecentSampler) instrument with `<ui>` knob (builds DS face)
    let ds_path = lib_dir.join("CoreTone.dspreset");
    std::fs::write(
        &ds_path,
        r#"<DecentSampler minVersion="1.0.0">
  <ui width="400" height="200">
    <tab name="main">
      <labeled-knob x="20" y="20" label="Attack" type="float" minValue="0.001" maxValue="1.0" value="0.001">
        <binding type="amp" level="instrument" position="0" parameter="ENV_ATTACK" translation="linear"/>
      </labeled-knob>
    </tab>
  </ui>
  <groups attack="0.001" release="0.05">
    <group>
      <sample path="tone.wav" rootNote="60" loNote="0" hiNote="127"/>
    </group>
  </groups>
</DecentSampler>
"#,
    )
    .expect("write .dspreset");

    let (mut rack, mut audio) = new_offline_rack();

    // Load `.kontra` v2 into part 0 and render audio
    rack.load(0, &kontra_path).expect("load .kontra v2");
    pump(&mut rack, &mut audio, 4);
    assert_eq!(
        rack.parts()[0].as_ref().expect("part 0").name,
        "Core V2 Tone"
    );
    let kontra_out = render_stereo_note(&mut rack, &mut audio, 60, 110, 8);
    let kontra_peak = peak_stereo(&kontra_out);
    assert!(
        kontra_peak > 0.05,
        ".kontra v2 should render audible stereo audio, got peak {kontra_peak}"
    );
    rack.remove(0);
    pump(&mut rack, &mut audio, 4);

    // Load `.sfz` into part 0, verify SFZ face builds, and render audio
    rack.load(0, &sfz_path).expect("load .sfz");
    pump(&mut rack, &mut audio, 4);
    let sfz_part = rack.parts()[0].as_ref().expect("sfz part 0");
    assert!(
        sfz_part.view.is_some(),
        "SFZ instrument should build a View"
    );
    let sfz_out = render_stereo_note(&mut rack, &mut audio, 60, 110, 8);
    let sfz_peak = peak_stereo(&sfz_out);
    assert!(
        sfz_peak > 0.05,
        ".sfz should render audible stereo audio, got peak {sfz_peak}"
    );
    rack.remove(0);
    pump(&mut rack, &mut audio, 4);

    // Load `.dspreset` into part 0, verify DecentSampler face builds, and render audio
    rack.load(0, &ds_path).expect("load .dspreset");
    pump(&mut rack, &mut audio, 4);
    let ds_part = rack.parts()[0].as_ref().expect("dspreset part 0");
    assert!(
        ds_part.view.is_some(),
        "DecentSampler instrument should build a View"
    );
    let ds_out = render_stereo_note(&mut rack, &mut audio, 60, 110, 8);
    let ds_peak = peak_stereo(&ds_out);
    assert!(
        ds_peak > 0.05,
        ".dspreset should render audible stereo audio, got peak {ds_peak}"
    );

    // Verify core discovery registry finds open format directories cleanly
    let found = kontra_library::discover::DiscoveryRegistry::core().walk_roots(
        &[dir.path().to_path_buf()],
        kontra_library::discover::Limits::default(),
        &kontra_library::Progress::default(),
    );
    assert!(
        found.iter().any(|r| r.path == lib_dir),
        "core discovery should find library directory containing .kontra/.sfz/.dspreset: {found:?}"
    );

    // Verify core face registry resolves core renderers without compat crates
    let face_reg = kontra_face::FaceRendererRegistry::core();
    assert!(face_reg.by_id("native").is_some());
    assert!(face_reg.by_id("sfz").is_some());
    assert!(face_reg.by_id("decentsampler").is_some());
    #[cfg(not(feature = "compat"))]
    assert!(
        kontra_face::FaceRendererRegistry::full()
            .by_id("kontakt")
            .is_none()
    );
}

#[cfg(not(feature = "compat"))]
#[test]
fn proprietary_nki_and_ufs_return_clean_format_error_in_core_mode() {
    let dir = TempDir::new("core_mode_proprietary_rejected");
    let nki = dir.join("Legacy.nki");
    let ufs = dir.join("Soundbank.ufs");
    // Write realistic header bytes so extension AND content sniffing both run.
    std::fs::write(&nki, b"/\\ NI FC MTD  \x00\x00\x00\x00kontakt stub").expect("write .nki");
    std::fs::write(&ufs, b"UVI4\x00\x00\x00\x00uvi soundbank stub").expect("write .ufs");

    for path in [&nki, &ufs] {
        let read_err = kontra_host::instrument::read(path)
            .expect_err("proprietary format must fail in core mode");
        assert!(
            matches!(read_err, Error::Format(FormatError::Unsupported { .. })),
            "expected Error::Format(FormatError::Unsupported) for {}, got {read_err:?}",
            path.display()
        );

        let (mut rack, mut audio) = new_offline_rack();
        let load_err = Rack::load(&mut rack, 0, path)
            .expect_err("Rack::load must reject proprietary format in core mode");
        assert!(
            matches!(load_err, Error::Format(FormatError::Unsupported { .. })),
            "expected Error::Format(FormatError::Unsupported) on Rack::load for {}, got {load_err:?}",
            path.display()
        );
        pump(&mut rack, &mut audio, 2);
        assert!(
            rack.parts()[0].is_none(),
            "failed proprietary load must leave part 0 empty"
        );
    }
}

#[test]
fn native_and_compatibility_scripts_play_the_same_octave() {
    let dir = TempDir::new("script_ir_octave");
    write_sine_wav(&dir.join("tone.wav"), 220.0, 0.7, 24_000, &[]);
    let render = |header: &str, key| {
        let path = dir.join(format!("patch-{}-{key}.kontra", header.len()));
        std::fs::write(
            &path,
            format!(
                r#"version = 3
{header}
[[groups]]
[[groups.zones]]
sample = "tone.wav"
root = 60
tags = {{ section = "strings" }}
"#
            ),
        )
        .unwrap();
        let (mut rack, mut audio) = new_offline_rack();
        rack.load(0, &path).unwrap();
        pump(&mut rack, &mut audio, 4);
        render_stereo_note(&mut rack, &mut audio, key, 110, 12)
    };
    let reference = render("", 72);
    assert!(peak_stereo(&reference) > 0.05);
    let check = |header: &str| {
        let out = render(header, 60);
        assert!(peak_stereo(&out) > 0.05);
        let difference = reference
            .iter()
            .zip(&out)
            .flat_map(|(a, b)| [a[0] - b[0], a[1] - b[1]])
            .map(f32::abs)
            .fold(0.0, f32::max);
        assert!(
            difference < 1e-5,
            "octave mismatch {difference} for {header}"
        );
    };
    check(
        r#"[builder]
source = '''
local K = require("@kontra/v1")
local bank = K.zones { section = "strings" }
return K.instrument {
    id = "octave", source = bank,
    bindings = { K.bind { target = bank, property = "tune", value = 12 } },
}
'''"#,
    );
    check(
        r#"[[scripts]]
dialect = "lua"
source = "function onNote(e) e.note = e.note + 12 postEvent(e) end""#,
    );
    #[cfg(feature = "compat")]
    check(
        r#"[[scripts]]
dialect = "ksp"
source = '''
on note
    change_note($EVENT_ID, $EVENT_NOTE + 12)
end on
'''"#,
    );
}

#[test]
fn native_blend_moves_a_sounding_note_without_a_script_vm() {
    use crate::support::{note_on_midi, pump_events, timed_cc};
    let dir = TempDir::new("native_blend");
    write_sine_wav(&dir.join("tone.wav"), 440.0, 0.7, 48_000, &[]);
    let path = dir.join("blend.kontra");
    std::fs::write(
        &path,
        r#"version = 3
[builder]
source = '''
local K = require("@kontra/v1")
return K.instrument {
    id = "wheel", source = K.zones {},
    dynamics = K.blend { input = K.cc(1), layers = { "soft", "loud" } },
    morph = K.morph { input = K.cc(74), tag = "color", stops = { "reed", "glass" }, law = "linear" },
}
'''
[[groups]]
[[groups.zones]]
sample = "tone.wav"
volume_db = -20.0
tags = { layer = "soft", color = "reed" }
[[groups.zones]]
sample = "tone.wav"
tags = { layer = "loud", color = "reed" }
[[groups.zones]]
sample = "tone.wav"
volume_db = -26.0
tags = { layer = "soft", color = "glass" }
[[groups.zones]]
sample = "tone.wav"
volume_db = -6.0
tags = { layer = "loud", color = "glass" }
"#,
    )
    .unwrap();
    let (mut rack, mut audio) = new_offline_rack();
    rack.load(0, &path).unwrap();
    pump(&mut rack, &mut audio, 4);
    assert!(rack.part_script_statuses(0).is_empty());
    pump_events(
        &mut rack,
        &mut audio,
        &[(0, timed_cc(1, 0).body), (1, note_on_midi(0, 60, 110))],
        12,
    );
    let soft = peak_stereo(&pump(&mut rack, &mut audio, 4));
    pump_events(&mut rack, &mut audio, &[(0, timed_cc(1, 127).body)], 12);
    let loud = peak_stereo(&pump(&mut rack, &mut audio, 4));
    assert!(
        soft > 0.001 && (9.8..10.2).contains(&(loud / soft)),
        "soft {soft}, loud {loud}"
    );
    pump_events(&mut rack, &mut audio, &[(0, timed_cc(74, 127).body)], 12);
    let glass = peak_stereo(&pump(&mut rack, &mut audio, 4));
    assert!(
        (0.49..0.51).contains(&(glass / loud)),
        "loud {loud}, glass {glass}"
    );
    pump_events(&mut rack, &mut audio, &[(0, timed_cc(1, 0).body)], 12);
    let quiet = peak_stereo(&pump(&mut rack, &mut audio, 4));
    assert!(
        (0.49..0.51).contains(&(quiet / soft)),
        "soft {soft}, quiet {quiet}"
    );
}

#[test]
fn native_project_reload_rebuilds_when_only_the_entry_changes() {
    let dir = TempDir::new("native_reload");
    let path = dir.join("reload.kontra.d");
    std::fs::create_dir_all(&path).unwrap();
    write_sine_wav(&path.join("tone.wav"), 440.0, 0.7, 24_000, &[]);
    std::fs::write(
        path.join("instrument.toml"),
        r#"version = 3
builder = { entry = "instrument.luau" }
[[groups]]
[[groups.zones]]
sample = "tone.wav"
tags = { mic = "main" }
"#,
    )
    .unwrap();
    let entry = path.join("instrument.luau");
    let source = r#"local K = require("@kontra/v1")
return K.instrument { id = "live", source = K.zones { mic = "main" } }"#;
    std::fs::write(&entry, source).unwrap();
    kontra_host::instrument::read(&path).unwrap();
    std::fs::write(&entry, source.replace("main", "room")).unwrap();
    let err = kontra_host::instrument::read(&path).unwrap_err();
    assert!(err.to_string().contains("matched nothing"), "{err}");
}
