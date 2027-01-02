//! Comprehensive, sanitized 1-click compatibility report formatting, background
//! report saving, and per-part health snapshot extraction from [`Rack`].

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use kontra_host::rack::Rack;
#[cfg(test)]
use kontra_ui::app::Part;
use kontra_ui::app::{App, PartHealth, ScriptIssue};

use crate::{KontraParams, Request};

/// Interface gaps listed per part; the rest are counted.
const UI_GAPS: usize = 64;

/// What no part of the report can know, so that silence is not read as health.
const NOT_RECORDED: &str = "Not recorded: script faults of a multi after it loads, \
artwork never drawn, and sound differences KONTRA cannot detect itself.";

/// Extracts `(script_issues, health_summary)` for `part_idx` from the loaded
/// part's plan, diagnostics, load summary, runtime script faults, missing asset
/// log, and multi-slot PerfView metadata on [`Rack`] without allocating a throwaway UI part.
pub(crate) fn extract_part_health(
    rack: &Rack,
    part_idx: usize,
) -> (Vec<ScriptIssue>, Option<PartHealth>) {
    let Some(part) = rack.parts().get(part_idx).and_then(Option::as_ref) else {
        return (Vec::new(), None);
    };

    let format_label = infer_format_label(part.path.as_deref().or(part.source.as_deref()));
    let (groups, zones_prepared, plan_scripts_len) = part.plan.as_deref().map_or((0, 0, 0), |p| {
        (p.groups.len(), p.zones.len(), p.scripts.len())
    });

    let mut script_issues: Vec<ScriptIssue> = Vec::new();
    if let Some(plan) = part.plan.as_deref() {
        for (slot, sp) in plan.scripts.iter().enumerate() {
            let name = sp
                .view
                .as_deref()
                .filter(|s| !s.is_empty())
                .map_or_else(|| format!("Slot {}", slot + 1), ToOwned::to_owned);
            let dialect = if format_label.contains("UVI") {
                "Luau"
            } else {
                "KSP"
            };
            script_issues.push(ScriptIssue {
                slot,
                name,
                dialect: dialect.to_owned(),
                status: "ok".to_owned(),
                detail: String::new(),
                fault_count: 0,
                fault_breakdown: Vec::new(),
            });
        }
    }

    use kontra_host::rack::ir::{DiagnosticKind, Impact};
    let mut health = PartHealth {
        source_file: part
            .source
            .as_deref()
            .or(part.path.as_deref())
            .and_then(Path::file_name)
            .map(|s| s.to_string_lossy().into_owned()),
        format_label,
        groups,
        zones_translated: zones_prepared,
        zones_prepared,
        active_perf_slot: rack.active_perf_slot(part_idx),
        runtime_gaps: rack.part_runtime_gaps(part_idx),
        ..PartHealth::default()
    };
    if let Some(view) = &part.view {
        // A view counts compiled scripts; the report names source slots.
        let source_slot = |compiled: usize| {
            (rack.part_script_statuses(part_idx).iter())
                .filter(|s| s.compiled)
                .nth(compiled)
                .map_or(compiled, |s| s.slot)
        };
        for (slot, gap) in view.unsupported().take(UI_GAPS) {
            let view_slot = if view.perf_slots().len() > 1 {
                format!(" slot {}", source_slot(slot) + 1)
            } else {
                String::new()
            };
            let site = gap
                .widget
                .map_or_else(String::new, |w| format!(" widget {}", w.0));
            health.unsupported_ui.push(format!(
                "UI{view_slot}{site} · {} — {}",
                gap.feature, gap.value
            ));
        }
        let more = view.unsupported().count().saturating_sub(UI_GAPS);
        if more > 0 {
            health
                .unsupported_ui
                .push(format!("{more} additional UI items omitted"));
        }
    }
    for d in &part.diagnostics {
        if d.feature == kontra_host::view::NOT_BUILT {
            (health.unsupported_ui).push(format!("{}: {}", d.feature, d.detail));
        }
        if !matches!(d.impact, Impact::Broken | Impact::Audible) {
            continue;
        }
        match d.kind() {
            DiagnosticKind::ScriptCompile if rack.part_script_statuses(part_idx).is_empty() => {
                script_issues.push(ScriptIssue {
                    slot: script_issues.len().max(plan_scripts_len),
                    name: "Script".into(),
                    dialect: if health.format_label.contains("UVI") {
                        "Luau"
                    } else {
                        "KSP"
                    }
                    .into(),
                    status: "compile error".into(),
                    detail: d.detail.clone(),
                    ..ScriptIssue::default()
                });
            }
            DiagnosticKind::Asset | DiagnosticKind::Sample => {
                let msg = format!("{}: {}", d.feature, d.detail);
                if !health.missing_files.contains(&msg) {
                    health.missing_files.push(msg);
                }
            }
            _ => {}
        }
    }

    let statuses = rack.part_script_statuses(part_idx);
    if !statuses.is_empty() {
        script_issues = statuses
            .iter()
            .map(|s| ScriptIssue {
                slot: s.slot,
                name: if s.name.is_empty() {
                    format!("Slot {}", s.slot + 1)
                } else {
                    s.name.clone()
                },
                dialect: s.dialect.clone(),
                status: if s.compiled {
                    "ok".to_owned()
                } else {
                    "compile error".to_owned()
                },
                detail: s.error.clone().unwrap_or_default(),
                fault_count: 0,
                fault_breakdown: Vec::new(),
            })
            .collect();
    }

    if let Some(summary) = rack.part_load_summary(part_idx) {
        if !summary.format.is_empty()
            && (health.format_label.is_empty()
                || health.format_label == "Unknown"
                || summary.format.len() > health.format_label.len())
        {
            health.format_label = summary.format;
        }
        health.groups = summary.groups;
        health.zones_translated = summary.zones_translated;
        health.zones_prepared = summary.zones_prepared;
        health.zones_dormant = summary.zones_dormant;
        health.unprepared_reasons = summary.unprepared_reasons;
        let accounted: usize = health.unprepared_reasons.iter().map(|(_, n)| *n).sum();
        let unexplained = health.dropped_zones().saturating_sub(accounted);
        if unexplained > 0 {
            health
                .unprepared_reasons
                .push(("unaccounted for during preparation".into(), unexplained));
        }
        health.perf_slots = summary
            .perfview_slots
            .into_iter()
            .map(|slot| {
                let label = script_issues
                    .iter()
                    .filter(|s| !s.is_compile_error())
                    .nth(slot)
                    .filter(|s| !s.name.is_empty())
                    .map_or_else(|| format!("Slot {}", slot + 1), |s| s.name.clone());
                (slot, label)
            })
            .collect();
    }

    for (slot, name, fault) in rack.part_runtime_faults(part_idx) {
        let breakdown: Vec<(String, u64)> = (kontra_host::rack::fault_counts(&fault))
            .into_iter()
            .map(|(kind, n)| (kind.to_owned(), n))
            .collect();
        let total: u64 = breakdown.iter().map(|(_, c)| *c).sum();
        if total == 0 && fault.last_error.is_empty() {
            continue;
        }
        let recovered = fault.last_error.is_empty()
            && breakdown
                .iter()
                .all(|(kind, _)| matches!(kind.as_str(), "divide_by_zero" | "out_of_range"));
        let status = if recovered {
            "recovered"
        } else {
            "runtime fault"
        };
        let mut context = Vec::new();
        if !fault.last_error.is_empty() {
            context.push(fault.last_error.as_str().to_owned());
        }
        if let Some(pc) = fault.first_divide_by_zero {
            context.push(format!("zero divisor at PC {pc} (returned 0)"));
        }
        if let Some((base, text, index)) = fault.first_out_of_range {
            let kind = if text { "text" } else { "numeric" };
            let pc = fault
                .first_out_of_range_pc
                .map_or_else(String::new, |pc| format!(" at PC {pc}"));
            context.push(format!("{kind} array base {base}, index {index}{pc}"));
        }
        if let Some(entry) = fault.first_callback_entry
            && let Some(index) = statuses
                .iter()
                .filter(|s| s.compiled)
                .position(|s| s.slot == slot)
            && let Some(script) = part.plan.as_ref().and_then(|plan| plan.scripts.get(index))
        {
            context.push(format!(
                "first event in {}",
                script.callbacks.entry_name(entry)
            ));
        }
        let detail = context.join(" · ");
        if let Some(existing) = script_issues.iter_mut().find(|s| s.slot == slot) {
            existing.fault_count = existing.fault_count.saturating_add(total);
            existing.fault_breakdown = breakdown;
            if !existing.is_compile_error() {
                existing.status = status.to_owned();
                if existing.detail.is_empty() {
                    existing.detail = detail;
                }
            }
        } else {
            script_issues.push(ScriptIssue {
                slot,
                name: if name.is_empty() {
                    format!("Slot {}", slot + 1)
                } else {
                    name
                },
                dialect: if health.format_label.contains("UVI") {
                    "Luau".to_owned()
                } else {
                    "KSP".to_owned()
                },
                status: status.to_owned(),
                detail,
                fault_count: total,
                fault_breakdown: breakdown,
            });
        }
    }

    let missing_files = rack.part_missing_files(part_idx);
    if missing_files.len() >= kontra_host::rack::MISSING_FILE_LIMIT {
        health.runtime_gaps.push(format!(
            "Script file lookup log reached {} entries. More misses may be omitted.",
            missing_files.len()
        ));
    }
    for missing in missing_files {
        let already_recorded = health.missing_files.iter().any(|existing| {
            existing == &missing
                || existing
                    .strip_prefix("missing script file: ")
                    .is_some_and(|rest| rest == missing)
        });
        if !already_recorded {
            health.missing_files.push(missing);
        }
    }

    let has_health_data = !health.format_label.is_empty()
        || health.groups > 0
        || health.zones_translated > 0
        || health.zones_prepared > 0
        || health.has_issues()
        || !health.perf_slots.is_empty();

    (script_issues, has_health_data.then_some(health))
}

