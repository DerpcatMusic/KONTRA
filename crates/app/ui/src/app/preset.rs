//! The player's own presets in a part's More menu: Save, Save as, Rename and Delete.

use kontra_design::ui::{self, PressTone, TextSize, TextTone};
use kontra_design::{htight, vgroup};
use morf::prelude::*;

use super::{Action, App, Sheet};

/// The folder the player's own presets are listed in, by each library's.
pub const USER: &str = "User/";

/// What to do with the player's own preset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresetEdit {
    Save(String),
    Replace(String),
    Rename(String),
    Delete,
}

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

pub(super) fn picked(app: &mut App, n: usize, name: &str, pick: &str, out: &mut Vec<Action>) {
    let sheet = match pick {
        "Save preset" => {
            out.push(Action::Preset {
                part: n,
                edit: PresetEdit::Replace(name.to_owned()),
            });
            return;
        }
        "Rename preset…" => Sheet::RenamePreset(n),
        "Delete preset…" => Sheet::DeletePreset(n),
        _ => Sheet::SavePreset(n),
    };
    app.view.sheet = Some(sheet);
    app.view.preset_name = name.to_owned();
}

fn taken(presets: &[String], name: &str) -> bool {
    let Some(file) = kontra_ui_model::preset_file_name(name).map(|f| f.to_lowercase()) else {
        return false;
    };
    presets.iter().any(|p| {
        p.strip_prefix(USER)
            .is_some_and(|p| p.to_lowercase() == file)
    })
}

pub(super) fn names(presets: &[String]) -> Vec<String> {
    fn name(p: &str) -> &str {
        p.rsplit('/').next().unwrap_or(p)
    }
    let mut same: std::collections::HashMap<&str, Vec<Vec<&str>>> = Default::default();
    for p in presets {
        same.entry(name(p))
            .or_default()
            .push(p.rsplit('/').skip(1).map(stem).collect());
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

pub(super) fn sheet(
    ui: &mut Ui,
    app: &mut App,
    part: usize,
    which: Sheet,
    out: &mut Vec<Action>,
) -> (&'static str, El) {
    let t = app.look.kit();
    let (title, verb) = match which {
        Sheet::RenamePreset(_) => ("Rename preset", "Rename"),
        Sheet::DeletePreset(_) => ("Delete preset", "Delete"),
        _ => ("Save preset", "Save"),
    };
    let library = app
        .parts
        .get(part)
        .and_then(|p| app.libraries.iter().find(|l| l.name == p.library));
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
    let mut submitted = false;
    if matches!(which, Sheet::DeletePreset(_)) {
        items.push(ui::text(
            &t,
            format!("Delete \"{}\"? The file is removed.", app.view.preset_name),
            TextSize::Caption,
            TextTone::Secondary,
        ));
    } else {
        let field = ui::entry(
            ui,
            &t,
            "preset-name",
            "Preset name",
            &mut app.view.preset_name,
        );
        submitted = field.submitted;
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
    let go_tone = if verb == "Delete" {
        PressTone::Danger
    } else {
        PressTone::Primary
    };
    let go = ui::press(ui, &t, "preset-go", None, verb, go_tone);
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
        let rename = ui::press(ui, &t, "preset-rename", None, "Rename…", PressTone::Quiet);
        let delete = ui::press(ui, &t, "preset-delete", None, "Delete…", PressTone::Danger);
        if rename.changed {
            app.view.sheet = Some(Sheet::RenamePreset(part));
            app.view.preset_name = current;
            app.view.select_name = true;
            ui.focus("preset-name");
        } else if delete.changed {
            app.view.sheet = Some(Sheet::DeletePreset(part));
            app.view.preset_name = current;
            app.view.select_name = false;
        }
        items.push(htight([rename.el, delete.el]).justify(Justify::End));
    }
    (title, vgroup(items))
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
        ]
        .map(str::to_owned);
        assert_eq!(
            super::names(&presets),
            ["Clarinet A (V1)", "Clarinet A (V2)", "Oboe"]
        );
    }
}
