//! The report: live CPU profiler & diagnostics graphs, plus what did not load
//! or play as the source meant. One line per entry, its summary; a click opens
//! the whole of it.

use kontra_protocol::{PERF_HISTORY_LEN, PerfSnapshot, PerfStage};
use morf::prelude::*;

use super::{Action, App};
use crate::kit::{self, Icon, button, container, field, glyph, section, strip};
use crate::theme::{
    CONTROL, HAIR, MARK, SPACE, TEXT, TIGHT, accent, ink, raised, secondary, warning, well,
};
use kontra_design::{LookSet, a11y_button, activated, fade, kit as theme_kit, palette};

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

fn counter_pill(label: &str, value: String, alert: bool) -> El {
    let val_fill = if alert { Fill::from(warning()) } else { ink() };
    row![section(label), caption(value).fill(val_fill)]
        .gap(TIGHT)
        .align(Align::Center)
        .pad((SPACE, TIGHT))
        .fill(raised())
        .shrink(0)
}

fn profiler_view(perf: &PerfSnapshot, fallback_voices: u32) -> El {
    let voices = if perf.blocks > 0 {
        perf.voices
    } else {
        fallback_voices
    };
    let counters = row![
        counter_pill(
            "CPU",
            format!("{:.1}%", perf.total_cpu_pct),
            perf.total_cpu_pct >= 80.
        ),
        counter_pill(
            "Peak",
            format!("{:.1}%", perf.peak_cpu_pct),
            perf.peak_cpu_pct >= 100.
        ),
        counter_pill("Budget", format!("{:.0} µs", perf.budget_us), false),
        counter_pill("Voices", voices.to_string(), false),
        counter_pill("XRUNs", perf.xrun_count.to_string(), perf.xrun_count > 0),
        counter_pill(
            "Clicks",
            format!("{} (Δ {:.2})", perf.click_count, perf.max_delta),
            perf.click_count > 0,
        ),
    ]
    .gap(TIGHT)
    .align(Align::Center);

    // 1. Stacked horizontal bar showing each stage's share of block budget.
    let sum_pct: f32 = perf.stages.iter().map(|s| s.budget_pct.max(0.)).sum();
    let scale = sum_pct.max(100.);
    let mut bar_segs = Vec::new();
    for stage in PerfStage::ALL {
        let sp = perf.stages.get(stage.index()).copied().unwrap_or_default();
        let w_pct = f64::from((sp.budget_pct.max(0.) / scale * 100.).clamp(0., 100.));
        if w_pct > 0. {
            bar_segs.push(
                block(Len::Pct(w_pct as f32), Len::Pct(100.))
                    .fill(stage_color(stage))
                    .tip(format!(
                        "{}: avg {:.1} µs · peak {:.1} µs ({:.1}%)",
                        stage.name(),
                        sp.avg_us,
                        sp.peak_us,
                        sp.budget_pct
                    )),
            );
        }
    }
    let stacked_bar = container::well(&theme_kit(), [row(bar_segs).w(Len::Pct(100.)).h(TEXT)])
        .pad(0.0)
        .w(Len::Pct(100.))
        .a11y(kontra_design::a11y_role(
            "CPU Stage Breakdown",
            "group",
            None,
        ));

    // 2. Color-coded stage legend with avg µs / peak µs / % readouts.
    let mut legend_rows = Vec::new();
    for stage in PerfStage::ALL {
        let sp = perf.stages.get(stage.index()).copied().unwrap_or_default();
        legend_rows.push(
            row![
                block(SPACE, SPACE).fill(stage_color(stage)).shrink(0),
                caption(stage.name()).w(TEXT * 11.).shrink(0),
                caption(format!("avg {:>6.1} µs", sp.avg_us))
                    .fill(secondary())
                    .w(TEXT * 8.)
                    .shrink(0),
                caption(format!("peak {:>6.1} µs", sp.peak_us))
                    .fill(secondary())
                    .w(TEXT * 8.)
                    .shrink(0),
                caption(format!("{:>5.1}%", sp.budget_pct))
                    .w(TEXT * 5.)
                    .shrink(0),
            ]
            .gap(SPACE)
            .align(Align::Center),
        );
    }

    // 3. Rolling 64-block CPU history sparkline/bar graph (avg + peak).
    let len = usize::from(perf.history_len).min(PERF_HISTORY_LEN);
    let empty_slots = PERF_HISTORY_LEN.saturating_sub(len);
    let mut hist_bars = Vec::with_capacity(PERF_HISTORY_LEN);
    for _ in 0..empty_slots {
        hist_bars.push(
            col![
                spacer(),
                block(Len::Pct(100.), HAIR).fill(fade(Role::Ink, 0.12))
            ]
            .grow(1)
            .min_w(0)
            .h(Len::Pct(100.)),
        );
    }
    let danger = palette(LookSet::Kontra).danger;
    for i in 0..len {
        let pct = perf.history_cpu_at(i).max(0.);
        let h_pct = f64::from(pct.clamp(2., 100.));
        let color = if pct >= 100. {
            Fill::from(danger)
        } else if pct >= 75. {
            Fill::from(warning())
        } else {
            Fill::from(accent())
        };
        hist_bars.push(
            col![
                spacer(),
                block(Len::Pct(100.), Len::Pct(h_pct as f32))
                    .fill(color)
                    .tip(format!("Block -{}: {:.1}% CPU", len - i, pct))
            ]
            .grow(1)
            .min_w(0)
            .h(Len::Pct(100.)),
        );
    }
    let history_graph = col![
        row![
            section("64-Block CPU History"),
            spacer(),
            caption(format!(
                "avg {:.1} µs ({:.1}%) · peak {:.1} µs ({:.1}%)",
                perf.total_avg_us, perf.total_cpu_pct, perf.total_peak_us, perf.peak_cpu_pct
            ))
            .fill(secondary()),
        ]
        .align(Align::Center)
        .w(Len::Pct(100.)),
        row(hist_bars)
            .gap(HAIR)
            .pad(MARK)
            .w(Len::Pct(100.))
            .h(CONTROL * 2.)
            .fill(well())
            .a11y(kontra_design::a11y_role("CPU History Graph", "group", None)),
    ]
    .gap(TIGHT)
    .w(Len::Pct(100.));

    let t = theme_kit();
    container::card(
        &t,
        [
            row![section("CPU Profiler & Diagnostics"), spacer(), counters]
                .gap(SPACE)
                .align(Align::Center)
                .w(Len::Pct(100.)),
            stacked_bar,
            col(legend_rows).gap(TIGHT * 0.5).w(Len::Pct(100.)),
            history_graph,
        ],
    )
    .w(Len::Pct(100.))
}

