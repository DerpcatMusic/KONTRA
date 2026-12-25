//! What Settings, About and Diagnostics show. [`morf_kit_shell::Shell`] runs them.

use std::borrow::Cow;

use morf::prelude::*;
use morf_kit_overlay::{FilePathAction, FilePathMenuActions, file_path_menu};
use morf_kit_shell::{
    AboutModal, ActivityItem, ActivitySeverity, DiagnosticsMetrics, DiagnosticsModal, ReportTarget,
    SettingsSpec, SettingsTab, ShellModal, ShellPage, matari, settings_row,
};

use super::{Action, App, Presentation, SCALES, Sheet};
use crate::kit::{
    self, BoolVal, Icon, button, color_picker_popup, color_swatch, dim, hstrip, htight,
    icon_button, mono_cap,
};
use crate::theme::{CONTROL, Look, SPACE, TEXT, TOKENS};
use kontra_design::activated;

#[cfg(any(feature = "matari", not(feature = "compat")))]
const REPO_URL: &str = "https://github.com/Matari-Audio/KONTRA";
#[cfg(all(feature = "compat", not(feature = "matari")))]
const REPO_URL: &str = "https://github.com/DerpcatMusic/KONTRA";

#[cfg(any(feature = "matari", not(feature = "compat")))]
const CHANGELOG_URL: &str = "https://github.com/Matari-Audio/KONTRA/blob/main/CHANGELOG.md";
#[cfg(all(feature = "compat", not(feature = "matari")))]
const CHANGELOG_URL: &str = "https://github.com/DerpcatMusic/KONTRA/blob/main/CHANGELOG.md";

#[cfg(feature = "compat")]
const ABOUT_TAGLINE: &str =
    "One engine that plays Kontakt, UVI and SFZ libraries as they were written.";
#[cfg(not(feature = "compat"))]
const ABOUT_TAGLINE: &str = "Open-source Matari Audio sampler for .kontra, SFZ, DecentSampler, SoundFont, and Hydrogen instruments.";

fn line(label_text: &str, control: El) -> El {
    settings_row(&kontra_design::kit(), label_text, control)
}

fn group(title: &str, rows: Vec<El>) -> El {
    let t = kontra_design::kit();
    let heading = kit::container::item_heading(&t, title, "");
    kit::container::group(&t, std::iter::once(heading).chain(rows))
}

#[allow(clippy::too_many_arguments)]
fn setting_dropdown(
    ui: &mut Ui,
    menu: &mut Option<String>,
    floating: &mut Option<El>,
    id: &str,
    current: &str,
    tip: &str,
    items: &[&str],
    at: Option<usize>,
) -> (El, Option<usize>) {
    let (el, pop, changed) =
        kontra_design::dropdown_floating(ui, menu, id, (None, current, tip), items, at);
    if pop.is_some() {
        *floating = pop;
    }
    (el, changed)
}

fn settings(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> SettingsSpec<'static> {
    let t = kontra_design::kit();
    let mut popup = None;
    let mut spec = SettingsSpec::new("settings")
        .welded_sidebar(true)
        .section("Size and look", interface(ui, app, out, &mut popup))
        .section("Appearance", appearance(ui, &t, app, out, &mut popup));
    spec.custom_tabs = vec![
        SettingsTab::new("library", "Library", library(ui, &t, app, out, &mut popup)),
        SettingsTab::new("midi", "MIDI & Output", midi(ui, app, out)),
    ];
    spec.popup = popup;
    spec
}

