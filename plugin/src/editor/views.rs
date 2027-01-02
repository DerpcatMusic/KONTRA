//! Every view, page and modal of the editor, from kontra_ui's own enums
//! ([`Tab`], [`PartTab`], [`Sheet`], [`FilePick`], the mixer dock and each
//! [`Presentation`]), on a rack of the KSP UI probe instruments. The MORF 2
//! proof ([`super::proof`]) and the origin/main reference dump drive the
//! same list, so the two can be compared view by view.
//!
//! This file uses no MORF type: it is copied as-is into an origin/main
//! worktree to dump the reference rects.

use std::path::PathBuf;

use kontra_host::state::{Saved, SavedPart};
use kontra_ui::app::{App, FilePick, PartTab, Sheet, Tab};
use kontra_ui_model::Presentation;
use morf_kit_shell::ShellModal;

/// The KSP UI probe instruments the rack loads: every control type, and
/// skins, frames and wallpapers.
pub(crate) const PROBES: [&str; 2] = ["widgets", "pictures"];

pub(crate) fn probe(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../tools/ksp-ui/lib/Instruments")
        .join(format!("{name}.nki"))
}

/// The saved state of a rack holding [`PROBES`].
pub(crate) fn rack() -> String {
    let parts = (PROBES.iter().enumerate())
        .map(|(n, name)| SavedPart {
            part: n,
            path: probe(name),
            channel: n as u8,
            output: 0,
            gain: 1.0,
            pan: 0.0,
            tune: 0.0,
            solo: false,
            mute: false,
            scripts: Vec::new(),
            delays: None,
            slot_types: Vec::new(),
            slot_responses: Vec::new(),
            mixer: Vec::new(),
            load_overrides: Default::default(),
            preset: None,
            modified: false,
            note_length: false,
            sound_edits: Vec::new(),
            editor_ops: Vec::new(),
            direct_controls: Vec::new(),
            groups_purged: None,
            group_levels: None,
            group_cycles: None,
            controllers: Vec::new(),
        })
        .collect();
    Saved::new(parts).write()
}

/// One view: its name and how the editor's state is set to show it.
pub(crate) struct Case {
    pub name: String,
    pub set: Box<dyn Fn(&mut App)>,
}

fn case(name: impl Into<String>, set: impl Fn(&mut App) + 'static) -> Case {
    Case {
        name: name.into(),
        set: Box::new(set),
    }
}

/// Folds every part and closes every sheet, menu and dock.
pub(crate) fn reset(app: &mut App) {
    app.view.tab = Tab::Rack;
    app.view.sheet = None;
    app.view.menu = None;
    app.view.mixer_open = false;
    app.view.browser_hidden = false;
    app.view.editor_selection = Default::default();
    app.pick = None;
    for p in &mut app.parts {
        p.open = false;
        p.look = None;
    }
}

const PART_TABS: [(PartTab, &str); 7] = [
    (PartTab::Interface, "interface"),
    (PartTab::Articulations, "articulations"),
    (PartTab::Mapping, "mapping"),
    (PartTab::Sound, "sound"),
    (PartTab::Info, "info"),
    (PartTab::Scripts, "scripts"),
    (PartTab::Editor, "editor"),
];

/// Every view, page and modal.
pub(crate) fn cases() -> Vec<Case> {
    let mut all = vec![
        case("rack", |_| {}),
        case("report", |app| app.view.tab = Tab::Report),
        case("mixer", |app| app.view.mixer_open = true),
        case("browser-hidden", |app| app.view.browser_hidden = true),
    ];
    for (tab, name) in PART_TABS {
        all.push(case(format!("part-{name}"), move |app| {
            if let Some(p) = app.parts.first_mut() {
                p.open = true;
                p.tab = tab;
            }
        }));
    }
    for (look, name) in Presentation::ALL.into_iter().zip(["original", "kontra"]) {
        all.push(case(format!("face-{name}"), move |app| {
            if let Some(p) = app.parts.first_mut() {
                p.open = true;
                p.tab = PartTab::Interface;
                p.look = Some(look);
            }
        }));
    }
    for (modal, name) in [
        (ShellModal::Settings, "settings"),
        (ShellModal::About, "about"),
    ] {
        all.push(case(format!("sheet-{name}"), move |app| {
            app.shell.open(modal)
        }));
    }
    for (sheet, name) in [
        (Sheet::SavePreset(0), "save-preset"),
        (Sheet::RenamePreset(0), "rename-preset"),
        (Sheet::DeletePreset(0), "delete-preset"),
    ] {
        all.push(case(format!("sheet-{name}"), move |app| {
            app.view.sheet = Some(sheet);
        }));
    }
    for (save, name) in [(false, "pick-open"), (true, "pick-save")] {
        all.push(case(name, move |app| {
            app.pick = Some(FilePick {
                part: 0,
                save,
                names: vec!["Clean".into(), "Wide".into(), "Dark".into()],
            });
        }));
    }
    all
}
