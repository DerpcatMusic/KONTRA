//! What Settings, About and Diagnostics show. [`morf_kit_shell::Shell`] runs them.

use std::borrow::Cow;

use kontra_design::ui::{self, Plane, PressTone, TextSize, TextTone};
use kontra_design::{
    Icon, Response, a11y_role, activated, color_picker_popup, color_swatch, hstrip, htight,
    scrim_backdrop, vhair,
};
use morf::prelude::*;
use morf_kit_overlay::{FilePathAction, FilePathMenuActions, file_path_menu};
use morf_kit_shell::{
    AboutModal, ActivityItem, ActivitySeverity, DiagnosticsMetrics, DiagnosticsModal, ReportTarget,
    SettingsSpec, ShellModal, ShellPage, settings_row, settings_toggle,
};

use super::{Action, App, Presentation, SCALES, Sheet};
use crate::theme::{CONTROL, INSET, Look, SPACE, TEXT, TIGHT, TOKENS};

#[cfg(not(feature = "compat"))]
const REPO_URL: &str = "https://github.com/Matari-Audio/kontra-core";
#[cfg(feature = "compat")]
const REPO_URL: &str = "https://github.com/DerpcatMusic/KONTRA";

#[cfg(not(feature = "compat"))]
const CHANGELOG_URL: &str = "https://github.com/Matari-Audio/kontra-core/blob/main/CHANGELOG.md";
#[cfg(feature = "compat")]
const CHANGELOG_URL: &str = "https://github.com/DerpcatMusic/KONTRA/blob/main/CHANGELOG.md";

#[cfg(feature = "compat")]
const ABOUT_TAGLINE: &str =
    "Independent sampler by DerpcatMusic for Kontakt, UVI and SFZ libraries.";
#[cfg(not(feature = "compat"))]
const ABOUT_TAGLINE: &str = "Open-source Matari Audio sampler for .kontra, SFZ, DecentSampler, SoundFont, and Hydrogen instruments.";

#[cfg(feature = "compat")]
const SNAPSHOT_FOLDER_LABEL: &str = "Kontakt Snapshots";
#[cfg(not(feature = "compat"))]
const SNAPSHOT_FOLDER_LABEL: &str = "Snapshots";

#[cfg(feature = "compat")]
const SNAPSHOT_FOLDER_TIP: &str = "Choose the User Content folder Kontakt saves snapshots in";
#[cfg(not(feature = "compat"))]
const SNAPSHOT_FOLDER_TIP: &str = "Choose the folder where instrument snapshots are saved";

#[allow(clippy::too_many_arguments)]
fn setting_dropdown(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    menu: &mut Option<String>,
    floating: &mut Option<El>,
    id: &str,
    current: &str,
    tip: &str,
    items: &[&str],
    at: Option<usize>,
) -> (El, Option<usize>) {
    let (el, pop, changed) =
        super::dropdown_floating(ui, t, menu, id, (None, current, tip), items, at);
    if pop.is_some() {
        *floating = pop;
    }
    (el, changed)
}

#[derive(Default)]
struct ActiveSettingsTab(usize);