fn library(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
    floating: &mut Option<El>,
) -> El {
    let add = button(ui, "add-folder", "Add folder…", false);
    out.extend(add.changed.then_some(Action::AddFolder));
    let rescan = button(ui, "rescan", "Rescan", false);
    out.extend(rescan.changed.then_some(Action::Refresh));
    let choose = button(ui, "snapshot-folder", "Choose…", false);
    out.extend(choose.changed.then_some(Action::ChooseSnapshotFolder));
    let mut folder_rows = Vec::new();
    for (n, f) in app.folders.iter().enumerate() {
        let menu_id = format!("folder-actions-{n}");
        let was_open = app.view.menu.as_deref() == Some(menu_id.as_str());
        let actions_btn = icon_button(ui, &menu_id, Icon::Menu, "Folder actions", was_open);
        let mut open = if actions_btn.changed {
            !was_open
        } else {
            was_open
        };
        let (pop, picked) = file_path_menu(ui, t, &menu_id, &mut open, FilePathMenuActions::all());
        if let Some(action) = picked {
            match action {
                FilePathAction::RevealInFileManager => out.push(Action::RevealPath(f.path.clone())),
                FilePathAction::CopyPath => ui.set_clipboard(f.path.clone()),
            }
        }
        if open {
            app.view.menu = Some(menu_id);
            *floating = Some(pop);
        } else if app.view.menu.as_deref() == Some(menu_id.as_str()) {
            app.view.menu = None;
        }
        let remove = icon_button(
            ui,
            format!("folder-remove-{n}"),
            Icon::Close,
            if f.auto {
                "Hide this found folder"
            } else {
                "Remove this folder"
            },
            false,
        );
        out.extend(remove.changed.then_some(Action::RemoveFolder(n)));
        let controls = htight([actions_btn.el, remove.el]).shrink(0);
        folder_rows.push(super::browser::scan_folder(f, Some(controls)).id(format!("folder-{n}")));
    }
    if app.folders.is_empty() {
        folder_rows.push(dim("No folders yet"));
    }
    let folder_list = kit::container::well(t, [kit::vhair(folder_rows).align(Align::Stretch)])
        .pad(SPACE * 0.5)
        .max_h(CONTROL * 9.0)
        .scroll_y()
        .align(Align::Stretch)
        .id("settings-folder-list");
    let mut rows = vec![folder_list];
    rows.push(hstrip([spacer(), rescan.el, add.el]).w(Len::Pct(100.)));
    let (path, found) = &app.snapshot_folder;
    let (said, tip) = match found {
        Some(true) => (
            path.rsplit(['/', '\\'])
                .find(|s| !s.is_empty())
                .unwrap_or(path)
                .to_owned(),
            path.clone(),
        ),
        Some(false) => ("Not found".to_owned(), format!("Not found: {path}")),
        None => (
            "Not set".to_owned(),
            "Choose the User Content folder Kontakt saves snapshots in".to_owned(),
        ),
    };
    rows.push(line(
        "Kontakt snapshots",
        hstrip([dim(said).tip(tip).lines(1).min_w(0), choose.el]),
    ));
    group("Library", rows)
}

fn interface(
    ui: &mut Ui,
    app: &mut App,
    out: &mut Vec<Action>,
    floating: &mut Option<El>,
) -> Vec<El> {
    let labels: Vec<String> = SCALES.iter().map(|s| format!("{s}%")).collect();
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let percent = if app.view.scale == 0 {
        100
    } else {
        app.view.scale
    };
    let at = SCALES.iter().position(|&s| s == percent);
    let current = at.and_then(|n| refs.get(n)).copied().unwrap_or("100%");
    let (size_el, size_changed) = setting_dropdown(
        ui,
        &mut app.view.menu,
        floating,
        "scale",
        current,
        "Interface scale",
        &refs,
        at,
    );
    if let Some(&s) = size_changed.and_then(|n| SCALES.get(n)) {
        app.view.scale = s;
        out.push(Action::Scale(s));
    }
    let face_labels = super::FACE_SCALE_MENU.map(|(_, l)| l);
    let face_at = super::FACE_SCALE_MENU
        .iter()
        .position(|&(idx, _)| idx == app.view.face_scale);
    let face_current = face_at
        .and_then(|p| face_labels.get(p).copied())
        .unwrap_or("Fit");
    let (face_el, face_changed) = setting_dropdown(
        ui,
        &mut app.view.menu,
        floating,
        "face-scale",
        face_current,
        "How large a library's own view is drawn",
        &face_labels,
        face_at,
    );
    if let Some(&(idx, _)) = face_changed.and_then(|n| super::FACE_SCALE_MENU.get(n)) {
        app.view.face_scale = idx;
    }
    let at = Presentation::ALL
        .iter()
        .position(|l| *l == app.view.face_look);
    let (look_el, look_changed) = setting_dropdown(
        ui,
        &mut app.view.menu,
        floating,
        "face-look",
        at.and_then(|a| Presentation::LABELS.get(a))
            .copied()
            .unwrap_or("Original"),
        "How a library's view is drawn, unless its part chose",
        &Presentation::LABELS,
        at,
    );
    if let Some(&l) = look_changed.and_then(|a| Presentation::ALL.get(a)) {
        app.view.face_look = l;
    }
    vec![
        line("Interface scale", size_el),
        line("Library view size", face_el),
        line("Library look", look_el),
    ]
}

