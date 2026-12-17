//! The player's own presets in a part's More menu: Save, Save as, Rename
//! and Delete, each a click the player makes; naming and
//! deleting ask in a sheet first.

use morf::prelude::*;

use super::{Action, App, Sheet};
use crate::kit::{self, button};
use crate::theme::{SPACE, TIGHT, secondary};

/// The folder the player's own presets are listed in, by each library's.
pub const USER: &str = "User/";

/// What to do with the player's own preset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresetEdit {
    /// Save what the part plays as a new user preset of this name; one
    /// already there stays (the host refuses, and its list is read again).
    Save(String),
    /// Save what the part plays over the user preset of this name (the
    /// player clicked Save preset or Replace).
    Replace(String),
    /// Rename the user preset the part plays.
    Rename(String),
    /// Delete the user preset the part plays.
    Delete,
}

/// What a part's More menu offers first, for the preset it plays: Save
/// only for a user preset (it replaces that file), Rename and Delete too.
#[must_use]
pub(super) fn edits(playing: Option<&str>) -> &'static [&'static str] {
    if playing.is_some_and(|p| p.starts_with(USER)) {
        &[
            "Save preset",
            "Save preset as…",
            "Rename preset…",
            "Delete preset…",
        ]
    } else {
        &["Save preset as…"]
    }
}

/// Edit `pick` of [`edits`] for part `n` playing `name`: Save at once, the
/// rest open their sheet.
pub(super) fn picked(app: &mut App, n: usize, name: &str, pick: &str, out: &mut Vec<Action>) {
    let sheet = match pick {
        "Save preset" => {
            let edit = PresetEdit::Replace(name.to_owned());
            out.push(Action::Preset { part: n, edit });
            return;
        }
        "Rename preset…" => Sheet::RenamePreset(n),
        "Delete preset…" => Sheet::DeletePreset(n),
        _ => Sheet::SavePreset(n),
    };
    app.view.sheet = Some(sheet);
    app.view.preset_name = name.to_owned();
}

/// Whether `name` saves over one of a library's user `presets`: by the file
/// name the host saves it as (`Soft?` is `Soft`), in any case, as a
/// case-insensitive filesystem has it (`soft` is `Soft`).
fn taken(presets: &[String], name: &str) -> bool {
    let Some(file) = kontra_ui_model::preset_file_name(name).map(|f| f.to_lowercase()) else {
        return false;
    };
    (presets.iter()).any(|p| {
        p.strip_prefix(USER)
            .is_some_and(|p| p.to_lowercase() == file)
    })
}

/// Each preset path as its name; a name another preset has too is followed
/// by the nearest folder that tells them apart, without its extension
/// (`Clarinet A (AClarinet_V2)`): the name first, as a narrow menu cuts the
/// end.
pub(super) fn names(presets: &[String]) -> Vec<String> {
    fn name(p: &str) -> &str {
        p.rsplit('/').next().unwrap_or(p)
    }
    let mut same: std::collections::HashMap<&str, Vec<Vec<&str>>> = Default::default();
    for p in presets {
        let folders = p.rsplit('/').skip(1).map(stem).collect();
        same.entry(name(p)).or_default().push(folders);
    }
    presets
        .iter()
        .map(|p| {
            let others = same.get(name(p)).filter(|o| o.len() > 1);
            let mine: Vec<&str> = p.rsplit('/').skip(1).map(stem).collect();
            let apart = others
                .and_then(|o| (0..mine.len()).find(|&d| o.iter().any(|f| f.get(d) != mine.get(d))));
            match apart.and_then(|d| mine.get(d)) {
                Some(folder) => format!("{} ({folder})", name(p)),
                None => name(p).to_owned(),
            }
        })
        .collect()
}

fn stem(folder: &str) -> &str {
    AsRef::<std::path::Path>::as_ref(folder)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(folder)
}

/// The sheet `which` asks in: a name to save or rename to, or a delete to
/// confirm. A name a user preset of the library has already reads Replace.
pub(super) fn sheet(
    ui: &mut Ui,
    app: &mut App,
    part: usize,
    which: Sheet,
    out: &mut Vec<Action>,
) -> (&'static str, El) {
    let (title, verb) = match which {
        Sheet::RenamePreset(_) => ("Rename preset", "Rename"),
        Sheet::DeletePreset(_) => ("Delete preset", "Delete"),
        _ => ("Save preset", "Save"),
    };
    let library =
        (app.parts.get(part)).and_then(|p| app.libraries.iter().find(|l| l.name == p.library));
    let playing_user = if matches!(which, Sheet::SavePreset(_)) {
        app.parts
            .get(part)
            .and_then(|p| p.preset)
            .and_then(|idx| library.and_then(|l| l.presets.get(idx)))
            .and_then(|path| path.strip_prefix(USER))
            .map(str::to_owned)
    } else {
        None
    };
    let taken = library.is_some_and(|l| taken(&l.presets, &app.view.preset_name));
    let mut items = Vec::new();
    // Enter in the name field does what the button does.
    let mut submitted = false;
    if matches!(which, Sheet::DeletePreset(_)) {
        let text = format!("Delete \"{}\"? The file is removed.", app.view.preset_name);
        items.push(caption(text).fill(secondary()));
    } else {
        let field = kit::field(ui, "preset-name", "Preset name", &mut app.view.preset_name);
        submitted = kit::text_submitted(ui, "preset-name");
        if app.view.select_name {
            ui.focus("preset-name");
            app.view.select_name = false;
        }
        items.push(field.el);
    }
    let verb = if taken && verb == "Save" {
        "Replace"
    } else {
        verb
    };
    let go = button(ui, "preset-go", verb, false);
    let name = app.view.preset_name.trim().to_owned();
    if (go.changed || submitted) && (verb == "Delete" || !name.is_empty()) {
        let edit = match which {
            Sheet::RenamePreset(_) => PresetEdit::Rename(name),
            Sheet::DeletePreset(_) => PresetEdit::Delete,
            _ if verb == "Replace" => PresetEdit::Replace(name),
            _ => PresetEdit::Save(name),
        };
        out.push(Action::Preset { part, edit });
        app.view.sheet = None;
    }
    items.push(go.el);
    if let Some(current) = playing_user {
        let rename = button(ui, "preset-rename", "Rename…", false);
        let delete = button(ui, "preset-delete", "Delete…", false);
        if rename.changed {
            app.view.sheet = Some(Sheet::RenamePreset(part));
            app.view.preset_name = current.clone();
            app.view.select_name = true;
            ui.focus("preset-name");
        } else if delete.changed {
            app.view.sheet = Some(Sheet::DeletePreset(part));
            app.view.preset_name = current;
            app.view.select_name = false;
        }
        items.push(
            row![rename.el, delete.el]
                .gap(TIGHT)
                .align(Align::Center)
                .justify(Justify::End),
        );
    }
    (title, col(items).gap(SPACE).align(Align::Stretch))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_name_is_taken_by_its_file_name_in_any_case() {
        let presets = ["User/Soft".to_owned(), "Felt".to_owned()];
        assert!(super::taken(&presets, "soft?") && !super::taken(&presets, "Felt"));
    }

    #[test]
    fn a_repeated_name_shows_the_folders_that_tell_it_apart() {
        let presets = [
            "a/V1.ufs/P/Clarinet A",
            "a/V2.ufs/P/Clarinet A",
            "a/V2.ufs/P/Oboe",
        ];
        let presets = presets.map(str::to_owned);
        let names = ["Clarinet A (V1)", "Clarinet A (V2)", "Oboe"];
        assert_eq!(super::names(&presets), names);
    }
}