#[cfg(test)]
pub(crate) fn populate_part_health(rack: &Rack, part_idx: usize, ui_part: &mut Part) {
    let (issues, summary) = extract_part_health(rack, part_idx);
    ui_part.script_issues = issues;
    ui_part.health_summary = summary;
}

pub(super) fn multi_parent(path: &Path) -> Option<&Path> {
    path.file_name()?.to_str()?.parse::<usize>().ok()?;
    path.parent()
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("nkm")))
}

fn infer_format_label(path: Option<&Path>) -> String {
    let path = path.map(|p| multi_parent(p).unwrap_or(p));
    let Some(ext) = path
        .and_then(Path::extension)
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
    else {
        return String::new();
    };
    match ext.as_str() {
        "nki" => "Kontakt NKI".into(),
        "nkm" => "Kontakt Multi".into(),
        "nkb" => "Kontakt Bank".into(),
        "nksn" => "Kontakt Snapshot".into(),
        "sfz" => "SFZ".into(),
        "sf2" => "SoundFont 2".into(),
        "exs" => "EXS24".into(),
        "ufs" | "uviws" | "uvip" | "uvim" | "m5p" => "UVI".into(),
        "s3p" | "sd3p" => "Toontrack".into(),
        "dspreset" => "Decent Sampler".into(),
        "gig" => "GigaSampler".into(),
        "aspreset" | "ample" => "Ample Sound".into(),
        other => other.to_ascii_uppercase(),
    }
}

