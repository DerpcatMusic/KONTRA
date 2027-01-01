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

#[test]
fn cross_format_script_knob_follows_its_name_after_repair_or_reorder() {
    use crate::support::{new_offline_rack, peak, pump, render_stereo_note, send_and_pump};
    use kontra_engine::Event;
    use kontra_host::rack::{Rack, RackAudio};
    use kontra_protocol::edit::EditOp;

    let dir = TempDir::new("script_knob");
    write_sine_wav(&dir.join("tone.wav"), 220., 0.7, 4096, &[]);
    for (file, slot, source) in [
        // The failed first source is editable after the working sibling.
        (
            "gate.kontra",
            1,
            r#"version = 3
[[scripts]]
slot = 2
source = "function broken("
[[scripts]]
slot = 4
source = "Knob('Gate',0,0,1)"
[[knob_mods]]
script = 0
name = "Gate"
source = {source = "controller", cc = 1}
[[groups]]
[[groups.zones]]
sample = "tone.wav"
root = 60
"#,
        ),
        #[cfg(feature = "compat")]
        (
            "gate.uvip",
            0,
            r#"<UVI4><Program><Scripts>
        <ScriptProcessor Name="Main" Gate="0"><script>Knob('Gate',0,0,1)</script>
        <Connections><SignalConnection Ratio="1" Source="@MIDI CC 1" Destination="Gate"
        Mapper="" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
        </ScriptProcessor></Scripts><Layers><Layer><Keygroups>
        <Keygroup LowKey="0" HighKey="127"><Oscillators>
        <SamplePlayer BaseNote="60" SamplePath="./tone.wav"/>
        </Oscillators></Keygroup></Keygroups></Layer></Layers></Program></UVI4>"#,
        ),
    ] {
        let path = dir.join(file);
        std::fs::write(&path, source).expect("write instrument");
        let (mut rack, mut audio) = new_offline_rack();
        rack.load(0, &path).expect("load instrument");
        pump(&mut rack, &mut audio, 4);
        let check_routes = |rack: &Rack, reason: Option<&str>| {
            let p = rack.parts().first().and_then(Option::as_ref).expect("part");
            let routes = &p.plan.as_ref().expect("plan").knob_mods;
            if reason.is_none() {
                assert!(
                    matches!(routes.as_slice(), [r] if r.slot == slot && r.id == 1),
                    "{file}: {routes:?}"
                );
            } else {
                assert!(routes.is_empty(), "{file}: {routes:?}");
            }
            let missing = p
                .diagnostics
                .iter()
                .find(|d| d.feature == "unbound script knob route" && d.detail.contains("Gate"));
            match reason {
                Some(reason) => assert!(
                    missing.is_some_and(|d| d.detail.contains(reason)),
                    "{file}: {:?}",
                    p.diagnostics
                ),
                None => assert!(missing.is_none(), "{file}: {:?}", p.diagnostics),
            }
        };
        if file == "gate.kontra" {
            check_routes(&rack, Some("script did not compile"));
        }
        let compile = |rack: &mut Rack, source: &str| {
            for op in [
                EditOp::SetScriptSource {
                    slot,
                    source: source.into(),
                },
                EditOp::RecompileScript { slot },
            ] {
                rack.apply_editor_op(0, 0, op).expect("edit script");
            }
            assert!(
                rack.part_script_statuses(0)
                    .first()
                    .is_some_and(|s| s.compiled),
                "{file}"
            );
        };
        compile(
            &mut rack,
            r#"
            Knob('Other',0,0,1)
            local gate = Knob('Gate',0,0,1)
            local open = false
            function gate:changed() open = self.value > 0.9 end
            function onNote(e) if open then postEvent(e) end end
        "#,
        );
        let check_audio = |rack: &mut Rack, audio: &mut RackAudio, phase: &str| {
            audio.panic();
            pump(rack, audio, 4);
            send_and_pump(rack, audio, Event::midi1(0xb0, 1, 0), 4);
            assert_eq!(
                peak(&render_stereo_note(rack, audio, 60, 110, 8)),
                0.,
                "{file} {phase}"
            );
            send_and_pump(rack, audio, Event::midi1(0xb0, 1, 127), 4);
            assert!(
                peak(&render_stereo_note(rack, audio, 60, 110, 8)) > 0.03,
                "{file} {phase}"
            );
            let saved = rack.saved_scripts(0);
            assert!(
                saved
                    .first()
                    .is_some_and(|row| row.iter().any(|entry| entry == "Gate=0")),
                "{file} {phase} persisted the modulation: {saved:?}"
            );
        };
        check_audio(&mut rack, &mut audio, "repair");
        compile(&mut rack, "Knob('Other',0,0,1)");
        check_routes(&rack, Some("control not found"));
        rack.undo_edit(0).expect("undo deletion");
        check_routes(&rack, None);
        check_audio(&mut rack, &mut audio, "undo deletion");
        #[cfg(feature = "compat")]
        {
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetScriptLanguage {
                    slot,
                    language: "KSP".into(),
                },
            )
            .expect("switch dialect");
            compile(
                &mut rack,
                "on init\ndeclare ui_knob $Gate (0, 100, 1)\nend on",
            );
            check_routes(&rack, Some("does not support named knob modulation"));
            // The KSP slot passes notes even with the former gate closed.
            audio.panic();
            pump(&mut rack, &mut audio, 4);
            send_and_pump(&mut rack, &mut audio, Event::midi1(0xb0, 1, 0), 4);
            assert!(
                peak(&render_stereo_note(&mut rack, &mut audio, 60, 110, 8)) > 0.03,
                "{file} KSP"
            );
            rack.undo_edit(0).expect("undo dialect compile");
            check_routes(&rack, None);
            check_audio(&mut rack, &mut audio, "undo language switch");
        }
    }
}

#[cfg(feature = "compat")]
#[test]
fn cross_format_script_diagnostic_follows_repair_of_a_padded_slot() {
    use crate::support::new_offline_rack;
    use kontra_protocol::edit::EditOp;
    let dir = TempDir::new("padded_slot");
    write_sine_wav(&dir.join("tone.wav"), 220., 0.7, 4096, &[]);
    let path = dir.join("padded.kontra");
    std::fs::write(
        &path,
        r#"version = 3
[[scripts]]
slot = 0
source = "function broken("
[[scripts]]
slot = 1
source = "function broken("
[[knob_mods]]
script = 0
name = "Depth"
source = {source = "controller", cc = 1}
[[groups]]
[[groups.zones]]
sample = "tone.wav"
root = 60
"#,
    )
    .expect("padded script fixture");
    let (mut rack, _audio) = new_offline_rack();
    rack.load(0, &path).expect("padded script fixture");
    for slot in [1, 0] {
        for op in [
            EditOp::SetScriptLanguage {
                slot,
                language: "KSP".into(),
            },
            EditOp::SetScriptSource {
                slot,
                source: "on init\nend on".into(),
            },
            EditOp::RecompileScript { slot },
        ] {
            rack.apply_editor_op(0, 0, op)
                .expect("padded script fixture");
        }
        let part = rack
            .parts()
            .first()
            .and_then(Option::as_ref)
            .expect("padded script fixture");
        let reason = if slot == 1 {
            "script did not compile"
        } else {
            "does not support named knob modulation"
        };
        assert!(
            part.diagnostics
                .iter()
                .any(|d| d.feature == "unbound script knob route" && d.detail.contains(reason)),
            "{:?}",
            part.diagnostics
        );
    }
}