fn appearance(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
    floating: &mut Option<El>,
) -> Vec<El> {
    let before = app.look;
    let mut look = before;
    let names: Vec<&str> = Look::PRESETS.iter().map(|(n, _)| *n).collect();
    let at = Look::PRESETS.iter().position(|(_, l)| *l == look);
    let (preset_el, preset_changed) = setting_dropdown(
        ui,
        &mut app.view.menu,
        floating,
        "theme-preset",
        at.and_then(|a| names.get(a)).copied().unwrap_or("Custom"),
        "A ready-made set of colours",
        &names,
        at,
    );
    if let Some(&(_, l)) = preset_changed.and_then(|n| Look::PRESETS.get(n)) {
        look = l;
    }
    let mut tint = f64::from(look.tint());
    let tint_pct = format!("{:.0}%", (tint * 100.0).round());
    let slider_ctrl = kit::slider(
        ui,
        "theme-tint",
        "How far the greys lean toward the accent",
        &mut tint,
        0.0..=1.0,
        0.,
        (TEXT * 10., CONTROL),
    );
    if slider_ctrl.changed {
        look = look.with_tint(tint as f32);
    }
    let tint_well = kit::container::well(t, [slider_ctrl.el])
        .pad(0.0)
        .h(CONTROL)
        .shrink(0);
    let tint_readout = mono_cap(tint_pct).reserve("100%").lines(1).shrink(0);
    let reset = button(ui, "theme-reset", "Reset", false);
    if reset.changed {
        look = Look::GRAPHITE;
    }
    let mut rows = vec![
        line("Theme", hstrip([preset_el, reset.el])),
        line("Tint", htight([tint_well, tint_readout])),
    ];
    for (key, label_text) in TOKENS {
        let id = format!("theme-{key}");
        let Some(mut color) = look.get(key) else {
            continue;
        };
        let was_open = app.view.menu.as_deref() == Some(id.as_str());
        let (swatch, clicked) = color_swatch(ui, t, &id, color, was_open);
        let mut open = if clicked { !was_open } else { was_open };
        let (pop, changed) = color_picker_popup(ui, t, &id, &id, &mut open, &mut color);
        if changed {
            look.set(key, color);
        }
        if open {
            app.view.menu = Some(id);
            *floating = Some(pop.w(CONTROL * 10.));
        } else if was_open {
            app.view.menu = None;
        }
        rows.push(line(label_text, swatch));
    }
    if look != before {
        app.look = look;
        look.sync(ui);
        out.push(Action::Theme(look.tokens()));
    }
    rows
}

fn switch_toggle(ui: &mut Ui, id: &str, label_text: &str, name: &str, on: bool) -> (El, bool) {
    let mut v = BoolVal::new(id, name, on);
    let el = morf_kit_controls::toggle(ui, &kontra_design::kit(), &mut v)
        .label(label_text)
        .style(morf_kit_controls::ToggleStyle::neutral())
        .w(CONTROL * 2.0)
        .el()
        .tip(name.to_owned())
        .shrink(0);
    (el, v.changed)
}

