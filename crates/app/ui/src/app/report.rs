//! The report: live CPU profiler & diagnostics graphs, plus what did not load
//! or play as the source meant.

use kontra_design::ui::{self, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{LookSet, a11y_button, activated, palette};
use kontra_protocol::{PERF_HISTORY_LEN, PerfSnapshot, PerfStage};
use morf::prelude::*;

use super::{Action, App};
use crate::kit::{self, Icon, Tone, Type, glyph, hhair, hstrip, htight, section, vhair, vtight};
use crate::theme::{CONTROL, HAIR, INSET, MARK, SPACE, TEXT, TIGHT, accent, secondary, warning};
use morf_kit::{Face, label};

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

    let len = usize::from(perf.history_len).min(PERF_HISTORY_LEN);
    let empty_slots = PERF_HISTORY_LEN.saturating_sub(len);
    let mut hist_bars = Vec::with_capacity(PERF_HISTORY_LEN);
    for _ in 0..empty_slots {
        hist_bars.push(
            col![spacer(), morf_kit::rule(t)]
                .grow(1)
                .min_w(0)
                .h(Len::Pct(100.)),
        );
    }
    let danger = palette(LookSet::Kontra).danger;
    for i in 0..len {
        let pct = perf.history_cpu_at(i).max(0.);
        let h_pct = pct.clamp(2., 100.);
        let color = if pct >= 100. {
            danger
        } else if pct >= 75. {
            warning()
        } else {
            accent()
        };
        hist_bars.push(
            col![
                spacer(),
                flat_swatch(t, color)
                    .w(Len::Pct(100.))
                    .h(Len::Pct(h_pct))
                    .tip(format!("Block -{}: {:.1}% CPU", len - i, pct))
            ]
            .grow(1)
            .min_w(0)
            .h(Len::Pct(100.)),
        );
    }
    let history_graph = vtight([
        row![
            section("64-block CPU history"),
            spacer(),
            mono_tone(
                t,
                format!(
                    "avg {:.1} µs ({:.1}%) · peak {:.1} µs ({:.1}%)",
                    perf.total_avg_us, perf.total_cpu_pct, perf.total_peak_us, perf.peak_cpu_pct
                ),
                Tone::Dim,
            ),
        ]
        .align(Align::Center)
        .w(Len::Pct(100.)),
        ui::region(
            t,
            Plane::Well,
            hhair(hist_bars).w(Len::Pct(100.)).h(CONTROL * 2.).pad(MARK),
        )
        .w(Len::Pct(100.))
        .a11y(kontra_design::a11y_role("CPU history graph", "group", None)),
    ])
    .w(Len::Pct(100.));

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

pub(super) fn view(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let t = app.look.kit();
    let mut tools = Vec::new();
    for (id, label_text, action) in [
        ("report-copy", "Copy diagnostics", Action::CopyDiagnostics),
        ("report-export", "Export…", Action::ExportReport),
        ("report-logs", "Log folder", Action::LogFolder),
        ("report-refresh", "Refresh", Action::Refresh),
    ] {
        let b = ui::press(ui, &t, id, None, label_text, PressTone::Quiet);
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
                .pad(kit::edges(0., SPACE, SPACE, 0.)),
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
    let list = if entries.is_empty() {
        let empty = if app.report_latent.is_empty() {
            "Everything loaded as written."
        } else {
            "Everything loaded as written. Enable Developer to inspect latent details."
        };
        ui::text(&t, empty, TextSize::Caption, TextTone::Secondary).pad(SPACE * 2.)
    } else {
        ui::down(&t, rows)
            .w(Len::Pct(100.))
            .scroll()
            .id("report-list")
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
    ui::down(
        &t,
        [
            profiler_view(&t, &app.perf, app.stats.voices),
            toolbar,
            filter_bar,
            list.min_h(0).grow(1),
        ],
    )
    .w(Len::Pct(100.))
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
}
