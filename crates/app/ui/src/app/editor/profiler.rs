//! Live Telemetry & Resource Profiler Tab.
//!
//! Renders strictly real data projected from `EditorSnapshot` and `Part`:
//! - Active voice counts (total + per-group breakdown)
//! - Memory & disk streaming footprint (`ram_bytes`, `disk_bytes`, purged vs loaded zones/groups)
//! - Live script callback counts, faults, and measured `cpu_us` (never hardcoded `0.0 µs` fakes!)
//! - Patch diagnostic summary & delta count.

use kontra_protocol::edit::EditorSnapshot;
use morf::prelude::*;
use morf_kit::container::{bar, card, group, section, strip, strip_nowrap, well};
use morf_kit::{Face, Tokens, Tone, Type, dot, label};
use morf_kit_data::bars;

use super::super::Part;
use super::widgets::{WorkbenchUiState, format_bytes, kit_btn_soft};

#[allow(clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    p: &Part,
    snap: &EditorSnapshot,
    part: usize,
    state: &mut WorkbenchUiState,
) -> El {
    let total_zones = snap.zones.len();
    let purged_zones = snap.zones.iter().filter(|z| z.purged).count();
    let loaded_zones = total_zones.saturating_sub(purged_zones);

    let total_groups = snap.groups.len();
    let purged_groups = snap.groups.iter().filter(|g| g.purged).count();

    let total_script_runs: u64 = snap.scripts.iter().map(|s| u64::from(s.runs)).sum();
    let total_script_faults: u64 = snap.scripts.iter().map(|s| u64::from(s.faults)).sum();
    let total_script_cpu_us: f32 = snap.scripts.iter().map(|s| s.cpu_us).sum();

    let peak_level = p
        .level
        .iter()
        .flat_map(|lr| lr.iter().copied())
        .fold(0.0f64, f64::max);

    // --- 1. Live KPI Summary Cards ---
    let voice_card = card(
        t,
        [
            label(t, "Active Voices")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
            label(t, format!("{}", snap.active_voices))
                .ty(Type::Title)
                .face(Face::Mono)
                .tone(if snap.active_voices > 0 {
                    Tone::Accent
                } else {
                    Tone::Ink
                })
                .el(),
            label(t, format!("Peak {:+.1} dBFS", level_to_db(peak_level)))
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el(),
        ],
    );

    let mem_card = card(
        t,
        [
            label(t, "Sample Memory")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
            label(t, format_bytes(snap.ram_bytes))
                .ty(Type::Title)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el(),
            label(t, format!("Disk pool {}", format_bytes(snap.disk_bytes)))
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el(),
        ],
    );

    let zone_card = card(
        t,
        [
            label(t, "Zones Loaded / Purged")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
            label(t, format!("{loaded_zones} / {purged_zones}"))
                .ty(Type::Title)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el(),
            label(
                t,
                format!("{} groups ({} purged)", total_groups, purged_groups),
            )
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el(),
        ],
    );

    let script_cpu_label = if total_script_runs == 0 {
        "Idle (0 runs)".to_owned()
    } else {
        format!("{total_script_cpu_us:.1} µs")
    };
    let script_card = card(
        t,
        [
            label(t, "Script Runtime")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
            label(t, script_cpu_label)
                .ty(Type::Title)
                .face(Face::Mono)
                .tone(if total_script_faults > 0 {
                    Tone::Warning
                } else {
                    Tone::Ink
                })
                .el(),
            label(
                t,
                format!("{total_script_runs} runs · {total_script_faults} faults"),
            )
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el(),
        ],
    );

    // --- 2. Per-Group Voice & Memory Breakdown (`morf_kit_data::bars`) ---
    let max_group_voices = snap
        .groups
        .iter()
        .map(|g| g.active_voices)
        .max()
        .unwrap_or(1)
        .max(1);
    let voice_bars_data: Vec<(f32, Color)> = snap
        .groups
        .iter()
        .map(|g| {
            let frac = f32::from(g.active_voices) / f32::from(max_group_voices);
            let tone = if g.purged {
                Tone::Dim
            } else if g.active_voices > 0 {
                Tone::Accent
            } else {
                Tone::Success
            };
            (frac, t.tone(tone))
        })
        .collect();

    let mut group_rows: Vec<El> = Vec::with_capacity(snap.groups.len());
    for g in &snap.groups {
        let status = if g.purged {
            "PURGED"
        } else if g.muted {
            "MUTED"
        } else if g.active_voices > 0 {
            "ACTIVE"
        } else {
            "READY"
        };
        group_rows.push(bar(
            t,
            [strip_nowrap(
                t,
                [
                    dot(
                        t,
                        if g.active_voices > 0 {
                            Tone::Accent
                        } else if g.purged || g.muted {
                            Tone::Dim
                        } else {
                            Tone::Success
                        },
                    ),
                    label(t, format!("G{}: {}", g.index + 1, g.name))
                        .ty(Type::Caption)
                        .tone(Tone::Ink)
                        .el(),
                ],
            )],
            [label(
                t,
                format!(
                    "{}v · {}z · {} · {status}",
                    g.active_voices,
                    g.zone_count,
                    format_bytes(g.ram_bytes)
                ),
            )
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el()],
        ));
    }

    let group_breakdown = if group_rows.is_empty() {
        well(
            t,
            [label(t, "No groups loaded in this part.")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el()],
        )
    } else {
        card(
            t,
            [
                well(
                    t,
                    [bars(t, &voice_bars_data, Tone::Well).h(t.size.control * 2.5)],
                ),
                group(t, group_rows)
                    .max_h(t.size.control * 8.0)
                    .scroll_y()
                    .id(format!("ed-{part}-prof-groups-scroll")),
            ],
        )
    };

    // --- 3. Diagnostic Report ---
    let report_text = build_diagnostic_report(
        snap,
        loaded_zones,
        purged_zones,
        total_script_runs,
        total_script_faults,
        total_script_cpu_us,
    );
    let (copy_el, copy_hit) = kit_btn_soft(
        ui,
        t,
        format!("ed-{part}-prof-copy"),
        if state.report_copied {
            "Report Captured"
        } else {
            "Snapshot Report"
        },
    );
    if copy_hit {
        state.report_copied = true;
    }

    let report_lines: Vec<El> = report_text
        .lines()
        .map(|l| {
            label(t, l)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el()
        })
        .collect();

    group(
        t,
        [
            strip(t, [voice_card, mem_card, zone_card, script_card]),
            section(t, "Voice & Memory Breakdown by Group", [group_breakdown]),
            section(
                t,
                "Patch Diagnostics",
                [card(
                    t,
                    [
                        bar(
                            t,
                            [label(
                                t,
                                format!(
                                    "Revision #{} · {} delta edits · {} overrides",
                                    snap.revision, snap.delta_count, snap.override_count
                                ),
                            )
                            .ty(Type::Caption)
                            .face(Face::Mono)
                            .tone(Tone::Dim)
                            .el()],
                            [copy_el],
                        ),
                        well(t, report_lines),
                    ],
                )],
            ),
        ],
    )
}

