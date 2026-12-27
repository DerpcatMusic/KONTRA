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

mod support;

#[cfg(not(feature = "compat"))]
use kontra_format::FormatError;
#[cfg(not(feature = "compat"))]
use kontra_host::Error;
#[cfg(not(feature = "compat"))]
use kontra_host::rack::Rack;
use support::{TempDir, new_offline_rack, pump, render_stereo_note, write_sine_wav};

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