fn midi(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let on = |b: bool| if b { "On" } else { "Off" };
    let (thru_el, thru_hit) = switch_toggle(
        ui,
        "settings-thru",
        on(app.midi_thru),
        "Pass MIDI through to the host",
        app.midi_thru,
    );
    if thru_hit {
        app.midi_thru = !app.midi_thru;
        out.push(Action::MidiThru(app.midi_thru));
    }
    let (next_el, next_hit) = switch_toggle(
        ui,
        "settings-next-channel",
        on(app.next_channel),
        "A new part listens on the lowest MIDI channel no other part has",
        app.next_channel,
    );
    let (own_el, own_hit) = switch_toggle(
        ui,
        "settings-own-output",
        on(app.own_output),
        "A new part plays into its own output pair",
        app.own_output,
    );
    if next_hit || own_hit {
        app.next_channel ^= next_hit;
        app.own_output ^= own_hit;
        out.push(Action::NewParts {
            next_channel: app.next_channel,
            own_output: app.own_output,
        });
    }
    group(
        "MIDI & Output",
        vec![
            line("MIDI thru", thru_el),
            line("New parts: next free channel", next_el),
            line("New parts: own output", own_el),
        ],
    )
}

/// One release in the changelog: its heading and its lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub heading: String,
    pub lines: Vec<String>,
}

/// CHANGELOG.md's releases in file order (newest first).
#[must_use]
pub fn changelog(text: &str) -> Vec<Release> {
    morf_kit_shell::parse_changelog(text)
        .into_iter()
        .map(|r| Release {
            heading: r.heading,
            lines: r.lines,
        })
        .collect()
}

fn activity_items(app: &App) -> Vec<ActivityItem> {
    let source: Box<dyn Iterator<Item = &String>> = if app.view.report_developer {
        Box::new(app.report.iter().chain(app.report_latent.iter()))
    } else {
        Box::new(app.report.iter())
    };
    source
        .enumerate()
        .map(|(idx, line)| {
            let severity = if line.starts_with("[Broken]") || line.contains("Error") {
                ActivitySeverity::Error
            } else if line.starts_with("[Audible]") || line.starts_with("[Cosmetic]") {
                ActivitySeverity::Warning
            } else {
                ActivitySeverity::Info
            };
            ActivityItem {
                timestamp: format!("#{:>2}", idx + 1),
                severity,
                message: line.lines().next().unwrap_or_default().to_owned(),
            }
        })
        .collect()
}

/// Copies what [`page`] reads from `src`, and nothing large: no parts, libraries or artwork.
pub fn mirror(dst: &mut App, src: &App) {
    if dst.folders != src.folders {
        dst.folders.clone_from(&src.folders);
    }
    if dst.snapshot_folder != src.snapshot_folder {
        dst.snapshot_folder.clone_from(&src.snapshot_folder);
    }
    dst.midi_thru = src.midi_thru;
    dst.next_channel = src.next_channel;
    dst.own_output = src.own_output;
    dst.view.scale = src.view.scale;
    dst.view.face_scale = src.view.face_scale;
    dst.view.face_look = src.view.face_look;
    dst.view.report_developer = src.view.report_developer;
    dst.look = src.look;
    dst.build = src.build;
    dst.stats = src.stats;
    dst.perf = src.perf;
    if dst.report != src.report {
        dst.report.clone_from(&src.report);
    }
    if dst.report_latent != src.report_latent {
        dst.report_latent.clone_from(&src.report_latent);
    }
}

