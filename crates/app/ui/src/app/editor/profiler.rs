//! Scoped per-part Health telemetry: voices, memory, zones, disk, scripts, and per-group
//! breakdown read from [`EditorSnapshot`]. Folded directly into [`crate::app::report`] so global
//! and per-part health live in one unified view.

use kontra_design::ui::{self, Plane, PressTone, TextSize, TextTone};
use kontra_design::{CONTROL, SPACE};
use kontra_protocol::edit::EditorSnapshot;
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Face, Tokens, Tone, Type, label};

use super::super::Part;
use super::grid;
use super::widgets::format_bytes;

/// A name and what was measured for it. Nothing here can be set, so it sits on `Plane::Panel`.
fn reading(t: &Tokens, name: &str, value: impl Into<String>, widest: &str, danger: bool) -> El {
    let val = if danger {
        label(t, value)
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Danger)
            .el()
            .lines(1)
            .reserve(widest)
            .text_align(TextAlign::End)
            .shrink(0)
    } else {
        ui::num(t, value, widest)
    };
    strip_nowrap(
        t,
        [
            ui::text(t, name, TextSize::Caption, TextTone::Secondary),
            spacer(),
            val,
        ],
    )
    .pad((SPACE, 0.0))
    .h(CONTROL)
}

pub(in crate::app) fn part_readings(
    ui: &mut Ui,
    t: &Tokens,
    p: &Part,
    snap: &EditorSnapshot,
    part: usize,
) -> El {
    let purged_zones = snap.zones.iter().filter(|z| z.purged).count();
    let loaded_zones = snap.zones.len() - purged_zones;
    let purged_groups = snap.groups.iter().filter(|g| g.purged).count();
    let runs: u64 = snap.scripts.iter().map(|s| u64::from(s.runs)).sum();
    let faults: u64 = snap.scripts.iter().map(|s| u64::from(s.faults)).sum();
    let cpu_us: f32 = snap.scripts.iter().map(|s| s.cpu_us).sum();
    let peak = p.level.iter().flatten().copied().fold(0.0, f64::max);

    let readings = [
        ("Voices", snap.active_voices.to_string(), "000", false),
        ("Memory", format_bytes(snap.ram_bytes), "0000.0 MiB", false),
        ("Zones", loaded_zones.to_string(), "00000", false),
        ("Script time", format!("{cpu_us:.1} µs"), "0000.0 µs", false),
        (
            "Peak",
            format!("{:+.1} dB", level_to_db(peak)),
            "-120.0 dB",
            false,
        ),
        ("Disk", format_bytes(snap.disk_bytes), "0000.0 MiB", false),
        ("Purged", purged_zones.to_string(), "00000", false),
        ("Script faults", faults.to_string(), "000", faults > 0),
    ]
    .map(|(name, value, widest, danger)| reading(t, name, value, widest, danger));

    let copy = ui::press(
        ui,
        t,
        format!("ed-{part}-prof-copy"),
        None,
        "Copy report",
        PressTone::Quiet,
    );
    if copy.changed {
        ui.set_clipboard(build_diagnostic_report(
            snap,
            loaded_zones,
            purged_zones,
            runs,
            faults,
            cpu_us,
        ));
    }

    let groups: Vec<El> = snap
        .groups
        .iter()
        .map(|g| {
            let (state, tone) = if g.purged {
                ("Purged", TextTone::Secondary)
            } else if g.muted {
                ("Muted", TextTone::Secondary)
            } else {
                ("", TextTone::Primary)
            };
            strip_nowrap(
                t,
                [
                    ui::text(t, &g.name, TextSize::Caption, tone)
                        .shrink(1.0)
                        .tip(g.name.clone()),
                    ui::text(t, state, TextSize::Caption, TextTone::Secondary),
                    spacer(),
                    ui::num(t, format!("{} voices", g.active_voices), "000 voices"),
                    ui::num(t, format!("{} zones", g.zone_count), "00000 zones"),
                    ui::num(t, format_bytes(g.ram_bytes), "0000.0 MiB"),
                ],
            )
            .pad((SPACE, 0.0))
            .h(CONTROL)
            .shrink(0)
        })
        .collect();

    let metrics_panel = ui::region(t, Plane::Panel, grid(t, readings.into(), 4));
    let groups_head = ui::head(
        t,
        Plane::Panel,
        strip_nowrap(
            t,
            [
                ui::text(t, "Groups", TextSize::Caption, TextTone::Secondary),
                ui::num(
                    t,
                    format!("{} · {purged_groups} purged", snap.groups.len()),
                    "00 · 00 purged",
                ),
            ],
        ),
        copy.el.tip("Copy these readings as text"),
    );
    let groups_well = ui::region(t, Plane::Well, ui::down(t, groups));

    ui::down(t, [metrics_panel, groups_head, groups_well])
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
