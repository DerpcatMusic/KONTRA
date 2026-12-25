//! The Perf page: voices, memory, scripts and the groups they come from, read from
//! [`EditorSnapshot`]. `Copy report` puts the same numbers on the clipboard as text.

use kontra_design::tally;
use kontra_protocol::edit::EditorSnapshot;
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Tokens, Tone};

use super::super::Part;
use super::mapping_wave::{caption, flush_well, head, mono, stacked};
use super::widgets::{cell_grid, format_bytes, kit_btn_ghost};

/// A name and what was measured for it. Nothing here can be set, so it sits on the plane.
fn reading(t: &Tokens, name: &str, value: impl Into<String>, tone: Tone) -> El {
    strip_nowrap(
        t,
        [caption(t, name, Tone::Dim), spacer(), mono(t, value, tone)],
    )
    .pad((t.space.s, 0.0))
    .h(t.size.control)
}

pub(super) fn view(ui: &mut Ui, t: &Tokens, p: &Part, snap: &EditorSnapshot, part: usize) -> El {
    let purged_zones = snap.zones.iter().filter(|z| z.purged).count();
    let loaded_zones = snap.zones.len() - purged_zones;
    let purged_groups = snap.groups.iter().filter(|g| g.purged).count();
    let runs: u64 = snap.scripts.iter().map(|s| u64::from(s.runs)).sum();
    let faults: u64 = snap.scripts.iter().map(|s| u64::from(s.faults)).sum();
    let cpu_us: f32 = snap.scripts.iter().map(|s| s.cpu_us).sum();
    let peak = p.level.iter().flatten().copied().fold(0.0, f64::max);
    let fault_tone = if faults > 0 { Tone::Danger } else { Tone::Ink };

    let readings = [
        ("Voices", snap.active_voices.to_string(), Tone::Ink),
        ("Memory", format_bytes(snap.ram_bytes), Tone::Ink),
        ("Zones", loaded_zones.to_string(), Tone::Ink),
        ("Script time", format!("{cpu_us:.1} µs"), Tone::Ink),
        ("Peak", format!("{:+.1} dB", level_to_db(peak)), Tone::Ink),
        ("Disk", format_bytes(snap.disk_bytes), Tone::Ink),
        ("Purged", purged_zones.to_string(), Tone::Ink),
        ("Script faults", faults.to_string(), fault_tone),
    ]
    .map(|(name, value, tone)| reading(t, name, value, tone));

    let (copy_el, copy_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-prof-copy"), "Copy report");
    if copy_hit {
        ui.set_clipboard(build_diagnostic_report(
            snap,
            loaded_zones,
            purged_zones,
            runs,
            faults,
            cpu_us,
        ));
    }

    let groups = snap.groups.iter().map(|g| {
        let (state, tone) = if g.purged {
            ("Purged", Tone::Dim)
        } else if g.muted {
            ("Muted", Tone::Dim)
        } else {
            ("", Tone::Ink)
        };
        strip_nowrap(
            t,
            [
                caption(t, &g.name, tone).shrink(1.0).tip(g.name.clone()),
                caption(t, state, Tone::Dim),
                spacer(),
                tally(format!("{} voices", g.active_voices), "000 voices", tone),
                tally(format!("{} zones", g.zone_count), "00000 zones", Tone::Dim),
                tally(format_bytes(g.ram_bytes), "0000.0 MiB", Tone::Dim),
            ],
        )
        .pad((t.space.s, 0.0))
        .h(t.size.control)
        .shrink(0)
    });
    let groups: Vec<El> = groups.collect();

    stacked(
        t,
        [
            cell_grid(t, readings.into(), 4),
            head(
                t,
                [
                    caption(t, "Groups", Tone::Dim),
                    mono(
                        t,
                        format!("{} · {purged_groups} purged", snap.groups.len()),
                        Tone::Dim,
                    ),
                ],
                [copy_el.tip("Copy these readings as text")],
            ),
            flush_well(t, groups),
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
