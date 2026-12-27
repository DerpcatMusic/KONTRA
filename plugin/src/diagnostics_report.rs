//! Comprehensive, sanitized 1-click compatibility report formatting, background
//! report saving, and per-part health snapshot extraction from [`Rack`].

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use kontra_host::rack::Rack;
use kontra_ui::app::{App, Part, PartHealth, ScriptIssue};

use crate::{KontraParams, Request};

/// Populates [`Part::script_issues`] and [`Part::health_summary`] for `part_idx`
/// from the loaded part's plan, diagnostics, load summary, runtime script faults,
/// missing asset log, and multi-slot PerfView metadata on [`Rack`].
pub(crate) fn populate_part_health(rack: &Rack, part_idx: usize, ui_part: &mut Part) {
    let Some(part) = rack.parts().get(part_idx).and_then(Option::as_ref) else {
        ui_part.script_issues.clear();
        ui_part.health_summary = None;
        return;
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

    let mut unprepared_reasons: Vec<(String, usize)> = Vec::new();
    let mut missing_files: Vec<String> = Vec::new();
    let mut diag_script_slot = plan_scripts_len;
    for d in &part.diagnostics {
        let actionable = matches!(
            d.impact,
            kontra_host::rack::ir::Impact::Broken | kontra_host::rack::ir::Impact::Audible
        );
        if !actionable {
            continue;
        }
        let feat_lc = d.feature.to_ascii_lowercase();
        let detail_first = d.detail.lines().next().unwrap_or_default().trim();
        let full_msg = if detail_first.is_empty() {
            d.feature.clone()
        } else {
            format!("{}: {detail_first}", d.feature)
        };
        if feat_lc.contains("script") {
            let dialect = if feat_lc.contains("lua") || format_label.contains("UVI") {
                "Luau"
            } else {
                "KSP"
            };
            script_issues.push(ScriptIssue {
                slot: diag_script_slot,
                name: format!("Slot {}", diag_script_slot + 1),
                dialect: dialect.to_owned(),
                status: "compile error".to_owned(),
                detail: full_msg,
                fault_count: 0,
                fault_breakdown: Vec::new(),
            });
            diag_script_slot += 1;
        } else if feat_lc.contains("missing")
            || feat_lc.contains("sample")
            || feat_lc.contains("impulse")
            || feat_lc.contains("picture")
            || feat_lc.contains("asset")
            || feat_lc.contains("file")
        {
            if !missing_files.contains(&full_msg) {
                missing_files.push(full_msg);
            }
        } else if feat_lc.contains("zone") {
            if let Some((_, count)) = unprepared_reasons
                .iter_mut()
                .find(|(reason, _)| reason == &full_msg)
            {
                *count += 1;
            } else {
                unprepared_reasons.push((full_msg, 1));
            }
        }
    }

    let extra_unprepared: usize = unprepared_reasons.iter().map(|(_, n)| *n).sum();
    let mut health = PartHealth {
        format_label,
        groups,
        zones_translated: zones_prepared.saturating_add(extra_unprepared),
        zones_prepared,
        unprepared_reasons,
        missing_files,
        perf_slots: Vec::new(),
        active_perf_slot: rack.active_perf_slot(part_idx),
    };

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
        if !summary.unprepared_reasons.is_empty() {
            let mut grouped: Vec<(String, usize)> = Vec::new();
            for reason in summary.unprepared_reasons {
                if let Some((_, count)) = grouped.iter_mut().find(|(r, _)| r == &reason) {
                    *count += 1;
                } else {
                    grouped.push((reason, 1));
                }
            }
            health.unprepared_reasons = grouped;
        }
        if summary.missing_samples > 0 {
            let msg = format!("{} missing sample file(s)", summary.missing_samples);
            let already_has_sample_diag = health
                .missing_files
                .iter()
                .any(|m| m.to_ascii_lowercase().contains("sample"));
            if !already_has_sample_diag && !health.missing_files.contains(&msg) {
                health.missing_files.push(msg);
            }
        }
        health.perf_slots = summary
            .perfview_slots
            .into_iter()
            .map(|slot| {
                let label = script_issues
                    .iter()
                    .find(|s| s.slot == slot && !s.name.is_empty())
                    .map_or_else(|| format!("Slot {}", slot + 1), |s| s.name.clone());
                (slot, label)
            })
            .collect();
    }

    for (slot, name, fault) in rack.part_runtime_faults(part_idx) {
        let mut breakdown: Vec<(String, u64)> = Vec::new();
        for (kind, count) in [
            ("bad_code", fault.bad_code),
            ("out_of_range", fault.out_of_range),
            ("divide_by_zero", fault.divide_by_zero),
            ("loop_limits", fault.loop_limits),
            ("stack_overflow", fault.stack_overflow),
            ("no_coroutine", fault.no_coroutine),
            ("texts_cut", fault.texts_cut),
        ] {
            if count > 0 {
                breakdown.push((kind.to_owned(), count));
            }
        }
        let total: u64 = breakdown.iter().map(|(_, c)| *c).sum();
        if total == 0 && fault.last_error.is_empty() {
            continue;
        }
        let detail = if !fault.last_error.is_empty() {
            fault.last_error.as_str().to_owned()
        } else {
            breakdown
                .iter()
                .map(|(k, c)| format!("{k}×{c}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if let Some(existing) = script_issues.iter_mut().find(|s| s.slot == slot) {
            existing.fault_count = existing.fault_count.saturating_add(total);
            existing.fault_breakdown = breakdown;
            if !existing.is_compile_error() {
                existing.status = "runtime fault".to_owned();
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
                status: "runtime fault".to_owned(),
                detail,
                fault_count: total,
                fault_breakdown: breakdown,
            });
        }
    }

    for missing in rack.part_missing_files(part_idx) {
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
        || !health.unprepared_reasons.is_empty()
        || !health.missing_files.is_empty()
        || !health.perf_slots.is_empty();

    ui_part.script_issues = script_issues;
    ui_part.health_summary = has_health_data.then_some(health);
}

fn infer_format_label(path: Option<&Path>) -> String {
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
        "ufs" | "uviws" => "UVI".into(),
        "s3p" | "sd3p" => "Toontrack".into(),
        "dspreset" => "Decent Sampler".into(),
        "gig" => "GigaSampler".into(),
        "aspreset" | "ample" => "Ample Sound".into(),
        other => other.to_ascii_uppercase(),
    }
}

/// Replaces home-directory username prefixes (`/home/<user>`, `/Users/<user>`,
/// `<Drive>:\Users\<user>`, `<Drive>:/Users/<user>`, and runtime `HOME` /
/// `USERPROFILE`) with `~` so exported/copied reports can be pasted publicly
/// without leaking usernames.
pub(crate) fn sanitize_report_paths(input: &str) -> String {
    let mut text = input.to_owned();
    for env_key in ["HOME", "USERPROFILE"] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim_end_matches(['/', '\\']);
            if trimmed.len() > 1 {
                text = replace_home_literal(&text, trimmed);
            }
        }
    }
    text = replace_unix_home_prefix(&text, "/home/");
    text = replace_unix_home_prefix(&text, "/Users/");
    text = replace_windows_users_prefix(&text);
    text
}

