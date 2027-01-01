//! Unified Health view: global CPU profiler & diagnostics graphs, scoped per-part voice/memory/
//! zone/group telemetry (folded from `editor::profiler`), loaded instrument script health, and
//! compatibility report log.

use kontra_design::ui::{self, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{
    Icon, LookSet, Tone, Type, a11y_button, activated, edges, glyph, hstrip, htight, palette,
    section, vhair, vtight,
};
use kontra_protocol::{PERF_HISTORY_LEN, PerfSnapshot, PerfStage};
use morf::prelude::*;
use morf_kit_data::guide_line;

use super::{Action, App, Part, ScriptIssue, editor::profiler};
use crate::theme::{CONTROL, HAIR, INSET, MARK, SPACE, TEXT, TIGHT, accent, secondary, warning};
use morf_kit::{Face, label};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum HealthScope {
    #[default]
    All,
    Part(usize),
}

fn stage_color(stage: PerfStage) -> Color {
    kontra_design::stage_color(match stage {
        PerfStage::ScriptEvents => 0,
        PerfStage::ModControl => 1,
        PerfStage::VoiceRender => 2,
        PerfStage::VoiceFxFilters => 3,
        PerfStage::GroupsChains => 4,
        PerfStage::BusMasterFx => 5,
        PerfStage::HostMixOutput => 6,
    })
}

fn mono_tone(t: &morf_kit::Tokens, s: impl Into<String>, tone: Tone) -> El {
    label(t, s)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(tone)
        .el()
}

fn flat_swatch(t: &morf_kit::Tokens, color: Color) -> El {
    let mut flat = t.clone();
    flat.stroke.hairline = 0.0;
    morf_kit::swatch(&flat, color).radius(0)
}

fn counter_pill(t: &morf_kit::Tokens, label_text: &str, value: String, alert: bool) -> El {
    let val = if alert {
        mono_tone(t, value, Tone::Warning)
    } else {
        mono_tone(t, value, Tone::Ink)
    };
    ui::region(
        t,
        Plane::Control,
        htight([section(label_text), val]).pad((SPACE, TIGHT)),
    )
    .shrink(0)
}

fn history_scale_ceiling(max_pct: f32) -> f32 {
    let peak = if max_pct.is_finite() {
        max_pct.max(0.0)
    } else {
        0.0
    };
    if peak <= 8.5 {
        10.0
    } else if peak <= 22.0 {
        25.0
    } else if peak <= 45.0 {
        50.0
    } else if peak <= 95.0 {
        100.0
    } else if peak <= 120.0 {
        125.0
    } else if peak <= 145.0 {
        150.0
    } else {
        ((peak / 50.0).ceil() * 50.0).max(200.0)
    }
}

fn profiler_view(t: &morf_kit::Tokens, perf: &PerfSnapshot, fallback_voices: u32) -> El {
    let voices = if perf.blocks > 0 {
        perf.voices
    } else {
        fallback_voices
    };
    let counters = htight([
        counter_pill(
            t,
            "CPU",
            format!("{:.1}%", perf.total_cpu_pct),
            perf.total_cpu_pct >= 80.,
        ),
        counter_pill(
            t,
            "Peak",
            format!("{:.1}%", perf.peak_cpu_pct),
            perf.peak_cpu_pct >= 100.,
        ),
        counter_pill(t, "Budget", format!("{:.0} µs", perf.budget_us), false),
        counter_pill(t, "Voices", voices.to_string(), false),
        counter_pill(t, "XRUNs", perf.xrun_count.to_string(), perf.xrun_count > 0),
        counter_pill(
            t,
            "Clicks",
            format!("{} (d={:.2})", perf.click_count, perf.max_delta),
            perf.click_count > 0,
        ),
    ]);

    let sum_pct: f32 = perf.stages.iter().map(|s| s.budget_pct.max(0.)).sum();
    let scale = sum_pct.max(100.);
    let bar_segs: Vec<El> = PerfStage::ALL
        .into_iter()
        .filter_map(|stage| {
            let sp = perf.stages.get(stage.index()).copied().unwrap_or_default();
            let w_pct = (sp.budget_pct.max(0.) / scale * 100.).clamp(0., 100.);
            (w_pct > 0.).then(|| {
                flat_swatch(t, stage_color(stage))
                    .w(Len::Pct(w_pct))
                    .h(Len::Pct(100.))
                    .tip(format!(
                        "{}: avg {:.1} µs · peak {:.1} µs ({:.1}%)",
                        stage.name(),
                        sp.avg_us,
                        sp.peak_us,
                        sp.budget_pct
                    ))
            })
        })
        .collect();
    let stacked_bar = ui::region(t, Plane::Well, row(bar_segs).w(Len::Pct(100.)).h(TEXT))
        .w(Len::Pct(100.))
        .a11y(kontra_design::a11y_role(
            "CPU Stage Breakdown",
            "group",
            None,
        ));

    let legend_rows: Vec<El> = PerfStage::ALL
        .into_iter()
        .map(|stage| {
            let sp = perf.stages.get(stage.index()).copied().unwrap_or_default();
            hstrip([
                flat_swatch(t, stage_color(stage))
                    .size(SPACE, SPACE)
                    .shrink(0),
                ui::text(t, stage.name(), TextSize::Caption, TextTone::Primary)
                    .w(TEXT * 11.)
                    .shrink(0),
                mono_tone(t, format!("avg {:>6.1} µs", sp.avg_us), Tone::Dim)
                    .w(TEXT * 8.)
                    .shrink(0),
                mono_tone(t, format!("peak {:>6.1} µs", sp.peak_us), Tone::Dim)
                    .w(TEXT * 8.)
                    .shrink(0),
                mono_tone(t, format!("{:>5.1}%", sp.budget_pct), Tone::Ink)
                    .w(TEXT * 5.)
                    .shrink(0),
            ])
        })
        .collect();

    // Keep the original history footprint. Missing seconds stay blank at the left.
    let len = usize::from(perf.history_len).min(PERF_HISTORY_LEN);
    let peak = perf.history_window_max_pct();
    let ceiling = history_scale_ceiling(peak);
    let mut layers = Vec::new();
    let y = |pct: f32| 1. - (pct / ceiling).clamp(0., 1.);
    if ceiling > 100. {
        layers.push(guide_line(
            [(0., y(100.)), (1., y(100.))].into(),
            palette(LookSet::Kontra).danger,
            t.stroke.hairline,
            true,
        ));
    }
    if len > 0 {
        let mut averages = Vec::with_capacity(len + 1);
        let mut peaks = Vec::with_capacity(len + 1);
        for i in 0..len {
            let bucket = perf.history_bucket_at(i);
            let x = 1. - (len - i) as f32 / PERF_HISTORY_LEN as f32;
            averages.push((x, y(bucket.avg_cpu_pct)));
            peaks.push((x, y(bucket.peak_cpu_pct)));
            if i + 1 == len {
                averages.push((1., y(bucket.avg_cpu_pct)));
                peaks.push((1., y(bucket.peak_cpu_pct)));
            }
        }
        let peak_color = if peak >= 100. {
            palette(LookSet::Kontra).danger
        } else {
            warning()
        };
        layers.push(guide_line(
            peaks.into(),
            peak_color,
            t.stroke.hairline,
            false,
        ));
        layers.push(guide_line(averages.into(), accent(), t.stroke.bold, false));
    }
    let summary = if len == 0 {
        "Waiting for audio".to_owned()
    } else {
        format!("0–{ceiling:.0}%  ·  peak {peak:.1}%")
    };
    let history_graph = vtight([
        row![
            section("CPU · last 60s"),
            spacer(),
            mono_tone(t, summary, Tone::Dim)
        ]
        .align(Align::Center)
        .w(Len::Pct(100.)),
        ui::region(t, Plane::Well, stack(layers).full().pad(MARK))
            .w(Len::Pct(100.))
            .h(CONTROL * 2.)
            .shrink(0)
            .tip(format!(
                "Average and peak CPU per second, newest at right · {} missed deadlines",
                perf.history_window_xruns()
            ))
            .a11y(kontra_design::a11y_role("CPU history graph", "group", None)),
    ])
    .w(Len::Pct(100.))
    .shrink(0);

    let head = ui::head(
        t,
        Plane::Shell,
        section("CPU profiler & diagnostics"),
        counters,
    );
    let body = vtight([
        stacked_bar,
        vhair(legend_rows).w(Len::Pct(100.)),
        history_graph,
    ])
    .pad(INSET)
    .w(Len::Pct(100.));
    ui::region(t, Plane::Panel, ui::down(t, [head, body])).w(Len::Pct(100.))
}

fn format_script_status_line(issue: &ScriptIssue) -> (String, TextTone) {
    let slot_num = issue.slot + 1;
    let name = if issue.name.is_empty() {
        "Script"
    } else {
        issue.name.as_str()
    };
    let dialect = if issue.dialect.is_empty() {
        "Script"
    } else {
        issue.dialect.as_str()
    };
    if issue.is_compile_error() {
        let msg = if issue.detail.is_empty() {
            format!("Slot {slot_num} ({name}, {dialect}): FAILED")
        } else {
            format!(
                "Slot {slot_num} ({name}, {dialect}): FAILED — {}",
                issue.detail
            )
        };
        (msg, TextTone::Danger)
    } else if issue.status == "recovered" {
        (
            format!(
                "Slot {slot_num} ({name}, {dialect}) · continued after {} events — {}",
                issue.fault_count, issue.detail
            ),
            TextTone::Secondary,
        )
    } else if issue.is_runtime_fault() {
        let count = issue.fault_count.max(1);
        let noun = if count == 1 {
            "runtime fault"
        } else {
            "runtime faults"
        };
        let breakdown = if issue.fault_breakdown.is_empty() {
            String::new()
        } else {
            let items: Vec<String> = issue
                .fault_breakdown
                .iter()
                .filter(|(_, c)| *c > 0)
                .map(|(k, c)| format!("{k}={c}"))
                .collect();
            if items.is_empty() {
                String::new()
            } else {
                format!(" [{}]", items.join(", "))
            }
        };
        let msg = if issue.detail.is_empty() {
            format!("Slot {slot_num} ({name}, {dialect}): {count} {noun}{breakdown}")
        } else {
            format!(
                "Slot {slot_num} ({name}, {dialect}): {count} {noun}{breakdown} — {}",
                issue.detail
            )
        };
        (msg, TextTone::Warning)
    } else if issue.is_problem() {
        let msg = if issue.detail.is_empty() {
            format!("Slot {slot_num} ({name}, {dialect}): {}", issue.status)
        } else {
            format!(
                "Slot {slot_num} ({name}, {dialect}): {} — {}",
                issue.status, issue.detail
            )
        };
        (msg, TextTone::Warning)
    } else {
        (
            format!("Slot {slot_num} ({name}, {dialect}): Compiled"),
            TextTone::Secondary,
        )
    }
}

fn part_health_card(t: &morf_kit::Tokens, idx: usize, part: &Part) -> El {
    let mut rows = Vec::new();
    let title = if part.library.is_empty() || part.name.eq_ignore_ascii_case(&part.library) {
        format!("{}. {}", idx + 1, part.name)
    } else {
        format!("{}. {} ({})", idx + 1, part.name, part.library)
    };
    let (badge_text, badge_tone) = if part.has_script_compile_error() {
        ("FAILED", Tone::Danger)
    } else if part.has_health_warning() {
        ("WARNINGS", Tone::Warning)
    } else {
        ("OK", Tone::Dim)
    };

    let mut meta_chunks = Vec::new();
    let mut dropped_zones = 0usize;
    if let Some(h) = &part.health_summary {
        if !h.format_label.is_empty() {
            meta_chunks.push(h.format_label.clone());
        }
        meta_chunks.push(format!("{} groups", h.groups));
        dropped_zones = h.dropped_zones();
        if h.zones_dormant > 0 {
            meta_chunks.push(format!(
                "{} ready · {} dormant · {dropped_zones} failed",
                h.zones_prepared, h.zones_dormant
            ));
        } else if dropped_zones > 0 {
            meta_chunks.push(format!(
                "{} / {} zones ({dropped_zones} dropped)",
                h.zones_prepared, h.zones_translated
            ));
        } else {
            meta_chunks.push(format!(
                "{} / {} zones",
                h.zones_prepared, h.zones_translated
            ));
        }
    } else if !part.groups.is_empty() || !part.zones.is_empty() {
        meta_chunks.push(format!(
            "{} groups · {} zones",
            part.groups.len(),
            part.zones.len()
        ));
    }

    rows.push(
        hstrip([
            ui::text(t, title, TextSize::Body, TextTone::Primary).grow(1),
            mono_tone(
                t,
                meta_chunks.join(" · "),
                if dropped_zones > 0 {
                    Tone::Warning
                } else {
                    Tone::Dim
                },
            )
            .shrink(0),
            mono_tone(t, badge_text, badge_tone).shrink(0),
        ])
        .w(Len::Pct(100.)),
    );

    if let Some(h) = &part.health_summary {
        if let Some(base) = &h.source_file {
            let requested = part
                .file_path
                .as_deref()
                .and_then(|path| path.rsplit(['/', '\\']).next());
            let source = match requested {
                Some(file) if file != base => format!("Loaded {file} using {base}"),
                _ => format!("Source · {base}"),
            };
            rows.push(
                ui::text(t, source, TextSize::Caption, TextTone::Secondary)
                    .wrap_text()
                    .w(Len::Pct(100.)),
            );
        }
        if h.zones_dormant > 0 {
            rows.push(
                ui::text(
                    t,
                    "Dormant zones wait for their group to activate.",
                    TextSize::Caption,
                    TextTone::Secondary,
                )
                .wrap_text()
                .w(Len::Pct(100.)),
            );
        }
        for gap in h.runtime_gaps.iter().chain(&h.unsupported_ui) {
            rows.push(
                ui::text(t, gap.clone(), TextSize::Caption, TextTone::Warning)
                    .wrap_text()
                    .w(Len::Pct(100.)),
            );
        }
        for (reason, count) in &h.unprepared_reasons {
            rows.push(
                ui::text(
                    t,
                    format!("  Dropped zones ({count}): {reason}"),
                    TextSize::Caption,
                    TextTone::Warning,
                )
                .wrap_text()
                .w(Len::Pct(100.)),
            );
        }
    }

    if !part.script_issues.is_empty() {
        rows.push(
            ui::text(
                t,
                "Runtime issues appear as scripts run. Unplayed events remain untested.",
                TextSize::Caption,
                TextTone::Secondary,
            )
            .wrap_text()
            .w(Len::Pct(100.)),
        );
        for issue in &part.script_issues {
            let (line, tone) = format_script_status_line(issue);
            rows.push(
                ui::text(t, format!("  {line}"), TextSize::Caption, tone)
                    .wrap_text()
                    .w(Len::Pct(100.)),
            );
        }
    } else if !part.scripts.is_empty() {
        rows.push(
            ui::text(
                t,
                format!(
                    "  Scripts ({}): {}",
                    part.scripts.len(),
                    part.scripts.join(", ")
                ),
                TextSize::Caption,
                TextTone::Secondary,
            )
            .wrap_text()
            .w(Len::Pct(100.)),
        );
    }

    if let Some(h) = &part.health_summary
        && !h.missing_files.is_empty()
    {
        rows.push(
            ui::text(
                t,
                format!("  Missing assets ({}):", h.missing_files.len()),
                TextSize::Caption,
                TextTone::Warning,
            )
            .w(Len::Pct(100.)),
        );
        const MAX_SHOWN_MISSING: usize = 8;
        for path in h.missing_files.iter().take(MAX_SHOWN_MISSING) {
            rows.push(
                ui::text(
                    t,
                    format!("    - {path}"),
                    TextSize::Caption,
                    TextTone::Secondary,
                )
                .wrap_text()
                .w(Len::Pct(100.)),
            );
        }
        if h.missing_files.len() > MAX_SHOWN_MISSING {
            let more = h.missing_files.len() - MAX_SHOWN_MISSING;
            rows.push(
                ui::text(
                    t,
                    format!("    … and {more} more (all included in Copy/Save Report)"),
                    TextSize::Caption,
                    TextTone::Secondary,
                )
                .w(Len::Pct(100.)),
            );
        }
    }

    for need in &part.needs {
        rows.push(
            ui::text(
                t,
                format!("  Warning: {need}"),
                TextSize::Caption,
                TextTone::Warning,
            )
            .wrap_text()
            .w(Len::Pct(100.)),
        );
    }

    vtight(rows).pad((SPACE, TIGHT)).w(Len::Pct(100.))
}

fn parts_health_view(t: &morf_kit::Tokens, parts: &[Part]) -> Option<El> {
    if parts.is_empty() {
        return None;
    }
    let issues_count = parts.iter().filter(|p| p.has_health_warning()).count();
    let summary = if issues_count > 0 {
        format!("{} loaded · {} with issues", parts.len(), issues_count)
    } else {
        format!("{} loaded · no warnings", parts.len())
    };
    let head = ui::head(
        t,
        Plane::Shell,
        section("Loaded Instruments & Script Health"),
        counter_pill(t, "Status", summary, issues_count > 0),
    );
    let cards: Vec<El> = parts
        .iter()
        .enumerate()
        .map(|(idx, part)| part_health_card(t, idx, part))
        .collect();
    let body = ui::down(t, cards)
        .w(Len::Pct(100.))
        .scroll()
        .max_h(CONTROL * 10.)
        .id("report-health-list");
    Some(
        ui::region(t, Plane::Panel, ui::down(t, [head, body]))
            .w(Len::Pct(100.))
            .shrink(0)
            .id("report-health-section"),
    )
}

pub(super) fn view(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let t = app.look.kit();
    let mut tools = Vec::new();
    for (id, label_text, tone, tip, action) in [
        (
            "report-copy",
            "Copy Report",
            PressTone::Primary,
            "Copy full sanitized compatibility report to clipboard",
            Action::CopyDiagnostics,
        ),
        (
            "report-save",
            "Save Report",
            PressTone::Quiet,
            "Save full sanitized compatibility report into the KONTRA log folder",
            Action::SaveDiagnostics,
        ),
        (
            "report-export",
            "Export…",
            PressTone::Quiet,
            "Choose a location to export the compatibility report",
            Action::ExportReport,
        ),
        (
            "report-logs",
            "Log folder",
            PressTone::Quiet,
            "Open KONTRA's log and reports folder",
            Action::LogFolder,
        ),
        (
            "report-refresh",
            "Refresh",
            PressTone::Quiet,
            "Rescan library folders",
            Action::Refresh,
        ),
    ] {
        let b = ui::press(ui, &t, id, None, label_text, tone);
        if b.changed {
            out.push(action);
        }
        tools.push(b.el.tip(tip));
    }
    let dev_label = if app.report_latent.is_empty() {
        "Developer".to_owned()
    } else {
        format!("Developer ({})", app.report_latent.len())
    };
    let mut dev_on = app.view.report_developer;
    let dev = ui::switch(
        ui,
        &t,
        "report-developer",
        SwitchKind::Plain,
        &dev_label,
        &mut dev_on,
        true,
    );
    if dev.changed {
        app.view.report_developer = dev_on;
        app.view.report_open = None;
    }
    tools.push(dev.el.tip("Show latent developer diagnostics"));
    for (n, entry) in app.report.iter().enumerate() {
        if entry.ends_with(", use it?") {
            let b = ui::press(
                ui,
                &t,
                format!("report-relink-{n}"),
                None,
                "Use the found folder",
                PressTone::Primary,
            );
            if b.changed {
                out.push(Action::Relink(entry.clone()));
            }
            tools.push(b.el);
        }
    }
    let v = &mut app.view;
    let search = super::search_entry(
        ui,
        &t,
        "report-search",
        "Filter the report",
        &mut v.report_search,
    );
    let needle = v.report_search.to_lowercase();
    let entries: Vec<&String> = if v.report_developer {
        app.report.iter().chain(app.report_latent.iter()).collect()
    } else {
        app.report.iter().collect()
    };
    let shown: Vec<(usize, &String)> = entries
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, l)| needle.is_empty() || l.to_lowercase().contains(&needle))
        .collect();
    let summary_text = if !v.report_developer && !app.report_latent.is_empty() {
        format!(
            "{} matching · {} retained · {} developer hidden",
            shown.len(),
            entries.len(),
            app.report_latent.len()
        )
    } else {
        format!("{} matching · {} retained", shown.len(), entries.len())
    };
    let summary_text = if app.report_omitted > 0 {
        format!("{summary_text} · {} older dropped", app.report_omitted)
    } else {
        summary_text
    };
    let mut rows = Vec::new();
    let mut toggled = None;
    for &(n, entry) in &shown {
        let id = format!("report-{n}");
        if activated(ui, &id) {
            toggled = Some(n);
        }
        let open = v.report_open == Some(n);
        let first = entry.lines().next().unwrap_or_default();
        let first = match app.report_repeats.get(entry) {
            Some(again) => format!("{first} (×{})", again.saturating_add(1)),
            None => first.to_owned(),
        };
        let mut lines = vec![
            hstrip([
                glyph(
                    if open { Icon::Down } else { Icon::Right },
                    TEXT,
                    secondary(),
                    false,
                ),
                glyph(Icon::Warning, TEXT, secondary(), false),
                ui::text(&t, first.clone(), TextSize::Body, TextTone::Primary)
                    .grow(1)
                    .tip(entry.clone()),
            ])
            .h(CONTROL),
        ];
        let rest: Vec<&str> = entry.lines().skip(1).collect();
        if open && !rest.is_empty() {
            lines.push(
                row![
                    block(TEXT * 3., HAIR).shrink(0),
                    label(&t, rest.join("\n"))
                        .ty(Type::Caption)
                        .tone(Tone::Dim)
                        .el()
                        .wrap_text()
                        .grow(1)
                        .min_w(0)
                ]
                .w(Len::Pct(100.))
                .pad(edges(0., SPACE, SPACE, 0.)),
            );
        }
        rows.push(
            col(lines)
                .w(Len::Pct(100.))
                .pad((0.0_f32, SPACE))
                .control(a11y_button(first))
                .id(id),
        );
    }
    if let Some(n) = toggled {
        v.report_open = (v.report_open != Some(n)).then_some(n);
    }
    let has_part_issues = app.parts.iter().any(Part::has_health_warning);
    let list = if entries.is_empty() {
        let (empty, tone) = if has_part_issues {
            (
                "Issues detected in loaded instruments — inspect Loaded Instruments & Script Health above or click Copy Report.",
                TextTone::Warning,
            )
        } else if app.report_latent.is_empty() {
            ("No known loading issues detected.", TextTone::Secondary)
        } else {
            (
                "No known loading issues detected. Enable Developer to inspect latent details.",
                TextTone::Secondary,
            )
        };
        ui::text(&t, empty, TextSize::Caption, tone).pad(SPACE * 2.)
    } else {
        ui::down(&t, rows)
            .w(Len::Pct(100.))
            .scroll()
            .id("report-list")
    };
    let mut scope = *ui.local::<HealthScope>("health-scope");
    if let HealthScope::Part(idx) = scope
        && idx >= app.parts.len()
    {
        scope = HealthScope::All;
    }

    let mut scope_chips: Vec<El> = Vec::with_capacity(app.parts.len() + 1);
    let mut all_on = scope == HealthScope::All;
    let all_chip = ui::switch(
        ui,
        &t,
        "health-scope-all",
        SwitchKind::Plain,
        "All parts",
        &mut all_on,
        true,
    );
    if all_chip.changed {
        scope = HealthScope::All;
    }
    scope_chips.push(all_chip.el);

    for (idx, p) in app.parts.iter().enumerate() {
        let mut on = scope == HealthScope::Part(idx);
        let slot_num = super::selection::slot_id_of(&app.parts, idx) + 1;
        let lbl = if p.name.trim().is_empty() {
            format!("Part {slot_num:02}")
        } else {
            format!("Part {slot_num:02}: {}", p.name)
        };
        let chip = ui::switch(
            ui,
            &t,
            format!("health-scope-part-{idx}"),
            SwitchKind::Plain,
            &lbl,
            &mut on,
            true,
        );
        if chip.changed {
            scope = HealthScope::Part(idx);
        }
        scope_chips.push(chip.el);
    }
    *ui.local::<HealthScope>("health-scope") = scope;

    let scope_bar = (!app.parts.is_empty()).then(|| {
        ui::head(
            &t,
            Plane::Panel,
            htight(scope_chips),
            ui::text(
                &t,
                match scope {
                    HealthScope::All => "Global + all instruments",
                    HealthScope::Part(_) => "Part voices, memory, zones & groups",
                },
                TextSize::Caption,
                TextTone::Secondary,
            ),
        )
        .id("health-scope-bar")
    });

    let scoped_part_readings = match scope {
        HealthScope::Part(idx) => app.parts.get(idx).map(|p| {
            let body = if let Some(snap) = p.editor.as_ref() {
                profiler::part_readings(ui, &t, p, snap, idx)
            } else {
                ui::text(
                    &t,
                    format!(
                        "{} — {} zones, loading detailed readings…",
                        if p.name.trim().is_empty() {
                            "Part"
                        } else {
                            &p.name
                        },
                        p.zone_count,
                    ),
                    TextSize::Caption,
                    TextTone::Secondary,
                )
            };
            ui::region(&t, Plane::Panel, body)
                .w(Len::Pct(100.))
                .shrink(0)
                .id(format!("health-part-readings-{idx}"))
        }),
        HealthScope::All => None,
    };

    let toolbar = ui::head(&t, Plane::Panel, htight(tools), spacer());
    let filter_bar = ui::region(
        &t,
        Plane::Panel,
        hstrip([
            search.el.w(TEXT * 24.).grow(0.),
            ui::text(&t, summary_text, TextSize::Caption, TextTone::Secondary),
        ])
        .pad((SPACE, TIGHT)),
    )
    .shrink(0);
    let mut sections = vec![profiler_view(&t, &app.perf, app.stats.voices), toolbar];
    if let Some(notice) = &app.report_notice {
        sections.push(
            ui::text(&t, notice.clone(), TextSize::Caption, TextTone::Secondary)
                .wrap_text()
                .w(Len::Pct(100.)),
        );
    }
    if let Some(bar) = scope_bar {
        sections.push(bar);
    }
    if let Some(readings) = scoped_part_readings {
        sections.push(readings);
    }
    if let Some(health_section) = parts_health_view(&t, &app.parts) {
        sections.push(health_section);
    }
    sections.push(filter_bar);
    sections.push(list.min_h(0).grow(1));
    ui::down(&t, sections).w(Len::Pct(100.))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_texts<'a>(el: &'a El, out: &mut Vec<(&'a str, Option<&'a str>)>) {
        if let ElKind::Text(t) = &el.kind {
            let face = el
                .rare
                .as_ref()
                .and_then(|r| r.font.as_ref())
                .map(|f| f.family.as_ref());
            out.push((t.as_str(), face));
        }
        for c in &el.children {
            collect_texts(c, out);
        }
    }

    #[test]
    fn profiler_readouts_use_mono_font_and_safe_delta_label() {
        let mut perf = PerfSnapshot {
            budget_us: 2667.0,
            total_avg_us: 123.4,
            total_peak_us: 456.7,
            click_count: 2,
            max_delta: 0.42,
            blocks: 1,
            ..PerfSnapshot::default()
        };
        perf.stages[0].avg_us = 12.5;
        perf.stages[0].peak_us = 25.0;
        let tree = profiler_view(&kontra_design::Look::GRAPHITE.kit(), &perf, 0);
        let mut texts = Vec::new();
        collect_texts(&tree, &mut texts);

        for (t, _) in &texts {
            assert!(
                !t.contains('Δ'),
                "profiler readout must not use missing glyph 'Δ': {t:?}"
            );
        }
        let has_delta = texts
            .iter()
            .any(|(t, face)| t.contains("d=0.42") && face.is_some_and(|f| f.contains("Mono")));
        assert!(
            has_delta,
            "click delta must render as Mono 'd=0.42': {texts:?}"
        );

        let us_labels: Vec<_> = texts.iter().filter(|(t, _)| t.contains("µs")).collect();
        assert!(!us_labels.is_empty(), "expected µs readouts in profiler");
        for (t, face) in us_labels {
            assert!(
                face.is_some_and(|f| f.contains("Mono")),
                "µs readout {t:?} must use Geist Mono face, got {face:?}"
            );
        }
    }

    #[test]
    fn history_scale_ceiling_zooms_low_usage_and_exposes_overload_above_budget() {
        assert_eq!(history_scale_ceiling(0.0), 10.0);
        assert_eq!(history_scale_ceiling(5.2), 10.0);
        assert_eq!(history_scale_ceiling(15.0), 25.0);
        assert_eq!(history_scale_ceiling(35.0), 50.0);
        assert_eq!(history_scale_ceiling(80.0), 100.0);
        assert_eq!(history_scale_ceiling(110.0), 125.0);
        assert_eq!(history_scale_ceiling(135.0), 150.0);
        assert_eq!(history_scale_ceiling(180.0), 200.0);
    }

    #[test]
    fn history_uses_one_compact_heading_and_keeps_the_stage_readings() {
        let mut collector = kontra_protocol::PerfCollector::new();
        collector.record_block(
            [0; kontra_protocol::PERF_STAGES],
            13_333_333,
            512,
            48_000.,
            4,
        );
        let tree = profiler_view(
            &kontra_design::Look::GRAPHITE.kit(),
            collector.snapshot(),
            4,
        );
        let mut texts = Vec::new();
        collect_texts(&tree, &mut texts);
        assert!(texts.iter().any(|(t, _)| *t == "CPU · last 60s"));
        assert!(texts.iter().any(|(t, _)| t.contains("peak 125.0%")));
        for stage in PerfStage::ALL {
            assert!(texts.iter().any(|(t, _)| *t == stage.name()));
        }
    }
}