fn level_to_db(linear: f64) -> f64 {
    if linear <= 1e-6 {
        -120.0
    } else {
        20.0 * linear.log10()
    }
}

fn build_diagnostic_report(
    snap: &EditorSnapshot,
    loaded_zones: usize,
    purged_zones: usize,
    script_runs: u64,
    script_faults: u64,
    script_cpu_us: f32,
) -> String {
    let format = if snap.format_tag.is_empty() {
        "Instrument"
    } else {
        snap.format_tag.as_str()
    };
    let lib = if snap.library_name.is_empty() {
        "Untitled Patch"
    } else {
        snap.library_name.as_str()
    };
    let script_line = if script_runs == 0 {
        format!(
            "Scripts: {} slots · idle (0 callbacks executed)",
            snap.scripts.len()
        )
    } else {
        format!(
            "Scripts: {} slots · {} runs · {} faults · {:.1} µs measured",
            snap.scripts.len(),
            script_runs,
            script_faults,
            script_cpu_us
        )
    };
    format!(
        "Patch: {lib} [{format}] (rev {})\n\
         Voices: {} active · Buses: {} · Groups: {} · FX slots: {} · Mod routes: {} · Macros: {}\n\
         Zones: {} loaded / {} purged · RAM: {} · Disk: {}\n\
         {script_line}\n\
         Delta: {} edits · {} pinned overrides · A/B={}",
        snap.revision,
        snap.active_voices,
        snap.buses.len(),
        snap.groups.len(),
        snap.effects.iter().filter(|e| !e.empty).count(),
        snap.mod_routes.len(),
        snap.macros.len(),
        loaded_zones,
        purged_zones,
        format_bytes(snap.ram_bytes),
        format_bytes(snap.disk_bytes),
        snap.delta_count,
        snap.override_count,
        if snap.ab_original {
            "Original"
        } else {
            "Edited"
        },
    )
}
