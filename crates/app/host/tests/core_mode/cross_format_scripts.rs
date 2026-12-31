//! Exercise actual instrument readers and the rack editor together. Compare
//! each format to its own dry renders so envelope and velocity laws can differ.
#![allow(clippy::expect_used)]

use crate::support::{TempDir, script_transform::check_script_transform, write_sine_wav};

#[test]
fn cross_format_script_edit_transposes_a_real_note_and_undo_restores_the_original() {
    let dir = TempDir::new("cross_format_scripts");
    write_sine_wav(&dir.join("tone.wav"), 220., 0.7, 4096, &[]);
    write_sine_wav(&dir.join("high.wav"), 440., 0.7, 4096, &[]);
    let fixtures = [
        (
            "tone.kontra",
            "version = 3\n[[groups]]\n[[groups.zones]]\nsample = \"tone.wav\"\nroot = 60\n",
        ),
        (
            "tone.sfz",
            "<region> sample=tone.wav pitch_keycenter=60 lokey=0 hikey=127",
        ),
        (
            "tone.dspreset",
            r#"<DecentSampler><groups><group>
            <sample path="tone.wav" rootNote="60" loNote="0" hiNote="127"/>
            </group></groups></DecentSampler>"#,
        ),
        // A drum key change must select another sample, not merely retune a voice.
        (
            "drumkit.xml",
            r#"<drumkit_info><name>Tones</name><instrumentList>
            <instrument><id>0</id><name>Low</name><midiOutNote>60</midiOutNote>
            <layer><filename>tone.wav</filename></layer></instrument>
            <instrument><id>1</id><name>High</name><midiOutNote>72</midiOutNote>
            <layer><filename>high.wav</filename></layer></instrument>
            </instrumentList></drumkit_info>"#,
        ),
        #[cfg(feature = "compat")]
        (
            "tone.uvip",
            r#"<UVI4><Program><Layers><Layer><Keygroups>
            <Keygroup LowKey="0" HighKey="127"><Oscillators>
            <SamplePlayer BaseNote="60" SamplePath="./tone.wav"/>
            </Oscillators></Keygroup></Keygroups></Layer></Layers></Program></UVI4>"#,
        ),
    ];
    for (file, source) in fixtures {
        let path = dir.join(file);
        std::fs::write(&path, source).expect("write instrument");
        check_script_transform(&path, 60, 12);
    }
}

#[cfg(feature = "compat")]
#[test]
#[ignore = "requires KONTRA_SCRIPT_NKI pointing to a sustained, non-randomized tone mapped across C3 and C4"]
fn cross_format_script_edit_on_kontakt_sample() {
    let path = std::env::var_os("KONTRA_SCRIPT_NKI").expect("path to instrument");
    check_script_transform(std::path::Path::new(&path), 60, 12);
}
