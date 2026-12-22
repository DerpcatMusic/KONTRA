//! The sheets: Settings (library folders, interface, appearance, MIDI, privacy),
//! About (the build and the changelog), and Diagnostics — coordinated via
//! [`morf_kit_shell::PluginShellOverlay`] and [`morf_kit_shell`].

use morf::prelude::*;
use morf_kit_overlay::{FilePathAction, FilePathMenuActions, clamped_modal_bounds, file_path_menu};
pub use morf_kit_shell::OVERLAY_SCRIM_ID;

use morf_kit_shell::{
    AboutBrand, AboutLink, AboutSpec, ActivityItem, ActivitySeverity, BuildInfo, DiagnosticsAction,
    DiagnosticsMetrics, DiagnosticsSpec, ReportTarget, SettingsLayout, SettingsSpec, SettingsTab,
    ShellModal, about_modal, diagnostics_opt_out_row, diagnostics_panel, modal_card,
    settings_panel,
};

use super::{Action, App, Presentation, SCALES, Sheet};
use crate::kit::{
    self, Icon, button, color_box, dialog_frame, dim, hstrip, htight, icon_button, latch, mono_cap,
    rule, txt, vgroup,
};
use crate::theme::{self, CONTROL, HAIR, INSET, Look, SPACE, TEXT, TIGHT, TOKENS};
use kontra_design::{a11y_button, activated};

const REPO_URL: &str = "https://github.com/DerpcatMusic/KONTRA";
const CHANGELOG_URL: &str = "https://github.com/DerpcatMusic/KONTRA/blob/main/CHANGELOG.md";
const BRAND_URL: &str = "https://github.com/Matari-Audio";