/// Keep asset filenames and error suffixes. Home masking alone still exposes
/// external mounts, network shares, project names and other users' folders.
fn sanitize_report_paths(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut boundary = true;
    while let Some(c) = rest.chars().next() {
        let bytes = rest.as_bytes();
        let drive = c.is_ascii_alphabetic()
            && bytes.get(1) == Some(&b':')
            && matches!(bytes.get(2), Some(b'/' | b'\\'));
        let home = rest.starts_with("<HOME>") || rest.starts_with("~/") || rest.starts_with("~\\");
        let absolute =
            matches!(c, '/' | '\\') && bytes.get(1).is_some_and(|b| !b.is_ascii_whitespace());
        if boundary && (drive || home || absolute) {
            let tail = if drive { rest.split_at(2).1 } else { rest };
            let end = tail
                .find(['\n', '\r', ':', '"', '|', '•', '·', '—'])
                .unwrap_or(tail.len());
            // A single line can contain a list of paths, a sample member or a
            // progress ratio. Avoid treating the next example as a child path.
            let span = tail.split_at(end).0;
            let end = ["; ", ", ", " (", ") ", "] "]
                .iter()
                .filter_map(|sep| span.find(sep))
                .filter(|&at| {
                    span.split_at(at)
                        .0
                        .rsplit(['/', '\\'])
                        .next()
                        .is_some_and(|name| name.contains('.'))
                })
                .min()
                .unwrap_or(end);
            let (path, suffix) = tail.split_at(end);
            out.push_str("<path>");
            if let Some((_, leaf)) = path.rsplit_once(['/', '\\'])
                && !leaf.is_empty()
                && !out.ends_with("not found in <path>")
            {
                out.push('/');
                out.push_str(leaf);
            }
            rest = suffix;
            boundary = true;
        } else {
            out.push(c);
            rest = rest.split_at(c.len_utf8()).1;
            boundary = c.is_whitespace() || "([{\"'=:,;".contains(c);
        }
    }
    out
}

/// Share the full details of a failure only once, with every affected rack
/// slot. The display index can change when the user reorders parts.
#[derive(Default)]
struct Findings(std::collections::BTreeMap<(u8, String), Vec<usize>>);

impl Findings {
    fn add(&mut self, rank: u8, slot: usize, text: &str) {
        let slots = self.0.entry((rank, text.trim().to_owned())).or_default();
        if !slots.contains(&slot) {
            slots.push(slot);
        }
    }

    fn write(&self, out: &mut String) {
        let mut latent = false;
        for ((rank, text), slots) in &self.0 {
            if *rank == 4 && !latent {
                let count = self.0.keys().filter(|(r, _)| *r == 4).count();
                let _ = writeln!(out, "\nSkipped / Latent Diagnostics ({count}):");
                latent = true;
            }
            let ids = slots
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let _ = writeln!(out, "  [{ids}] {text}");
        }
    }
}

fn script_line(issue: &ScriptIssue) -> String {
    let mut line = format!(
        "Slot {} ({}, {}): {}",
        issue.slot + 1,
        issue.name,
        issue.dialect,
        issue.status
    );
    if issue.fault_count > 0 && issue.status != "recovered" {
        let _ = write!(line, " (faults: {})", issue.fault_count);
    }
    if !issue.fault_breakdown.is_empty() {
        let counts = issue
            .fault_breakdown
            .iter()
            .map(|(kind, n)| format!("{kind}={n}"))
            .collect::<Vec<_>>();
        let _ = write!(line, " [{}]", counts.join(", "));
    }
    if !issue.detail.is_empty() {
        let _ = write!(line, " — {}", issue.detail);
    }
    line
}

