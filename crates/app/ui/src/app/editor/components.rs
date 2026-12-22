//! Mapping & Wave mode: interactive Key×Velocity mapping grid, waveform & loop
//! visualizer, and complete Zone parameter inspector.

use kontra_design::{a11y_button, activated, kit};
use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;

use super::super::Action;
use super::{drag_tx_id, emit_edit, mix_knobs, selected_group};
use crate::keyboard::note_name;
use crate::kit::{
    Role as SurfaceRole, button, container, dim, dim_body, edges, hstrip, htight, htight_wrap,
    ink_cap, latch, on_plane, on_raised, section, slider, vhair, vtight,
};
use crate::kit_editor::{mapping_canvas, wave_loop_canvas};
use crate::theme::{CONTROL, NOTCH, SPACE, part_color};

pub(super) fn view(
    ui: &mut Ui,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let grp = selected_group(selection);
    let automap_r = button(ui, format!("ed-{part}-automap"), "Auto-Map", false);
    if automap_r.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::AutoMapZones {
                group: grp,
                paths: Vec::new(),
            },
        );
    }

    let group_name = snap.groups.get(grp).map_or("Group 1", |g| g.name.as_str());
    let mut items = vec![
        hstrip([
            section(format!("Mapping & Wave · Group {}: {group_name}", grp + 1)),
            spacer(),
            automap_r.el,
        ])
        .w(Len::Pct(100.)),
    ];

    let group_zones: Vec<_> = snap.zones.iter().filter(|z| z.group == grp).collect();
    let group_color = part_color(grp);
    let selected_zone_idx = match selection.scope {
        EditScope::Zone { group, zone, .. }
            if group == grp && group_zones.iter().any(|z| z.index == zone) =>
        {
            Some(zone)
        }
        _ => group_zones.first().map(|z| z.index),
    };
    if group_zones.is_empty() {
        items.push(dim_body(
            "Select a group with zones to edit key/velocity ranges, sample offsets, and loops.",
        ));
        return container::card(&kit(), items);
    }

    let (map_el, picked_zone, map_edit) = mapping_canvas(
        ui,
        &format!("ed-{part}-map-{grp}"),
        &group_zones,
        selected_zone_idx,
        group_color,
    );
    if let Some(zone) = picked_zone {
        selection.scope = EditScope::Zone {
            part: part_u8,
            group: grp,
            zone,
        };
    }
    if let Some((tx_id, op)) = map_edit {
        emit_edit(out, part, tx_id, op);
    }
    items.push(map_el);

    if let Some(active) = selected_zone_idx.and_then(|i| group_zones.iter().find(|z| z.index == i))
    {
        let (wave_el, wave_edit) = wave_loop_canvas(
            ui,
            &format!("ed-{part}-wave-{}", active.index),
            active,
            group_color,
        );
        if let Some((tx_id, op)) = wave_edit {
            emit_edit(out, part, tx_id, op);
        }
        let zprefix = format!("ed-{part}-z-{}", active.index);
        let (mut klo, mut khi, mut root) = (
            f64::from(active.key_lo),
            f64::from(active.key_hi),
            f64::from(active.root),
        );
        let (mut vlo, mut vhi) = (f64::from(active.vel_lo), f64::from(active.vel_hi));
        let klo_r = slider(
            ui,
            format!("{zprefix}-klo"),
            "Low Key",
            &mut klo,
            0.0..=127.0,
            0.0,
            (84.0, CONTROL * 0.72),
        );
        let khi_r = slider(
            ui,
            format!("{zprefix}-khi"),
            "High Key",
            &mut khi,
            0.0..=127.0,
            127.0,
            (84.0, CONTROL * 0.72),
        );
        let root_r = slider(
            ui,
            format!("{zprefix}-root"),
            "Root Key",
            &mut root,
            0.0..=127.0,
            60.0,
            (84.0, CONTROL * 0.72),
        );
        if klo_r.changed || khi_r.changed || root_r.changed {
            let lo = (klo.round() as u8).min(127);
            emit_edit(
                out,
                part,
                drag_tx_id(part, 40, active.group, active.index),
                EditOp::SetZoneKeyRange {
                    group: active.group,
                    zone: active.index,
                    lo,
                    hi: (khi.round() as u8).clamp(lo, 127),
                    root: (root.round() as u8).min(127),
                },
            );
        }
        let vlo_r = slider(
            ui,
            format!("{zprefix}-vlo"),
            "Low Velocity",
            &mut vlo,
            0.0..=127.0,
            0.0,
            (72.0, CONTROL * 0.72),
        );
        let vhi_r = slider(
            ui,
            format!("{zprefix}-vhi"),
            "High Velocity",
            &mut vhi,
            0.0..=127.0,
            127.0,
            (72.0, CONTROL * 0.72),
        );
        if vlo_r.changed || vhi_r.changed {
            let lo = (vlo.round() as u8).min(127);
            emit_edit(
                out,
                part,
                drag_tx_id(part, 41, active.group, active.index),
                EditOp::SetZoneVelRange {
                    group: active.group,
                    zone: active.index,
                    lo,
                    hi: (vhi.round() as u8).clamp(lo, 127),
                },
            );
        }

        let mut mix = [
            f64::from(active.volume_db),
            f64::from(active.pan),
            f64::from(active.tune_semitones),
        ];
        let (mix_changed, mix_els) = mix_knobs(
            ui,
            &zprefix,
            ["Zone Vol", "Zone Pan", "Zone Tune"],
            &mut mix,
        );
        let rev_r = latch(
            ui,
            format!("{zprefix}-rev"),
            "Rev",
            "Reverse sample playback",
            active.reverse,
        );
        if mix_changed || rev_r.changed {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 42, active.group, active.index),
                EditOp::SetZoneMix {
                    group: active.group,
                    zone: active.index,
                    volume_db: mix[0] as f32,
                    pan: mix[1] as f32,
                    tune_semitones: mix[2] as f32,
                    reverse: active.reverse ^ rev_r.changed,
                },
            );
        }
        let purge_r = latch(
            ui,
            format!("{zprefix}-purge"),
            if active.purged { "Purged" } else { "Loaded" },
            "Purge zone sample from RAM",
            !active.purged,
        );
        if purge_r.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetZonePurged {
                    group: active.group,
                    zone: active.index,
                    purged: !active.purged,
                },
            );
        }
        let snap_r = button(ui, format!("{zprefix}-zsnap"), "Snap Loop 0X", false);
        if snap_r.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetZoneLoop {
                    group: active.group,
                    zone: active.index,
                    start: active.loop_start,
                    end: active.loop_end,
                    crossfade: active.loop_crossfade,
                    zero_crossing_snap: true,
                },
            );
        }

        let loop_badge = if active.loop_end > active.loop_start {
            format!(
                "Start {} · End {} · Loop {}..{} (xf {})",
                active.start, active.end, active.loop_start, active.loop_end, active.loop_crossfade
            )
        } else {
            format!("Start {} · End {} · One-shot", active.start, active.end)
        };
        items.push(on_raised(
            vtight([
                htight([
                    section(format!(
                        "Zone {} · {}",
                        active.index + 1,
                        active.sample_name
                    )),
                    spacer(),
                    dim(loop_badge).lines(1),
                    rev_r.el,
                    snap_r.el,
                    purge_r.el,
                ])
                .w(Len::Pct(100.)),
                wave_el,
                htight_wrap([
                    ink_cap(format!("Lo {}", note_name(active.key_lo)))
                        .w(kontra_design::EDITOR_NOTE_LABEL_W)
                        .shrink(0),
                    klo_r.el,
                    ink_cap(format!("Hi {}", note_name(active.key_hi)))
                        .w(kontra_design::EDITOR_NOTE_LABEL_W)
                        .shrink(0),
                    khi_r.el,
                    ink_cap(format!("Root {}", note_name(active.root)))
                        .w(kontra_design::EDITOR_ROOT_LABEL_W)
                        .shrink(0),
                    root_r.el,
                    dim(format!("Vel {}..{}", active.vel_lo, active.vel_hi)).shrink(0),
                    vlo_r.el,
                    vhi_r.el,
                ])
                .w(Len::Pct(100.)),
                container::strip(&kit(), mix_els).w(Len::Pct(100.)),
            ])
            .pad(SPACE),
        ));
    }

    let list_rows: Vec<El> = group_zones
        .iter()
        .map(|z| {
            let row_id = format!("ed-{part}-zone-row-{}", z.index);
            if activated(ui, &row_id) {
                selection.scope = EditScope::Zone {
                    part: part_u8,
                    group: z.group,
                    zone: z.index,
                };
            }
            let range = format!(
                "{}–{} (root {}) · vel {}–{} · {:+.1} dB",
                note_name(z.key_lo),
                note_name(z.key_hi),
                note_name(z.root),
                z.vel_lo,
                z.vel_hi,
                z.volume_db,
            );
            let body = htight([
                ink_cap(z.sample_name.clone()).lines(1).min_w(0).grow(1.),
                dim(range).lines(1).shrink(0),
            ])
            .pad(edges(NOTCH, SPACE, NOTCH, SPACE));
            if selected_zone_idx == Some(z.index) {
                on_raised(body)
            } else {
                on_plane(SurfaceRole::Group, body)
            }
            .id(row_id)
            .focusable()
            .cursor(Cursor::Pointer)
            .a11y(a11y_button(format!("Select zone {}", z.sample_name)))
        })
        .collect();
    items.push(
        vhair(list_rows)
            .w(Len::Pct(100.))
            .max_h(CONTROL * 13.0)
            .scroll_y()
            .scroll_key((part, grp))
            .id(format!("ed-{part}-zone-list-scroll")),
    );
    container::card(&kit(), items)
}