fn line(label_text: &str, control: El) -> El {
    hstrip([
        txt(label_text)
            .text_size(TEXT + HAIR)
            .lines(1)
            .min_w(0)
            .grow(1),
        control,
    ])
    .min_h(CONTROL)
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

fn modal_bounds(ui: &Ui, pref: (f32, f32), min: (f32, f32)) -> (f32, f32) {
    let (w, h) = ui.viewport().host_logical;
    let vp = if w > 0.0 && h > 0.0 { (w, h) } else { pref };
    clamped_modal_bounds(vp, pref, min, INSET)
}

const fn modal_for_sheet(sheet: Sheet) -> Option<ShellModal> {
    match sheet {
        Sheet::Settings => Some(ShellModal::Settings),
        Sheet::About => Some(ShellModal::About),
        Sheet::Diagnostics => Some(ShellModal::Diagnostics),
        Sheet::SavePreset(_) | Sheet::RenamePreset(_) | Sheet::DeletePreset(_) => None,
    }
}

fn settings_body(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
    floating: &mut Option<El>,
) -> El {
    let left = vgroup([
        library(ui, t, app, out, floating),
        rule(),
        midi(ui, app, out),
        rule(),
        privacy(ui, t, app, out),
        rule(),
        about(ui, app),
    ])
    .flex(1)
    .min_w(0);
    let right = vgroup([
        interface(ui, app, out, floating),
        rule(),
        appearance(ui, app, out, floating),
    ])
    .flex(1)
    .min_w(0);
    hstrip([left, kit::vrule(), right])
        .align(Align::Stretch)
        .pad(kit::edges(0., SPACE * 1.5, 0., 0.))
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
    let mut rows = Vec::new();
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
        rows.push(super::browser::scan_folder(f, Some(controls)).id(format!("folder-{n}")));
    }
    if app.folders.is_empty() {
        rows.push(dim("No folders yet"));
    }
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

fn interface(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>, floating: &mut Option<El>) -> El {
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
    group(
        "Interface",
        vec![
            line("Interface scale", size_el),
            line("Library view size", face_el),
            line("Library look", look_el),
        ],
    )
}

fn appearance(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>, floating: &mut Option<El>) -> El {
    let before = theme::look();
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
    let slider = kit::slider(
        ui,
        "theme-tint",
        "How far the greys lean toward the accent",
        &mut tint,
        0.0..=1.0,
        0.,
        (TEXT * 10., CONTROL * 0.8),
    );
    if slider.changed {
        look = look.with_tint(tint as f32);
    }
    let reset = button(ui, "theme-reset", "Reset", false);
    if reset.changed {
        look = Look::GRAPHITE;
    }
    let mut rows = vec![
        line("Theme", hstrip([preset_el, reset.el])),
        line("Tint", slider.el),
    ];
    for (key, label_text) in TOKENS {
        let id = format!("theme-{key}");
        let Some(mut color) = look.get(key) else {
            continue;
        };
        let hit = activated(ui, id.as_str());
        let open = kit::toggle(ui, &mut app.view.menu, &id, hit);
        let swatch = htight([
            color_box(TEXT, TEXT, color),
            mono_cap(theme::hex(color)).lines(1),
        ])
        .pad((TIGHT * 1.5, 0.0))
        .h(CONTROL * 0.9)
        .focusable()
        .cursor(Cursor::Pointer)
        .a11y(a11y_button(format!("{label_text} colour")))
        .id(id.clone());
        if open {
            let picker = kontra_design::color_picker(ui, &id, &mut color);
            if picker.changed {
                look.set(key, color);
            }
            *floating = Some(kit::popup(ui, &id, picker.el));
        }
        rows.push(line(label_text, swatch));
    }
    if look != before {
        theme::set_look(look);
        theme::sync(ui);
        out.push(Action::Theme(look.tokens()));
    }
    group("Appearance", rows)
}

fn midi(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let on = |b: bool| if b { "On" } else { "Off" };
    let thru = latch(
        ui,
        "settings-thru",
        on(app.midi_thru),
        "Pass MIDI through to the host",
        app.midi_thru,
    );
    if thru.changed {
        app.midi_thru = !app.midi_thru;
        out.push(Action::MidiThru(app.midi_thru));
    }
    let next = latch(
        ui,
        "settings-next-channel",
        on(app.next_channel),
        "A new part listens on the lowest MIDI channel no other part has",
        app.next_channel,
    );
    let own = latch(
        ui,
        "settings-own-output",
        on(app.own_output),
        "A new part plays into its own output pair",
        app.own_output,
    );
    if next.changed || own.changed {
        app.next_channel ^= next.changed;
        app.own_output ^= own.changed;
        out.push(Action::NewParts {
            next_channel: app.next_channel,
            own_output: app.own_output,
        });
    }
    group(
        "MIDI & Output",
        vec![
            line("MIDI thru", thru.el),
            line("New parts: next free channel", next.el),
            line("New parts: own output", own.el),
        ],
    )
}

fn privacy(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App, out: &mut Vec<Action>) -> El {
    let (diag_row, diag_toggled) = diagnostics_opt_out_row(
        ui,
        t,
        "settings-diagnostics-opt-out",
        &mut app.settings_state.common.diagnostics_opt_in,
    );
    if let Some(enabled) = diag_toggled {
        out.push(Action::DiagnosticsEnabled(enabled));
    }
    group("Privacy", vec![diag_row])
}

fn about(ui: &mut Ui, app: &mut App) -> El {
    let open = button(ui, "settings-about", "About KONTRA…", false);
    if open.changed {
        app.view.sheet = Some(Sheet::About);
    }
    let diag = button(ui, "settings-diagnostics", "Diagnostics…", false);
    if diag.changed {
        app.view.sheet = Some(Sheet::Diagnostics);
    }
    group(
        "About & diagnostics",
        vec![
            hstrip([
                mono_cap(format!(
                    "KONTRA {} · {}",
                    app.build.version, app.build.revision
                ))
                .lines(1)
                .min_w(0)
                .grow(1),
                htight([diag.el, open.el]),
            ])
            .min_h(CONTROL),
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

/// Output produced by [`popup_view`] for a native OS floating popup window.
#[derive(Debug)]
pub struct PopupOutput {
    pub el: El,
    pub actions: Vec<Action>,
    pub close_requested: bool,
    pub next_sheet: Option<Sheet>,
}

/// Copies only the host-owned state read by `Settings`, `About`, and `Diagnostics`
/// into a lightweight popup `App` mirror without cloning parts, libraries, or artwork
/// and without clobbering popup-owned menu/scroll/copy-latch state.
pub fn sync_popup_app(dst: &mut App, src: &App) {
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
    dst.build = src.build;
    dst.stats = src.stats;
    dst.perf = src.perf;
    if dst.report != src.report {
        dst.report.clone_from(&src.report);
    }
    if dst.report_latent != src.report_latent {
        dst.report_latent.clone_from(&src.report_latent);
    }
    dst.settings_state.common.diagnostics_opt_in = src.settings_state.common.diagnostics_opt_in;
}

/// Renders `Settings`, `About`, or `Diagnostics` for a native OS floating popup window
/// (no scrim, no duplicate Settings title bar since the OS window title bar names it).
pub fn popup_view(ui: &mut Ui, app: &mut App, part_count: usize, sheet: Sheet) -> PopupOutput {
    let mut actions = Vec::new();
    let mut floating = None;
    let mut close_requested = false;
    let t = kontra_design::kit();
    app.view.sheet = Some(sheet);

    let esc = ui.shortcuts().iter().any(|k| k.key == Key::Escape);
    if esc {
        if app.view.menu.take().is_some() {
            app.view.esc_consumed = true;
        } else {
            close_requested = true;
        }
    }

    let body = match sheet {
        Sheet::Settings => {
            let inner = settings_body(ui, &t, app, &mut actions, &mut floating);
            col![inner]
                .align(Align::Stretch)
                .scroll()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .id("settings.native.body")
        }
        Sheet::About => {
            let opt = |s: &str| (!s.is_empty()).then(|| s.into());
            let build = BuildInfo {
                app_name: "KONTRA".into(),
                version: app.build.version.into(),
                revision: opt(app.build.revision),
                built_at: opt(app.build.built),
                target: opt(app.build.target),
                formats: opt(app.build.formats),
                edition: None,
            };
            let brand = AboutBrand {
                name: "Matari Audio".into(),
                tagline: None,
                url: Some(BRAND_URL.into()),
            };
            let links = [AboutLink {
                label: "GitHub".into(),
                url: REPO_URL.into(),
            }];
            let res = about_modal(
                ui,
                &t,
                &mut app.about_state,
                AboutSpec {
                    id: "about",
                    build: &build,
                    summary: Some(
                        "One engine that plays Kontakt, UVI and SFZ libraries as they were written.",
                    ),
                    changelog_md: Some(app.build.changelog),
                    full_changelog_url: Some(CHANGELOG_URL),
                    brand: Some(&brand),
                    links: &links,
                    logo: None,
                },
            );
            if let Some(url) = res.open_url {
                actions.push(Action::OpenUrl(url));
            }
            if !res.open {
                close_requested = true;
            }
            res.el.w(Len::Pct(100.0)).grow(1.0).min_w(0.0).min_h(0.0)
        }
        Sheet::Diagnostics => {
            let sys_info = format!(
                "KONTRA {} ({}) | {} | {} | Parts: {} | RAM: {} MB",
                app.build.version,
                app.build.revision,
                app.build.target,
                app.build.formats,
                part_count,
                app.stats.ram_mb,
            );
            let metrics = DiagnosticsMetrics {
                cpu_pct: Some(app.perf.total_cpu_pct),
                peak_pct: Some(app.perf.peak_cpu_pct),
                voices: Some(if app.perf.blocks > 0 {
                    app.perf.voices
                } else {
                    app.stats.voices
                }),
                xruns: Some(app.perf.xrun_count),
                ..DiagnosticsMetrics::default()
            };
            let activity = activity_items(app);
            let target = ReportTarget::GitHubIssue {
                repo_url: REPO_URL.into(),
                label: Some("Open Issue".into()),
            };
            let spec = DiagnosticsSpec {
                id: "diagnostics.panel",
                sys_info: &sys_info,
                metrics: &metrics,
                activity: &activity,
                report_target: &target,
            };
            let res = diagnostics_panel(ui, &t, &mut app.diagnostics_state, &spec);
            match res.action {
                Some(DiagnosticsAction::CopySysInfo(_)) => actions.push(Action::CopyDiagnostics),
                Some(DiagnosticsAction::OpenIssue { url, .. }) => {
                    actions.push(Action::OpenUrl(url))
                }
                Some(DiagnosticsAction::SubmitReport { .. }) | None => {}
            }
            res.el.w(Len::Pct(100.0)).grow(1.0).min_w(0.0).min_h(0.0)
        }
        Sheet::SavePreset(_) | Sheet::RenamePreset(_) | Sheet::DeletePreset(_) => El::empty(),
    };

    let next_sheet = app
        .view
        .sheet
        .filter(|&s| s != sheet && modal_for_sheet(s).is_some());
    if next_sheet.is_some() {
        app.view.menu = None;
        floating = None;
        close_requested = false;
    }

    let frame = dialog_frame(body);
    let el = match floating {
        Some(pop) => stack![frame, pop].w(Len::Pct(100.0)).h(Len::Pct(100.0)),
        None => frame,
    };

    PopupOutput {
        el,
        actions,
        close_requested,
        next_sheet,
    }
}

/// Closes any active [`morf_kit_shell::PluginShellOverlay`] modal and resets
/// `morf-kit-shell`'s internal overlay memory.
pub(super) fn close_shell(ui: &mut Ui, app: &mut App) {
    if app.view.shell.is_open() {
        app.view.shell.close();
        let t = kontra_design::kit();
        let mut shell = app.view.shell;
        let _ = shell.render_with(ui, &t, true, |_, _| (El::empty(), None, false));
        app.view.shell = shell;
    }
}

/// Renders the active `Settings`, `About`, or `Diagnostics` modal through
/// [`morf_kit_shell::PluginShellOverlay`].
pub(super) fn shell_overlay(
    ui: &mut Ui,
    app: &mut App,
    mut had_menu: bool,
    out: &mut Vec<Action>,
) -> Option<El> {
    let mut active_sheet = app.view.sheet?;
    let mut active_modal = modal_for_sheet(active_sheet)?;

    if active_modal == ShellModal::Settings {
        if activated(ui, "settings-about") {
            (active_sheet, active_modal) = (Sheet::About, ShellModal::About);
            (app.view.sheet, app.view.menu, had_menu) = (Some(active_sheet), None, false);
        } else if activated(ui, "settings-diagnostics") {
            (active_sheet, active_modal) = (Sheet::Diagnostics, ShellModal::Diagnostics);
            (app.view.sheet, app.view.menu, had_menu) = (Some(active_sheet), None, false);
        }
    }

    if app.view.shell.active() != active_modal {
        app.view.shell.open(active_modal);
    }

    let mut shell = app.view.shell;
    let t = kontra_design::kit();
    let scrim = shell.render_with(ui, &t, true, |ui, modal| {
        let mut floating = None;
        let (card, open, close_id) = match modal {
            ShellModal::Settings => {
                let body = settings_body(ui, &t, app, out, &mut floating);
                let mut spec = SettingsSpec::new("settings");
                spec.layout = SettingsLayout::ModalCard;
                spec.show_common_tab = false;
                spec.custom_tabs.push(SettingsTab::new("kontra", "Settings", body));
                let res = settings_panel(ui, &t, &mut app.settings_state, spec);
                if res.floating.is_some() {
                    floating = res.floating;
                }
                if let Some(enabled) = res.diagnostics_toggled {
                    out.push(Action::DiagnosticsEnabled(enabled));
                }
                let (cw, ch) = modal_bounds(ui, (TEXT * 62., TEXT * 46.), (TEXT * 30., TEXT * 20.));
                (res.el.max_w(cw).max_h(ch), res.open, "settings.close")
            }
            ShellModal::About => {
                let opt = |s: &str| (!s.is_empty()).then(|| s.into());
                let build = BuildInfo {
                    app_name: "KONTRA".into(),
                    version: app.build.version.into(),
                    revision: opt(app.build.revision),
                    built_at: opt(app.build.built),
                    target: opt(app.build.target),
                    formats: opt(app.build.formats),
                    edition: None,
                };
                let brand = AboutBrand { name: "Matari Audio".into(), tagline: None, url: Some(BRAND_URL.into()) };
                let links = [AboutLink { label: "GitHub".into(), url: REPO_URL.into() }];
                let res = about_modal(
                    ui,
                    &t,
                    &mut app.about_state,
                    AboutSpec {
                        id: "about",
                        build: &build,
                        summary: Some("One engine that plays Kontakt, UVI and SFZ libraries as they were written."),
                        changelog_md: Some(app.build.changelog),
                        full_changelog_url: Some(CHANGELOG_URL),
                        brand: Some(&brand),
                        links: &links,
                        logo: None,
                    },
                );
                if let Some(url) = res.open_url {
                    out.push(Action::OpenUrl(url));
                }
                let (cw, ch) = modal_bounds(ui, (TEXT * 64., TEXT * 46.), (TEXT * 30., TEXT * 20.));
                (res.el.max_w(cw).max_h(ch), res.open, "about.close")
            }
            ShellModal::Diagnostics => {
                let close = button(ui, "diagnostics.close", "Close", false);
                let sys_info = format!(
                    "KONTRA {} ({}) | {} | {} | Parts: {} | RAM: {} MB",
                    app.build.version, app.build.revision, app.build.target, app.build.formats, app.parts.len(), app.stats.ram_mb,
                );
                let metrics = DiagnosticsMetrics {
                    cpu_pct: Some(app.perf.total_cpu_pct),
                    peak_pct: Some(app.perf.peak_cpu_pct),
                    voices: Some(if app.perf.blocks > 0 { app.perf.voices } else { app.stats.voices }),
                    xruns: Some(app.perf.xrun_count),
                    ..DiagnosticsMetrics::default()
                };
                let activity = activity_items(app);
                let target = ReportTarget::GitHubIssue { repo_url: REPO_URL.into(), label: Some("Open Issue".into()) };
                let spec = DiagnosticsSpec {
                    id: "diagnostics.panel",
                    sys_info: &sys_info,
                    metrics: &metrics,
                    activity: &activity,
                    report_target: &target,
                };
                let res = diagnostics_panel(ui, &t, &mut app.diagnostics_state, &spec);
                match res.action {
                    Some(DiagnosticsAction::CopySysInfo(_)) => out.push(Action::CopyDiagnostics),
                    Some(DiagnosticsAction::OpenIssue { url, .. }) => out.push(Action::OpenUrl(url)),
                    Some(DiagnosticsAction::SubmitReport { .. }) | None => {}
                }
                let (cw, ch) = modal_bounds(ui, (TEXT * 58., TEXT * 42.), (TEXT * 28., TEXT * 18.));
                (modal_card(&t, "diagnostics", "Diagnostics", Some(close.el), res.el, cw, ch), !close.changed, "diagnostics.close")
            }
            ShellModal::None | ShellModal::License => (El::empty(), false, ""),
        };

        let keep_open = open || (had_menu && !activated(ui, close_id));
        (card, floating, keep_open)
    });
    app.view.shell = shell;

    if !app.view.shell.is_open() {
        app.view.sheet = None;
        app.view.menu = None;
    }
    scrim
}

/// The open preset dialog sheet (Save, Rename, Delete), plus any hoisted floating popup.
pub(super) fn sheet(
    ui: &mut Ui,
    app: &mut App,
    which: Sheet,
    out: &mut Vec<Action>,
) -> (El, Option<El>) {
    let had_menu = app.view.menu.is_some();
    let (title, content) = match which {
        Sheet::SavePreset(n) | Sheet::RenamePreset(n) | Sheet::DeletePreset(n) => {
            super::preset::sheet(ui, app, n, which, out)
        }
        Sheet::Settings | Sheet::About | Sheet::Diagnostics => return (El::empty(), None),
    };
    let r = kit::sheet(ui, "sheet", title, content);
    if r.changed && (!had_menu || activated(ui, "sheet-close")) {
        app.view.sheet = None;
    }
    (r.el, None)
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