/// What `modal` shows. `parts` is how many parts are loaded: a [`mirror`] does not have them.
pub fn page(
    ui: &mut Ui,
    app: &mut App,
    parts: usize,
    modal: ShellModal,
    out: &mut Vec<Action>,
) -> ShellPage<'static> {
    kontra_design::with_look(app.look, || {
        app.look.sync(ui);
        if ui.keys().iter().any(|k| k.key == Key::Escape) && app.view.menu.take().is_some() {
            morf_kit::behavior::consume_escape(ui);
        }
        match modal {
            ShellModal::Settings => settings(ui, app, out).into(),
            ShellModal::Diagnostics => {
                // The full report takes the place of the short one the panel copies.
                if activated(ui, "diagnostics.panel.copy_sysinfo") {
                    out.push(Action::CopyDiagnostics);
                }
                diagnostics(app, parts).into()
            }
            _ => about(app).into(),
        }
    })
}

fn about(app: &App) -> AboutModal {
    let build = &app.build;
    // The box leaves out a fact that this build does not know.
    matari::about_unlisted("KONTRA", build.version, ABOUT_TAGLINE)
        .revision(build.revision)
        .built_at(build.built)
        .target(build.target)
        .formats(build.formats)
        .link("GitHub", REPO_URL)
        .changelog(build.changelog)
        .full_changelog_url(CHANGELOG_URL)
}

fn diagnostics(app: &App, parts: usize) -> DiagnosticsModal<'static> {
    let (build, perf) = (&app.build, &app.perf);
    let voices = if perf.blocks > 0 {
        perf.voices
    } else {
        app.stats.voices
    };
    DiagnosticsModal::new("Diagnostics", None, Cow::Owned(activity_items(app)))
        .id("diagnostics.panel")
        .card_id("diagnostics")
        .sys_info(format!(
            "KONTRA {} ({}) | {} | {} | Parts: {parts} | RAM: {} MB",
            build.version, build.revision, build.target, build.formats, app.stats.ram_mb,
        ))
        .metrics(DiagnosticsMetrics {
            cpu_pct: Some(perf.total_cpu_pct),
            peak_pct: Some(perf.peak_cpu_pct),
            voices: Some(voices),
            xruns: Some(perf.xrun_count),
            ..DiagnosticsMetrics::default()
        })
        .report_target(ReportTarget::GitHubIssue {
            repo_url: REPO_URL.into(),
            label: Some("Open Issue".into()),
        })
}

/// The open surface over the editor.
pub(super) fn surface(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> Option<El> {
    let mut shell = std::mem::take(&mut app.shell);
    shell.settings.common.ui_scale_choices.clear();
    let parts = app.parts.len();
    let t = app.look.kit();
    let el = shell.show(ui, &t, |ui, modal| page(ui, app, parts, modal, out));
    app.shell = shell;
    el
}

/// The open preset sheet: Save, Rename or Delete.
pub(super) fn sheet(ui: &mut Ui, app: &mut App, which: Sheet, out: &mut Vec<Action>) -> El {
    let had_menu = app.view.menu.is_some();
    let (Sheet::SavePreset(n) | Sheet::RenamePreset(n) | Sheet::DeletePreset(n)) = which;
    let (title, content) = super::preset::sheet(ui, app, n, which, out);
    let r = kit::sheet(ui, "sheet", title, content);
    if r.changed && (!had_menu || activated(ui, "sheet-close")) {
        app.view.sheet = None;
    }
    r.el
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changelog_reads_releases_newest_first() {
        let text = "# Changelog\n\nIntro\n- not a release line\n\n## 0.6.24 (unreleased)\n\n- About shows [the build](https://x/1)\n- **Bold** `code`\n  wrapped on\n\n## 0.6.23 — 2026-11-24\n\n- kontra: fix (#144)\n";
        let r = changelog(text);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].heading, "0.6.24 (unreleased)");
        assert_eq!(
            r[0].lines,
            ["About shows the build", "Bold code wrapped on"]
        );
        assert_eq!(r[1].heading, "0.6.23 — 2026-11-24");
        assert_eq!(r[1].lines, ["kontra: fix (#144)"]);
    }
}