fn is_path_boundary_before(bytes: &[u8], idx: usize) -> bool {
    let Some(prev) = idx.checked_sub(1).and_then(|k| bytes.get(k)).copied() else {
        return true;
    };
    !(prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-' || prev == b'.')
}

fn is_user_segment_char(b: u8) -> bool {
    !b.is_ascii_whitespace()
        && !matches!(
            b,
            b'/' | b'\\' | b':' | b')' | b']' | b'}' | b'"' | b'\'' | b',' | b';'
        )
}

fn scan_user_segment(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while bytes.get(end).copied().is_some_and(is_user_segment_char) {
        end += 1;
    }
    end
}

fn replace_home_literal(input: &str, home: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let home_len = home.len();
    let mut i = 0;
    while let Some(rest) = input.get(i..) {
        if rest.starts_with(home) && is_path_boundary_before(bytes, i) {
            let after = i + home_len;
            let end_ok = bytes.get(after).copied().is_none_or(|b| {
                matches!(
                    b,
                    b'/' | b'\\' | b':' | b')' | b']' | b'"' | b'\'' | b',' | b';'
                ) || b.is_ascii_whitespace()
            });
            if end_ok {
                out.push('~');
                i = after;
                continue;
            }
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn replace_unix_home_prefix(input: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let plen = prefix.len();
    let mut i = 0;
    while let Some(rest) = input.get(i..) {
        if rest.starts_with(prefix) && is_path_boundary_before(bytes, i) {
            let start = i + plen;
            let end = scan_user_segment(bytes, start);
            if end > start {
                out.push('~');
                i = end;
                continue;
            }
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn replace_windows_users_prefix(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while let Some(rest) = input.get(i..) {
        // Match `<Drive>:\Users\<user>` or `<Drive>:/Users/<user>` (case-insensitive `Users`).
        if let Some(prefix) = bytes.get(i..i + 9)
            && prefix.first().is_some_and(u8::is_ascii_alphabetic)
            && prefix.get(1) == Some(&b':')
            && matches!(prefix.get(2), Some(b'\\' | b'/'))
            && is_path_boundary_before(bytes, i)
            && prefix
                .get(3..8)
                .is_some_and(|s| s.eq_ignore_ascii_case(b"users"))
            && matches!(prefix.get(8), Some(b'\\' | b'/'))
        {
            let start = i + 9;
            let end = scan_user_segment(bytes, start);
            if end > start {
                out.push('~');
                i = end;
                continue;
            }
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Formats a comprehensive, sanitized plain-text diagnostics report for
/// [`Action::CopyDiagnostics`], [`Action::SaveDiagnostics`], and [`Action::ExportReport`].
///
/// Includes system/build info, per-part format/groups/zones/script/missing-asset
/// health, all visible diagnostics, and **always** includes skipped/latent
/// diagnostics (`app.report_latent`) regardless of the UI Developer toggle.
pub(crate) fn format_diagnostics_report(app: &App) -> String {
    use moose::core::diagnostics::sysinfo::{CollectOptions, collect, format_bundle};

    let b = &app.build;
    let info = collect(&CollectOptions {
        plugin_name: crate::NAME,
        version: b.version,
        git_sha: b.revision,
        build_date: b.built,
        format: b.formats,
        host_daw: "",
        gpu_renderer: "",
    });
    let mut extra = String::new();
    let _ = writeln!(
        extra,
        "Parts loaded: {} · Voices: {} · RAM: {} MB",
        app.parts.len(),
        app.stats.voices,
        app.stats.ram_mb
    );
    if !app.parts.is_empty() {
        let _ = writeln!(extra, "\nLoaded parts:");
        for (idx, part) in app.parts.iter().enumerate() {
            let _ = writeln!(extra, "  {}. {} ({})", idx + 1, part.name, part.library);
            if let Some(health) = &part.health_summary {
                if !health.format_label.is_empty() {
                    let _ = writeln!(extra, "     - format: {}", health.format_label);
                }
                let dropped = health.dropped_zones();
                if dropped > 0 {
                    let _ = writeln!(
                        extra,
                        "     - groups: {} · zones: {} / {} prepared ({dropped} dropped)",
                        health.groups, health.zones_prepared, health.zones_translated
                    );
                } else {
                    let _ = writeln!(
                        extra,
                        "     - groups: {} · zones: {} / {} prepared",
                        health.groups, health.zones_prepared, health.zones_translated
                    );
                }
                if !health.unprepared_reasons.is_empty() {
                    let _ = writeln!(extra, "     - unprepared zones:");
                    for (reason, count) in &health.unprepared_reasons {
                        let _ = writeln!(extra, "       * {reason} ({count})");
                    }
                }
                if health.perf_slots.len() > 1 {
                    let slots: Vec<String> = health
                        .perf_slots
                        .iter()
                        .map(|(s, name)| {
                            let active = if *s == health.active_perf_slot {
                                " [active]"
                            } else {
                                ""
                            };
                            format!("slot {} ({name}){active}", s + 1)
                        })
                        .collect();
                    let _ = writeln!(extra, "     - perfview slots: {}", slots.join(", "));
                }
            }
            if !part.script_issues.is_empty() {
                let _ = writeln!(extra, "     - scripts ({}):", part.script_issues.len());
                for issue in &part.script_issues {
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
                    let status = if issue.status.is_empty() {
                        "ok"
                    } else {
                        issue.status.as_str()
                    };
                    let mut line = format!(
                        "       * Slot {} ({name}, {dialect}): {status}",
                        issue.slot + 1
                    );
                    if issue.fault_count > 0 {
                        let _ = write!(line, " (faults: {})", issue.fault_count);
                    }
                    if !issue.fault_breakdown.is_empty() {
                        let items: Vec<String> = issue
                            .fault_breakdown
                            .iter()
                            .filter(|(_, c)| *c > 0)
                            .map(|(k, c)| format!("{k}={c}"))
                            .collect();
                        if !items.is_empty() {
                            let _ = write!(line, " [{}]", items.join(", "));
                        }
                    }
                    if !issue.detail.is_empty() {
                        let _ = write!(line, " — {}", issue.detail);
                    }
                    let _ = writeln!(extra, "{line}");
                }
            } else if !part.scripts.is_empty() {
                let _ = writeln!(extra, "     - scripts: {}", part.scripts.join(", "));
            }
            for need in &part.needs {
                let _ = writeln!(extra, "     - needs: {need}");
            }
            if let Some(health) = &part.health_summary
                && !health.missing_files.is_empty()
            {
                let _ = writeln!(
                    extra,
                    "     - missing files ({}):",
                    health.missing_files.len()
                );
                for file in &health.missing_files {
                    let _ = writeln!(extra, "       * {file}");
                }
            }
        }
    }
    let has_part_issues = app.parts.iter().any(Part::has_health_warning);
    let _ = writeln!(extra, "\nDiagnostics ({}):", app.report.len());
    if app.report.is_empty() {
        if has_part_issues {
            let _ = writeln!(
                extra,
                "  No rack-level diagnostic entries; see part health issues above."
            );
        } else {
            let _ = writeln!(extra, "  Everything loaded as written.");
        }
    } else {
        for entry in &app.report {
            let _ = writeln!(extra, "  - {entry}");
        }
    }
    if !app.report_latent.is_empty() {
        let _ = writeln!(
            extra,
            "\nSkipped / Latent Diagnostics ({}):",
            app.report_latent.len()
        );
        for entry in &app.report_latent {
            let _ = writeln!(extra, "  - {entry}");
        }
    }
    let _ = writeln!(extra, "\nLibrary scan ({} folders):", app.folders.len());
    if app.folders.is_empty() {
        let _ = writeln!(extra, "  No library folder: none added and none found.");
    }
    for f in &app.folders {
        let auto = if f.auto { " [auto]" } else { "" };
        let _ = writeln!(extra, "  - {}{auto}: {}", f.path, f.status);
        if let Some(hint) = &f.hint {
            let _ = writeln!(extra, "      {hint}");
        }
    }
    if !app.scan_issues.is_empty() {
        let _ = writeln!(extra, "  Could not read ({}):", app.scan_issues.len());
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
    let params = Arc::clone(params);
    let _ = std::thread::Builder::new()
        .name("kontra-save-report".into())
        .spawn(
            move || match write_timestamped_report_in(&dir, unix_ts, &contents) {
                Ok(path) => {
                    params.shared.request(Request::Notice(format!(
                        "Saved diagnostics report to {}",
                        path.display()
                    )));
                    params.shared.wake_editor();
                }
                Err(err) => {
                    params.shared.request(Request::Notice(format!(
                        "Could not save diagnostics report in {}: {err}",
                        dir.display()
                    )));
                    params.shared.wake_editor();
                }
            },
        );
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_ui::app::{LibraryFolder, Part, PartHealth, ScriptIssue};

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

        let report = format_diagnostics_report(&app);

        assert!(report.contains("Kontakt NKI"), "{report}");
        assert!(
            report.contains("groups: 16 · zones: 412 / 420 prepared (8 dropped)"),
            "{report}"
        );
        assert!(report.contains("missing NCW sample (8)"), "{report}");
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
        assert!(report.contains("~/Kontakt: 3 libraries found"), "{report}");
        assert!(report.contains("~/Scripts/main.ksp:42"), "{report}");
        assert!(report.contains(r"~\Audio\IR\Cathedral.wav"), "{report}");
        assert!(report.contains("~/Samples: 2 libraries found"), "{report}");
        assert!(
            report.contains("/mnt/hdd/Kontakt: 5 libraries found"),
            "non-home paths must stay intact:\n{report}"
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