/// Formats a comprehensive, sanitized plain-text diagnostics report for
/// [`Action::CopyDiagnostics`], [`Action::SaveDiagnostics`], and [`Action::ExportReport`].
///
/// Includes system/build info, per-part format/groups/zones/script/missing-asset
/// health, all visible diagnostics, and **always** includes skipped/latent
/// diagnostics (`app.report_latent`) regardless of the UI Developer toggle.
pub(crate) fn format_diagnostics_report(
    app: &App,
    host: Option<&moose::core::HostIdentity>,
    viewport: Option<&morf::ViewportState>,
) -> String {
    use moose::core::HostFormat;
    use moose::core::diagnostics::sysinfo::{CollectOptions, collect, format_bundle};

    let b = &app.build;
    // The build stamp can list multiple wrappers, including for standalone.
    // A live session may fall back to the process's latest editor, so reject
    // unrelated plug-ins and conflicting wrapper formats.
    let wrapper = host.and_then(|h| match h.format {
        HostFormat::Clap => Some("CLAP"),
        HostFormat::Vst3 => Some("VST3"),
        HostFormat::Au => Some("AU"),
        HostFormat::Aax => Some("AAX"),
        HostFormat::Lv2 => Some("LV2"),
        HostFormat::Standalone => Some("Standalone"),
        _ => None,
    });
    let live = moose::core::diagnostics::live_snapshot().filter(|s| {
        s.plugin_name == crate::NAME && wrapper.is_none_or(|w| s.format.eq_ignore_ascii_case(w))
    });
    let live = live.as_ref();
    let renderer = live
        .map(|s| {
            [
                s.gpu_backend.as_str(),
                s.gpu_adapter.as_str(),
                s.gpu_driver_version.as_str(),
            ]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
        })
        .unwrap_or_default();
    let info = collect(&CollectOptions {
        plugin_name: crate::NAME,
        version: b.version,
        git_sha: b.revision,
        build_date: b.built,
        format: wrapper
            .or_else(|| live.map(|s| s.format.as_str()))
            .unwrap_or("unknown"),
        host_daw: host
            .and_then(|h| h.name.as_deref())
            .or_else(|| live.map(|s| s.host_name.as_str()))
            .unwrap_or_default(),
        gpu_renderer: &renderer,
    });
    let mut extra = String::new();
    if let Some(version) = host.and_then(|h| h.version.as_deref()) {
        let _ = writeln!(extra, "Host version: {version}");
    }
    if let Some(v) = viewport {
        let (width, height) = v.host_logical;
        let resolved = v.resolve();
        let (pw, ph) = resolved.phys_size;
        let _ = writeln!(
            extra,
            "Report surface: {width}x{height} logical · {pw}x{ph} px · DPI {:.3} · zoom {:.3}",
            resolved.dpi_scale, resolved.effective_zoom
        );
    }
    if let Some(runtime) = live {
        if runtime.pending_reports + runtime.submitted_reports > 0 {
            let _ = writeln!(
                extra,
                "Crash records on this machine: {} waiting, {} sent",
                runtime.pending_reports, runtime.submitted_reports
            );
        }
        if !runtime.swapchain_mode.is_empty() {
            let _ = writeln!(extra, "Presentation: {}", runtime.swapchain_mode);
        }
        if let Some(error) = &runtime.gpu_error {
            let _ = writeln!(
                extra,
                "Last graphics error: {} · {} · code {} · {}",
                error.stage, error.api_call, error.code, error.action
            );
        }
    }
    let mut findings = Findings::default();
    let mut inventory = String::new();
    let mut seen = std::collections::HashSet::new();
    let warnings = app
        .parts
        .iter()
        .filter(|part| part.has_health_warning())
        .count();
    let audio = app.playback;
    let _ = writeln!(
        extra,
        "Report v2 · parts={} · with warnings={warnings} · {} voices · {} MB",
        app.parts.len(),
        app.stats.voices,
        app.stats.ram_mb
    );
    if audio.rate != 0 {
        let _ = writeln!(
            extra,
            "Audio snapshot · {} Hz · CPU {:.1}% (peak {:.1}%)",
            audio.rate, app.stats.cpu, app.stats.peak
        );
    }
    for (label, value) in [
        ("missing sample frames", audio.missing_frames),
        ("refused notes", audio.notes_refused),
        ("refused events", audio.events_refused),
        ("dropped commands/events", audio.dropped),
        ("cut voices", audio.voices_cut),
        ("stolen voices", audio.voices_stolen),
        ("profiled over-budget blocks", app.perf.xrun_count),
        ("profiled discontinuities", app.perf.click_count),
    ] {
        if value != 0 {
            let _ = writeln!(extra, "  Audio · {label}={value}");
        }
    }
    for (idx, part) in app.parts.iter().enumerate() {
        let slot = kontra_ui::app::selection::slot_id_of(&app.parts, idx) + 1;
        let _ = write!(inventory, "  [{slot}] {}", part.name);
        if !part.library.is_empty() {
            let _ = write!(inventory, " ({})", part.library);
        }
        let prefix = format!("part {slot} ({}): ", part.name);
        let mut recorded = std::collections::HashSet::new();
        for entry in app.report.iter().chain(&app.report_latent) {
            let Some((impact, body)) = entry.split_once("] ") else {
                continue;
            };
            let Some(message) = body.strip_prefix(&prefix) else {
                continue;
            };
            let rank = match impact {
                "[Broken" => 0,
                "[Audible" => 1,
                "[Cosmetic" => 3,
                "[Latent" => 4,
                _ => continue,
            };
            seen.insert(entry);
            recorded.insert(message.lines().next().unwrap_or_default());
            if message.starts_with("script compile: ")
                && part.script_issues.iter().any(|i| {
                    i.is_compile_error() && !i.detail.is_empty() && message.ends_with(&i.detail)
                })
            {
                continue;
            }
            findings.add(rank, slot, &format!("{impact}] {message}"));
        }
        if let Some(h) = &part.health_summary {
            let _ = write!(
                inventory,
                " · {} · {} group{} · load zones: {} ready + {} dormant + {} failed / {} translated",
                h.format_label,
                h.groups,
                if h.groups == 1 { "" } else { "s" },
                h.zones_prepared,
                h.zones_dormant,
                h.dropped_zones(),
                h.zones_translated
            );
            if let Some(source) = &h.source_file {
                let _ = write!(inventory, " · source {source}");
            }
            for (reason, count) in &h.unprepared_reasons {
                findings.add(
                    0,
                    slot,
                    &format!(
                        "[Prepare] {count} zone{} · {reason}",
                        if *count == 1 { "" } else { "s" }
                    ),
                );
            }
            for gap in &h.runtime_gaps {
                findings.add(1, slot, &format!("[Runtime] {gap}"));
            }
            for gap in &h.unsupported_ui {
                if recorded.contains(gap.lines().next().unwrap_or_default()) {
                    continue;
                }
                findings.add(2, slot, &format!("[Unsupported] {gap}"));
            }
            for file in &h.missing_files {
                let first = file.lines().next().unwrap_or_default();
                if !recorded.contains(first)
                    && !recorded.contains(format!("missing script file: {first}").as_str())
                {
                    findings.add(1, slot, &format!("[Asset] {file}"));
                }
            }
            if h.perf_slots.len() > 1 {
                let source_slot = |runtime: usize| {
                    part.script_issues
                        .iter()
                        .filter(|s| !s.is_compile_error())
                        .nth(runtime)
                        .map_or(runtime, |s| s.slot)
                        + 1
                };
                let _ = write!(
                    inventory,
                    " · PerfView {} active of {:?}",
                    source_slot(h.active_perf_slot),
                    h.perf_slots
                        .iter()
                        .map(|(s, _)| source_slot(*s))
                        .collect::<Vec<_>>()
                );
            }
        }
        if !part.script_issues.is_empty() {
            let compiled = part
                .script_issues
                .iter()
                .filter(|i| !i.is_compile_error())
                .count();
            let _ = write!(
                inventory,
                " · scripts {compiled}/{} compiled",
                part.script_issues.len()
            );
            for issue in part
                .script_issues
                .iter()
                .filter(|i| i.is_problem() || i.fault_count > 0)
            {
                let rank = if issue.status == "recovered" { 2 } else { 0 };
                findings.add(rank, slot, &script_line(issue));
            }
        } else if !part.scripts.is_empty() {
            let _ = write!(inventory, " · scripts {}", part.scripts.join(", "));
        }
        inventory.push('\n');
        if let Some(face) = &part.face {
            let failures = face.pictures.failures();
            for failure in failures {
                findings.add(
                    2,
                    slot,
                    &format!("[Artwork] {}: {}", failure.path, failure.reason),
                );
            }
            if failures.len() >= kontra_ui::pictures::MAX_FAILURES {
                findings.add(
                    2,
                    slot,
                    "[Artwork] the failure list is full, more may be missing",
                );
            }
        }
        for need in &part.needs {
            if !recorded.contains(need.as_str()) {
                findings.add(1, slot, need);
            }
        }
    }
    if !inventory.is_empty() {
        let _ = write!(extra, "\nRack at load · [slot]\n{inventory}");
    }
    if !findings.0.is_empty() {
        let _ = writeln!(
            extra,
            "\nObserved findings · [affected slots] · audio impact estimated"
        );
        findings.write(&mut extra);
    }
    let mut notices = std::collections::HashSet::new();
    for entry in app.report.iter().chain(&app.report_latent) {
        if !seen.contains(entry) && notices.insert(entry) {
            let _ = writeln!(extra, "  [Session] {}", app.report_line(entry));
        }
    }
    if app.report_omitted > 0 {
        let _ = writeln!(
            extra,
            "  [Session] {} older entries dropped",
            app.report_omitted
        );
    }
    let _ = writeln!(extra, "{NOT_RECORDED}");
    let _ = writeln!(extra, "\nLibrary scan ({} folders):", app.folders.len());
    if app.folders.is_empty() {
        let _ = writeln!(extra, "  No library folder: none added and none found.");
    }
    for (i, f) in app.folders.iter().enumerate() {
        let auto = if f.auto { " [auto]" } else { "" };
        let _ = writeln!(extra, "  Folder {}{auto}: {}", i + 1, f.status);
        if let Some(hint) = &f.hint {
            let _ = writeln!(extra, "    {hint}");
        }
    }
    if !app.scan_issues.is_empty() {
        let total = app.scan_issues.len() + app.scan_issues_omitted;
        let _ = writeln!(extra, "  Could not read ({total}):");
        for issue in &app.scan_issues {
            let _ = writeln!(extra, "    - {issue}");
        }
    }
    let raw = format!(
        "KONTRA Diagnostics Report\n{}",
        format_bundle(&info, Some(&extra))
    );
    sanitize_report_paths(&raw)
}