fn settings<'a>(ui: &mut Ui, app: &'a mut App, out: &'a mut Vec<Action>) -> SettingsSpec<'a> {
    let t = app.look.kit();
    let tab = {
        let next = if activated(ui, "settings.tab.common") {
            Some(0)
        } else if activated(ui, "settings.tab.library") {
            Some(1)
        } else if activated(ui, "settings.tab.midi") {
            Some(2)
        } else if app.updates.is_some() && activated(ui, "settings.tab.updates") {
            Some(3)
        } else {
            None
        };
        let slot = ui.local::<ActiveSettingsTab>("kontra.settings.tab");
        if slot.0 >= 3 + usize::from(app.updates.is_some()) {
            slot.0 = 0;
        }
        if let Some(next) = next
            && next != slot.0
        {
            slot.0 = next;
            app.view.menu = None;
        }
        slot.0
    };
    let mut popup = None;
    let mut spec = SettingsSpec::tabs("settings").links();
    if tab == 0 {
        let size_and_look = interface(ui, &t, app, out, &mut popup);
        let look_fields = appearance(ui, &t, app, out, &mut popup);
        spec =
            spec.fields(&t, "Size and look", size_and_look)
                .fields(&t, "Appearance", look_fields);
    }
    let lib_body = (tab == 1).then(|| library(ui, &t, app, out, &mut popup));
    let midi_body = (tab == 2).then(|| midi(ui, &t, app, out));
    spec = spec
        .tab("library", "Library", move |_, _| {
            lib_body.unwrap_or_else(El::empty)
        })
        .tab("midi", "MIDI & Output", move |_, _| {
            midi_body.unwrap_or_else(El::empty)
        });
    if let Some(info) = &app.updates {
        spec = spec.tab("updates", "Updates", move |ui, t| {
            let button = ui::press(
                ui,
                t,
                "updates-check",
                None,
                if info.checking {
                    "Checking…"
                } else {
                    "Check now"
                },
                PressTone::Quiet,
            );
            if button.changed && !info.checking {
                out.push(Action::CheckUpdates);
            }
            let mut rows = vec![settings_row(t, &info.status, button.el)];
            if info.available {
                let download = ui::press(
                    ui,
                    t,
                    "updates-download",
                    None,
                    "Download",
                    PressTone::Primary,
                );
                if download.changed {
                    out.push(Action::DownloadUpdate);
                }
                rows.push(settings_row(t, "Release page", download.el));
            }
            if let Some(mut on) = info.automatic {
                let (toggle, changed) = settings_toggle(
                    ui,
                    t,
                    "updates-auto",
                    "Install signed plug-in updates automatically",
                    &mut on,
                    true,
                );
                if changed {
                    out.push(Action::AutomaticUpdates(on));
                }
                rows.push(toggle);
            }
            kontra_design::container::group(t, rows)
        });
    }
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
    let add = ui::press(
        ui,
        t,
        "add-folder",
        None,
        "Add Folder\u{2026}",
        PressTone::Primary,
    );
    out.extend(add.changed.then_some(Action::AddFolder));
    let auto_detect = ui::press(
        ui,
        t,
        "auto-detect-folders",
        None,
        "Auto-Detect",
        PressTone::Quiet,
    );
    out.extend(auto_detect.changed.then_some(Action::AutoDetectFolders));
    let rescan = ui::press(ui, t, "rescan", None, "Rescan", PressTone::Quiet);
    out.extend(rescan.changed.then_some(Action::Refresh));
    let change_snap = ui::press(
        ui,
        t,
        "snapshot-folder",
        None,
        "Change\u{2026}",
        PressTone::Quiet,
    );
    out.extend(change_snap.changed.then_some(Action::ChooseSnapshotFolder));
    let reset_snap = ui::press(
        ui,
        t,
        "snapshot-folder-reset",
        None,
        "Reset",
        PressTone::Quiet,
    );
    out.extend(reset_snap.changed.then_some(Action::ClearSnapshotFolder));

    let menu_t = ui::menu(t);
    let mut folder_rows = Vec::new();
    for (n, f) in app.folders.iter().enumerate() {
        let replace = ui::press(
            ui,
            t,
            format!("folder-replace-{n}"),
            None,
            "Change\u{2026}",
            PressTone::Quiet,
        );
        out.extend(replace.changed.then_some(Action::ReplaceFolder(n)));

        let open_btn = ui::press(
            ui,
            t,
            format!("folder-open-{n}"),
            None,
            "Open",
            PressTone::Quiet,
        );
        if open_btn.changed {
            out.push(Action::RevealPath(f.path.clone()));
        }

        let menu_id = format!("folder-actions-{n}");
        let was_open = app.view.menu.as_deref() == Some(menu_id.as_str());
        let actions_btn = ui::press(
            ui,
            t,
            &menu_id,
            Some(Icon::Menu),
            "Folder actions",
            if was_open {
                PressTone::Primary
            } else {
                PressTone::Quiet
            },
        );
        let mut open = if actions_btn.changed {
            !was_open
        } else {
            was_open
        };
        let (pop, picked) =
            file_path_menu(ui, &menu_t, &menu_id, &mut open, FilePathMenuActions::all());
        if let Some(action) = picked {
            match action {
                FilePathAction::RevealInFileManager => out.push(Action::RevealPath(f.path.clone())),
                FilePathAction::CopyPath => ui.set_clipboard(f.path.clone()),
            }
        }
        if open {
            app.view.menu = Some(menu_id);
            *floating = Some(ui::frame_menu(t, pop));
        } else if app.view.menu.as_deref() == Some(menu_id.as_str()) {
            app.view.menu = None;
        }
        let remove = ui::press(
            ui,
            t,
            format!("folder-remove-{n}"),
            Some(Icon::Close),
            if f.auto {
                "Hide this auto-detected folder"
            } else {
                "Remove this folder"
            },
            PressTone::Quiet,
        );
        out.extend(remove.changed.then_some(Action::RemoveFolder(n)));
        let controls = htight([replace.el, open_btn.el, actions_btn.el, remove.el]).shrink(0);
        folder_rows.push(
            ui::region(
                t,
                Plane::Panel,
                super::browser::scan_folder(t, f, Some(controls)).pad((SPACE, TIGHT)),
            )
            .id(format!("folder-{n}")),
        );
    }
    if app.folders.is_empty() {
        folder_rows.push(
            ui::text(
                t,
                "No library folders yet — click Add Folder\u{2026} or Auto-Detect.",
                TextSize::Caption,
                TextTone::Secondary,
            )
            .pad((SPACE, TIGHT)),
        );
    }
    let folder_list = ui::region(
        t,
        Plane::Well,
        vhair(folder_rows).align(Align::Stretch).pad(SPACE * 0.5),
    )
    .align(Align::Stretch)
    .id("settings-folder-list");

    let mut rows = vec![hstrip([add.el, auto_detect.el, rescan.el, spacer()]).w(Len::Pct(100.))];
    if let Some(scan) = app.scan.as_ref() {
        rows.push(super::browser::scan_progress_strip(
            ui,
            t,
            scan,
            "settings-scan-cancel",
            out,
        ));
    }
    rows.push(folder_list);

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
            "Default / Not set".to_owned(),
            SNAPSHOT_FOLDER_TIP.to_owned(),
        ),
    };
    rows.push(settings_row(
        t,
        SNAPSHOT_FOLDER_LABEL,
        hstrip([
            ui::text(t, said, TextSize::Caption, TextTone::Secondary).tip(tip),
            change_snap.el,
            reset_snap.el,
        ]),
    ));
    kontra_design::container::group(t, rows)
}