pub(super) fn view(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let mut tools = Vec::new();
    for (id, label, action) in [
        ("report-copy", "Copy diagnostics", Action::CopyDiagnostics),
        ("report-export", "Export…", Action::ExportReport),
        ("report-logs", "Log folder", Action::LogFolder),
        ("report-refresh", "Refresh", Action::Refresh),
    ] {
        let b = button(ui, id, label, false);
        if b.changed {
            out.push(action);
        }
        tools.push(b.el);
    }
    let dev_label = if app.report_latent.is_empty() {
        "Developer".to_owned()
    } else {
        format!("Developer ({})", app.report_latent.len())
    };
    let dev = button(
        ui,
        "report-developer",
        &dev_label,
        app.view.report_developer,
    );
    if dev.changed {
        app.view.report_developer = !app.view.report_developer;
        app.view.report_open = None;
    }
    tools.push(dev.el.tip("Show latent developer diagnostics"));
    for (n, entry) in app.report.iter().enumerate() {
        if entry.ends_with(", use it?") {
            let b = button(
                ui,
                format!("report-relink-{n}"),
                "Use the found folder",
                false,
            );
            if b.changed {
                out.push(Action::Relink(entry.clone()));
            }
            tools.push(b.el);
        }
    }
    let v = &mut app.view;
    let search = field(
        ui,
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
    let summary = caption(summary_text).fill(secondary());
    let mut rows = Vec::new();
    let mut toggled = None;
    for &(n, entry) in &shown {
        let id = format!("report-{n}");
        if activated(ui, &id) {
            toggled = Some(n);
        }
        let open = v.report_open == Some(n);
        let first = entry.lines().next().unwrap_or_default().to_owned();
        let mut lines = vec![
            row![
                glyph(
                    if open { Icon::Down } else { Icon::Right },
                    TEXT,
                    secondary()
                ),
                glyph(Icon::Warning, TEXT, secondary()),
                body(first.clone())
                    .lines(1)
                    .min_w(0)
                    .grow(1)
                    .tip(entry.clone()),
            ]
            .gap(SPACE)
            .align(Align::Center)
            .h(CONTROL),
        ];
        let rest: Vec<&str> = entry.lines().skip(1).collect();
        if open && !rest.is_empty() {
            lines.push(
                row![
                    block(TEXT * 3., HAIR).shrink(0),
                    caption(rest.join("\n")).fill(secondary()).grow(1).min_w(0)
                ]
                .w(Len::Pct(100.))
                .pad(kit::edges(0., SPACE, SPACE, 0.)),
            );
        }
        rows.push(
            col(lines)
                .w(Len::Pct(100.))
                .pad((0.0_f32, SPACE))
                .cursor(Cursor::Pointer)
                .focusable()
                .a11y(a11y_button(first))
                .id(id),
        );
    }
    if let Some(n) = toggled {
        v.report_open = (v.report_open != Some(n)).then_some(n);
    }
    let list = if entries.is_empty() {
        let empty = if app.report_latent.is_empty() {
            "Everything loaded as written."
        } else {
            "Everything loaded as written. Enable Developer to inspect latent details."
        };
        caption(empty).fill(secondary()).pad(SPACE * 2.)
    } else {
        col(rows)
            .gap(HAIR)
            .w(Len::Pct(100.))
            .scroll()
            .id("report-list")
    };
    col![
        profiler_view(&app.perf, app.stats.voices),
        kit::rule(),
        strip(tools),
        row![search.el.w(TEXT * 24.).grow(0.), summary]
            .gap(SPACE)
            .align(Align::Center)
            .pad((SPACE, TIGHT)),
        kit::rule(),
        list.min_h(0).grow(1),
    ]
    .w(Len::Pct(100.))
}
