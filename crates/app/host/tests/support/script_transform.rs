use super::{new_offline_rack, pump, render_stereo_note};
use kontra_protocol::edit::EditOp;

fn difference(a: &[[f32; 2]], b: &[[f32; 2]]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .map(|(x, y)| {
            assert!(x.is_finite() && y.is_finite());
            (x - y).abs()
        })
        .fold(0., f32::max)
}

/// Compare the played key with a control render of the target key, then undo.
pub fn check_script_transform(path: &std::path::Path, key: u8, shift: u8) {
    let file = path.display();
    let (mut rack, mut audio) = new_offline_rack();
    rack.load(0, path)
        .expect("load instrument through registry");
    rack.set_edit_open(true);
    pump(&mut rack, &mut audio, 4);
    // Make every recording from rest. Long releases must not leak into the next control.
    let original = render_stereo_note(&mut rack, &mut audio, key, 110, 12);
    audio.panic();
    pump(&mut rack, &mut audio, 4);
    let target = render_stereo_note(&mut rack, &mut audio, key + shift, 110, 12);
    for sound in [&original, &target] {
        assert!(
            sound.iter().flatten().any(|x| x.abs() > 0.03),
            "{file} silent reference (peak {})",
            sound.iter().flatten().map(|x| x.abs()).fold(0., f32::max)
        );
    }
    assert!(
        difference(&original, &target) > 0.05,
        "{file} indistinguishable references"
    );
    for (language, script) in [
        (
            "Luau",
            "function onNote(e) e.note = e.note + SHIFT postEvent(e) end",
        ),
        #[cfg(feature = "compat")]
        (
            "KSP",
            "on note\n  change_note($EVENT_ID, $EVENT_NOTE + SHIFT)\nend on",
        ),
    ] {
        for op in [
            EditOp::SetScriptLanguage {
                slot: 0,
                language: language.into(),
            },
            EditOp::SetScriptSource {
                slot: 0,
                source: script.replace("SHIFT", &shift.to_string()),
            },
            EditOp::RecompileScript { slot: 0 },
        ] {
            rack.apply_editor_op(0, 0, op).expect("apply script edit");
        }
        let mut check = |rack: &mut kontra_host::rack::Rack, step: &str, expected: &[[f32; 2]]| {
            pump(rack, &mut audio, 4);
            audio.panic();
            pump(rack, &mut audio, 4);
            let played = render_stereo_note(rack, &mut audio, key, 110, 12);
            let error = difference(&played, expected);
            assert!(error < 1e-5, "{file} {language} {step} error {error}");
        };
        check(&mut rack, "compile", &target);
        rack.undo_edit(0).expect("undo compiled script");
        check(&mut rack, "undo", &original);
        rack.redo_edit(0).expect("redo compiled script");
        check(&mut rack, "redo", &target);
        assert_eq!(rack.toggle_ab(0), Some(true));
        check(&mut rack, "A", &original);
        assert_eq!(rack.toggle_ab(0), Some(false));
        check(&mut rack, "B", &target);
        for _ in 0..3 {
            rack.undo_edit(0)
                .expect("undo compile, source and language");
        }
        check(&mut rack, "restore", &original);
    }
}