fn interface(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
    floating: &mut Option<El>,
) -> Vec<(&'static str, El)> {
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
        t,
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
        t,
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
        t,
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
        ("Interface scale", size_el),
        ("Library view size", face_el),
        ("Library look", look_el),
    ]
}

fn appearance(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
    floating: &mut Option<El>,
) -> Vec<(&'static str, El)> {
    let before = app.look;
    let mut look = before;
    let names: Vec<&str> = Look::PRESETS.iter().map(|(n, _)| *n).collect();
    let at = Look::PRESETS.iter().position(|(_, l)| *l == look);
    let (preset_el, preset_changed) = setting_dropdown(
        ui,
        t,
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
    let slider_ctrl = kontra_design::slider(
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
    let tint_well = ui::region(t, Plane::Well, slider_ctrl.el)
        .h(CONTROL)
        .shrink(0);
    let tint_readout = ui::num(t, tint_pct, "100%");
    let reset = ui::press(ui, t, "theme-reset", None, "Reset", PressTone::Quiet);
    if reset.changed {
        look = Look::GRAPHITE;
    }
    let mut rows = vec![
        ("Theme", hstrip([preset_el, reset.el])),
        ("Tint", htight([tint_well, tint_readout])),
    ];
    let menu_t = ui::menu(t);
    for (key, label_text) in TOKENS {
        let id = format!("theme-{key}");
        let Some(mut color) = look.get(key) else {
            continue;
        };
        let was_open = app.view.menu.as_deref() == Some(id.as_str());
        let (swatch, clicked) = color_swatch(ui, t, &id, color, was_open);
        let mut open = if clicked { !was_open } else { was_open };
        let (pop, changed) = color_picker_popup(ui, &menu_t, &id, &id, &mut open, &mut color);
        if changed {
            look.set(key, color);
        }
        if open {
            app.view.menu = Some(id);
            *floating = Some(ui::framed(t, pop.w(CONTROL * 10.)));
        } else if was_open {
            app.view.menu = None;
        }
        rows.push((label_text, swatch));
    }
    if look != before {
        app.look = look;
        look.sync(ui);
        let tokens = if preset_changed.is_some() || reset.changed {
            look.tokens()
        } else {
            let prev = before.tokens();
            look.tokens()
                .into_iter()
                .filter(|(k, v)| prev.get(k) != Some(v))
                .collect()
        };
        if !tokens.is_empty() {
            out.push(Action::Theme(tokens));
        }
    }
    rows
}

fn midi(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App, out: &mut Vec<Action>) -> El {
    let (thru_el, thru_hit) = settings_toggle(
        ui,
        t,
        "settings-thru",
        "MIDI thru",
        &mut app.midi_thru,
        false,
    );
    if thru_hit {
        out.push(Action::MidiThru(app.midi_thru));
    }
    let (next_el, next_hit) = settings_toggle(
        ui,
        t,
        "settings-next-channel",
        "New parts: next free channel",
        &mut app.next_channel,
        false,
    );
    let (own_el, own_hit) = settings_toggle(
        ui,
        t,
        "settings-own-output",
        "New parts: own output",
        &mut app.own_output,
        false,
    );
    if next_hit || own_hit {
        out.push(Action::NewParts {
            next_channel: app.next_channel,
            own_output: app.own_output,
        });
    }
    kontra_design::container::group(
        t,
        [
            thru_el.tip("Pass MIDI through to the host"),
            next_el.tip("A new part listens on the lowest MIDI channel no other part has"),
            own_el.tip("A new part plays into its own output pair"),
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
                message: app
                    .report_line(line)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
            }
        })
        .collect()
}

/// Copies what [`page`] reads from `src`, and nothing large: no parts, libraries or artwork.
pub fn mirror(dst: &mut App, src: &App) {
    if dst.folders != src.folders {
        dst.folders.clone_from(&src.folders);
    }
    if dst.scan != src.scan {
        dst.scan.clone_from(&src.scan);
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
    dst.report_repeats.clone_from(&src.report_repeats);
    dst.report_omitted = src.report_omitted;
    if dst.report_latent != src.report_latent {
        dst.report_latent.clone_from(&src.report_latent);
    }
}

/// What `modal` shows. `parts` is how many parts are loaded: a [`mirror`] does not have them.
pub fn page<'a>(
    ui: &mut Ui,
    app: &'a mut App,
    parts: usize,
    modal: ShellModal,
    out: &'a mut Vec<Action>,
) -> ShellPage<'a> {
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

#[cfg(feature = "compat")]
const BRAND_NAME: &str = "KONTRA";
#[cfg(not(feature = "compat"))]
const BRAND_NAME: &str = "KONTRA Core";

fn about(app: &App) -> AboutModal {
    let build = &app.build;
    // The box leaves out a fact that this build does not know.
    #[cfg(not(feature = "compat"))]
    let page = morf_kit_shell::matari::about_unlisted(BRAND_NAME, build.version, ABOUT_TAGLINE);
    #[cfg(feature = "compat")]
    let page = AboutModal::new(BRAND_NAME, build.version, ABOUT_TAGLINE)
        .link("Website", "https://derpcatmusic.github.io/KONTRA/")
        .link("Updates", format!("{REPO_URL}/releases/latest"))
        .link("Support", format!("{REPO_URL}/issues"));
    // Local Core builds share the source tree, but only the exported Core
    // changelog describes that distribution. Always keep its own full link.
    #[cfg(not(feature = "compat"))]
    let page = if build.changelog.contains("github.com/DerpcatMusic/KONTRA") {
        page.changelog(format!(
            "## {}\n\n- See Full changelog for KONTRA Core releases.",
            build.version
        ))
    } else {
        page.changelog(build.changelog)
    };
    #[cfg(feature = "compat")]
    let page = page.changelog(build.changelog);
    page.revision(build.revision)
        .built_at(build.built)
        .target(build.target)
        .formats(build.formats)
        .link("GitHub", REPO_URL)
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
            "{BRAND_NAME} {} ({}) | {} | {} | Parts: {parts} | RAM: {} MB",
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
    ui.local::<ActiveSettingsTab>("kontra.settings.tab").0 = shell.settings.active_tab;
    let parts = app.parts.len();
    let t = app.look.kit();
    let el = shell.show(ui, &ui::dialog(&t), |ui, modal| {
        page(ui, app, parts, modal, out)
    });
    app.shell = shell;
    el
}

/// Modal dialog card: `Plane::Modal` (`#262626`) body + `Plane::Shell` (`#2c2c2c`) header + 1px border.
pub(super) fn modal_sheet(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    id: &str,
    title_text: &str,
    content: El,
) -> Response<bool> {
    let close_btn = ui::press(
        ui,
        t,
        format!("{id}-close"),
        Some(Icon::Close),
        "Close",
        PressTone::Quiet,
    );
    let dismissed = ui.dismissed(&[id]) || close_btn.changed;
    let header = ui::head(
        t,
        Plane::Shell,
        ui::text(t, title_text, TextSize::Body, TextTone::Primary),
        close_btn.el,
    );
    let body = content.pad(INSET).grow(1.0).min_h(0);
    let card = ui::region(t, Plane::Modal, ui::down(t, [header, body]))
        .w(TEXT * 36.0)
        .max_w(CONTROL * 26.0)
        .max_h(CONTROL * 24.0)
        .clip()
        .a11y(a11y_role(title_text, "dialog", None))
        .id(id);
    Response {
        changed: dismissed,
        el: card,
    }
}

/// The open preset sheet: Save, Rename or Delete.
pub(super) fn sheet(ui: &mut Ui, app: &mut App, which: Sheet, out: &mut Vec<Action>) -> El {
    let t = app.look.kit();
    let had_menu = app.view.menu.is_some();
    let (Sheet::SavePreset(n) | Sheet::RenamePreset(n) | Sheet::DeletePreset(n)) = which;
    let (title, content) = super::preset::sheet(ui, app, n, which, out);
    let r = modal_sheet(ui, &t, "sheet", title, content);
    if r.changed && (!had_menu || activated(ui, "sheet-close")) {
        app.view.sheet = None;
    }
    scrim_backdrop(r.el)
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