/// Writes `contents` to `dir/kontra-report-<unix_ts>.txt`, creating `dir` if needed.
pub(crate) fn write_timestamped_report_in(
    dir: &Path,
    unix_ts: u64,
    contents: &str,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("kontra-report-{unix_ts}.txt"));
    crate::editor::write_diagnostics_report(&path, contents)?;
    Ok(path)
}

/// Saves `contents` as `kontra-report-<unix_ts>.txt` inside `log_dir` off the UI
/// thread and posts a confirmation notice with the saved path.
pub(crate) fn save_diagnostics_report(
    params: &Arc<KontraParams>,
    log_dir: Option<PathBuf>,
    contents: String,
) {
    let Some(dir) = log_dir else {
        params.shared.request(Request::Notice(
            "Could not locate the KONTRA log folder on this system.".into(),
        ));
        return;
    };
    let unix_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let worker = Arc::clone(params);
    if let Err(error) = std::thread::Builder::new()
        .name("kontra-save-report".into())
        .spawn(move || {
            let notice = match write_timestamped_report_in(&dir, unix_ts, &contents) {
                Ok(path) => format!("Saved diagnostics report to {}", path.display()),
                Err(err) => format!(
                    "Could not save diagnostics report in {}: {err}",
                    dir.display()
                ),
            };
            worker.shared.request(Request::Notice(notice));
            worker.shared.wake_editor();
        })
    {
        params.shared.request(Request::Notice(format!(
            "Could not start report writer: {error}"
        )));
        params.shared.wake_editor();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_ui::app::{LibraryFolder, Part, PartHealth, ScriptIssue};

    #[test]
    fn diagnostics_distinguish_runtime_wrapper_from_multi_format_build() {
        let mut app = App::default();
        app.build.formats = "CLAP · VST3 · Standalone";
        let host = moose::core::HostIdentity::new(moose::core::HostFormat::Clap)
            .with_name("REAPER")
            .with_version("7.86");
        let mut viewport = morf::ViewportState::new((1180., 780.));
        viewport.host_override = Some(1.5);
        let report = format_diagnostics_report(&app, Some(&host), Some(&viewport));
        assert!(
            report.lines().any(|line| line == "Format: CLAP"),
            "{report}"
        );
        assert!(report.contains("Host DAW: REAPER"));
        assert!(report.contains("Host version: 7.86"));
        assert!(report.contains("1180x780 logical · 1770x1170 px · DPI 1.500"));
    }

    #[test]
    fn report_includes_scripts_faults_unprepared_zones_missing_files_latent_and_sanitizes_homes() {
        let mut app = App {
            parts: vec![Part {
                name: "Omnia Choir".into(),
                library: "Audio Imperia Omnia".into(),
                needs: vec!["Missing convolution IR: /home/alice/IRs/Hall.wav".into()],
                script_issues: vec![
                    ScriptIssue {
                        slot: 0,
                        name: "Main Engine".into(),
                        dialect: "KSP".into(),
                        status: "compile error".into(),
                        detail: "unexpected '?' token at /home/alice/Scripts/main.ksp:42".into(),
                        fault_count: 0,
                        fault_breakdown: Vec::new(),
                    },
                    ScriptIssue {
                        slot: 1,
                        name: "Legato".into(),
                        dialect: "KSP".into(),
                        status: "runtime fault".into(),
                        detail: "array index 128 out of bounds".into(),
                        fault_count: 4,
                        fault_breakdown: vec![
                            ("out_of_range".into(), 3),
                            ("divide_by_zero".into(), 1),
                        ],
                    },
                ],
                health_summary: Some(PartHealth {
                    format_label: "Kontakt NKI".into(),
                    groups: 16,
                    zones_translated: 420,
                    zones_prepared: 412,
                    unprepared_reasons: vec![("missing NCW sample".into(), 8)],
                    missing_files: vec![
                        "/home/alice/Libraries/Omnia/Samples/Choir_C4.ncw".into(),
                        r"C:\Users\bob\Audio\IR\Cathedral.wav".into(),
                    ],
                    perf_slots: vec![(0, "Main".into()), (1, "Mixer".into())],
                    active_perf_slot: 0,
                    ..PartHealth::default()
                }),
                ..Part::default()
            }],
            report: Vec::new(),
            report_latent: vec!["[Latent] part 1 (Omnia Choir): unknown chunk 0x42 skipped".into()],
            folders: vec![
                LibraryFolder {
                    path: "/home/alice/Kontakt".into(),
                    status: "3 libraries found".into(),
                    ..LibraryFolder::default()
                },
                LibraryFolder {
                    path: r"C:\Users\bob\Kontakt".into(),
                    status: "1 library found".into(),
                    ..LibraryFolder::default()
                },
                LibraryFolder {
                    path: "/Users/carol/Samples".into(),
                    status: "2 libraries found".into(),
                    ..LibraryFolder::default()
                },
                LibraryFolder {
                    path: "/mnt/hdd/Kontakt".into(),
                    status: "5 libraries found".into(),
                    ..LibraryFolder::default()
                },
            ],
            ..App::default()
        };
        // Developer toggle is OFF — latent diagnostics MUST STILL be included!
        app.view.report_developer = false;

        let report = format_diagnostics_report(&app, None, None);

        assert!(report.contains("Kontakt NKI"), "{report}");
        assert!(
            report.contains(
                "16 groups · load zones: 412 ready + 0 dormant + 8 failed / 420 translated"
            ),
            "{report}"
        );
        assert!(report.contains("8 zones · missing NCW sample"), "{report}");
        assert!(
            report.contains("Slot 1 (Main Engine, KSP): compile error"),
            "{report}"
        );
        assert!(
            report.contains("Slot 2 (Legato, KSP): runtime fault (faults: 4) [out_of_range=3, divide_by_zero=1] — array index 128 out of bounds"),
            "{report}"
        );
        assert!(
            report.contains("Skipped / Latent Diagnostics (1):"),
            "{report}"
        );
        assert!(report.contains("unknown chunk 0x42 skipped"), "{report}");
        assert!(
            !report.contains("Everything loaded as written."),
            "report must not claim 'Everything loaded as written.' when part health has issues:\n{report}"
        );

        // Home directory username sanitization checks.
        assert!(
            !report.contains("/home/alice"),
            "must sanitize /home/alice:\n{report}"
        );
        assert!(
            !report.contains(r"C:\Users\bob"),
            "must sanitize C:\\Users\\bob:\n{report}"
        );
        assert!(
            !report.contains("/Users/carol"),
            "must sanitize /Users/carol:\n{report}"
        );
        assert!(report.contains("Folder 1: 3 libraries found"), "{report}");
        assert!(report.contains("<path>/main.ksp:42"), "{report}");
        assert!(report.contains("<path>/Cathedral.wav"), "{report}");
        assert!(report.contains("Folder 3: 2 libraries found"), "{report}");
        assert!(
            !report.contains("/mnt/hdd") && report.contains("Folder 4: 5 libraries found"),
            "scan statuses must survive without local paths:\n{report}"
        );
    }

    /// Both performance views count, hidden or not, under their source slots
    /// (slot 1 does not compile), and what is not listed is counted.
    #[cfg(feature = "compat")]
    #[test]
    fn interface_gaps_cover_every_view_by_source_slot() {
        use kontra_host::rack::{Rack, Store, StoreConfig, ir};
        const KNOBS: usize = 40;
        let page = {
            let mut text = String::from("on init\nmake_perfview\ndeclare ui_knob $host (0,1,1)\n");
            for n in 0..KNOBS {
                text += &format!(
                    "declare ui_knob $k{n} (0,1,1)\nset_control_par(get_ui_id($k{n}), $CONTROL_PAR_PARENT_PANEL, get_ui_id($host))\n"
                );
            }
            text + "end on"
        };
        let script = |slot, source: &str| ir::Script {
            name: format!("S{slot}"),
            slot,
            dialect: ir::Dialect::Ksp,
            source: source.into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        };
        let inst = ir::Instrument {
            scripts: vec![
                script(0, "on init\ncall not_declared\nend on"),
                script(1, &page),
                script(2, &page),
            ],
            ..ir::Instrument::DEFAULT
        };
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(48_000, store, 64);
        rack.load_ir(0, inst, None).unwrap();
        let mut part = Part::default();
        populate_part_health(&rack, 0, &mut part);
        let gaps = part.health_summary.unwrap().unsupported_ui;
        let in_slot = |n| {
            gaps.iter()
                .filter(|g| g.contains(&format!(" slot {n} ")))
                .count()
        };
        assert_eq!((in_slot(1), in_slot(2)), (0, KNOBS), "{gaps:?}");
        assert_eq!(in_slot(3), UI_GAPS - KNOBS, "{gaps:?}");
        let more = 2 * KNOBS - UI_GAPS;
        assert_eq!(
            gaps.last().unwrap(),
            &format!("{more} additional UI items omitted")
        );
    }

    #[test]
    fn missing_artwork_is_listed_until_the_failure_list_is_full() {
        use kontra_ui_model::{AssetRef, ImageMeta, Interface};
        let report = |images: usize| {
            let mut pictures = kontra_ui::Pictures::new(Box::new(|_| None));
            for n in 0..images {
                pictures.frame(
                    AssetRef(n),
                    &format!("gone_{n}.png"),
                    ImageMeta::default(),
                    0,
                    1.0,
                );
            }
            while pictures.pending() > 0 {
                pictures.poll();
                std::thread::yield_now();
            }
            let app = App {
                parts: vec![Part {
                    name: "Keys".into(),
                    face: Some(kontra_ui::app::Face {
                        tree: Interface::default(),
                        pictures,
                        gesture: Default::default(),
                        meters: Default::default(),
                    }),
                    ..Part::default()
                }],
                ..App::default()
            };
            format_diagnostics_report(&app, None, None)
        };
        let one = report(1);
        assert!(one.contains("[1] [Artwork] gone_0.png: "), "{one}");
        assert!(!one.contains("failure list is full"), "{one}");
        assert!(report(kontra_ui::pictures::MAX_FAILURES + 1).contains("failure list is full"));
    }

    #[test]
    fn a_crashed_load_is_exported_without_its_folder() {
        let app = App {
            report: vec![
                "/mnt/Private Drive/Lib/Boom.nki: KONTRA stopped while loading this 2 hours ago (crash or forced quit)".into(),
            ],
            ..App::default()
        };
        let txt = format_diagnostics_report(&app, None, None);
        assert!(
            txt.contains("<path>/Boom.nki: KONTRA stopped while loading this 2 hours ago"),
            "{txt}"
        );
        assert!(!txt.contains("Private Drive"), "{txt}");
    }

    #[test]
    fn report_preserves_multiple_paths_and_progress_while_hiding_folders() {
        assert_eq!(
            sanitize_report_paths(
                r"examples: /a/b/a.wav; /a/b/b.wav; C:\Studio\Kit\c.wav; D:\Kit\d.wav (3/4)"
            ),
            "examples: <path>/a.wav; <path>/b.wav; <path>/c.wav; <path>/d.wav (3/4)"
        );
        assert_eq!(
            sanitize_report_paths(
                "2 samples not found in /home/Alice/Session A\nfirst: /home/Alice/Session A/mic.wav"
            ),
            "2 samples not found in <path>\nfirst: <path>/mic.wav"
        );
        assert_eq!(
            sanitize_report_paths("/mnt/Studio (backup)/Kick.nkx (Kick.wav) is damaged"),
            "<path>/Kick.nkx (Kick.wav) is damaged"
        );
    }

    #[test]
    fn report_groups_failures_by_rack_slot_and_redacts_private_mounts() {
        let mut app = App::default();
        app.playback.notes_refused = 3;
        app.playback.missing_frames = 42;
        for slot in [3, 7] {
            let name = format!("Patch {slot}");
            let message = r"sample-open: \\Workstation\Private Share\Mix 1.nkx: unexpected EOF";
            app.report
                .push(format!("[Broken] part {} ({name}): {message}", slot + 1));
            app.parts.push(Part {
                slot,
                name,
                needs: vec![message.into()],
                health_summary: Some(PartHealth {
                    missing_files: vec![message.into()],
                    ..PartHealth::default()
                }),
                ..Part::default()
            });
        }
        let txt = format_diagnostics_report(&app, None, None);
        assert_eq!(txt.matches("unexpected EOF").count(), 1, "{txt}");
        assert!(
            txt.contains("[4,8] [Broken] sample-open: <path>/Mix 1.nkx"),
            "{txt}"
        );
        assert!(
            !txt.contains("Workstation") && !txt.contains("Private Share"),
            "{txt}"
        );
        assert!(
            txt.contains("refused notes=3") && txt.contains("missing sample frames=42"),
            "{txt}"
        );
        assert_eq!(
            infer_format_label(Some(Path::new("Choir.NKM/2"))),
            "Kontakt Multi"
        );
    }

    #[test]
    fn write_timestamped_report_creates_named_file() {
        let dir =
            std::env::temp_dir().join(format!("kontra-diag-report-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = write_timestamped_report_in(&dir, 1_700_000_000, "hello diagnostics")
            .expect("write timestamped report");
        assert_eq!(
            path.file_name().and_then(|s| s.to_str()),
            Some("kontra-report-1700000000.txt")
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read back"),
            "hello diagnostics"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn populate_part_health_extracts_format_groups_zones_and_diagnostics_from_rack() {
        use kontra_host::rack::{Store, StoreConfig, ir};

        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(48_000, store, 256);
        let mut inst = ir::Instrument {
            name: "TestPatch".into(),
            ..ir::Instrument::DEFAULT
        };
        inst.groups.push(ir::Group::DEFAULT);
        inst.groups.push(ir::Group::DEFAULT);
        inst.diagnostics = vec![
            ir::Diagnostic {
                impact: ir::Impact::Broken,
                feature: "script.compile".into(),
                detail: "unknown symbol $foo".into(),
            },
            ir::Diagnostic {
                impact: ir::Impact::Audible,
                feature: "sample.missing".into(),
                detail: "Piano_C3.ncw".into(),
            },
        ];
        rack.load_ir(0, inst, Some(PathBuf::from("/tmp/TestPatch.nki")))
            .unwrap();

        let mut ui_part = Part::default();
        populate_part_health(&rack, 0, &mut ui_part);

        let health = ui_part
            .health_summary
            .as_ref()
            .expect("health_summary must be populated");
        assert_eq!(health.format_label, "Kontakt NKI");
        assert_eq!(health.groups, 2);
        assert_eq!(health.missing_files, vec!["sample.missing: Piano_C3.ncw"]);
        assert_eq!(ui_part.script_issues.len(), 1);
        assert_eq!(ui_part.script_issues[0].status, "compile error");
        assert!(
            ui_part.script_issues[0]
                .detail
                .contains("unknown symbol $foo")
        );
    }
}
