//! Mapping & Wave mode: interactive Key×Velocity mapping grid, waveform & loop
//! visualizer, and complete Zone parameter inspector (Key/Vel/Root, Gain/Pan/Tune,
//! Reverse, Sample Start/End, Loop Start/End/Crossfade, Purge, Auto-Map).

use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;

use super::super::Action;
use super::{drag_tx_id, fx_chain, studio_knob};
use crate::keyboard::note_name;
use crate::kit::{button, edges, latch, section, slider};
use crate::kit_editor::{mapping_canvas, wave_loop_canvas};
use crate::theme::{
    CONTROL, HAIR, NOTCH, SPACE, TIGHT, hairline, part_color, raised, secondary, surface,
};
use kontra_design::{a11y_button, activated};

pub(super) fn view(
    ui: &mut Ui,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let selected_group = match selection.scope {
        EditScope::Group { group, .. } | EditScope::Zone { group, .. } => group,
        _ => 0,
    };

    let automap_r = button(ui, format!("ed-{part}-automap"), "Auto-Map", false);
    if automap_r.changed {
        out.push(Action::Edit {
            part,
            tx_id: 0,
            op: EditOp::AutoMapZones {
                group: selected_group,
                paths: Vec::new(),
            },
        });
    }

    let group_name = snap
        .groups
        .get(selected_group)
        .map_or("Group 1", |g| g.name.as_str());
    let mut detail_items = vec![
        row![
            section(format!(
                "Mapping & Wave · Group {}: {group_name}",
                selected_group + 1
            )),
            spacer(),
            automap_r.el,
        ]
        .gap(SPACE)
        .align(Align::Center)
        .w(Len::Pct(100.)),
    ];

    let group_zones: Vec<_> = snap
        .zones
        .iter()
        .filter(|z| z.group == selected_group)
        .collect();
    let group_color = part_color(selected_group);

    let selected_zone_idx = match selection.scope {
        EditScope::Zone { group, zone, .. }
            if group == selected_group && group_zones.iter().any(|z| z.index == zone) =>
        {
            Some(zone)
        }
        _ => group_zones.first().map(|z| z.index),
    };

    if group_zones.is_empty() {
        detail_items.push(
            body(
                "Select a group with zones to edit key/velocity ranges, sample offsets, and loops.",
            )
            .fill(secondary()),
        );
        return col(detail_items)
            .gap(SPACE)
            .pad(SPACE)
            .fill(surface())
            .stroke(hairline(), HAIR)
            .w(Len::Pct(100.));
    }

    let (map_el, picked_zone, map_edit) = mapping_canvas(
        ui,
        &format!("ed-{part}-map-{selected_group}"),
        &group_zones,
        selected_zone_idx,
        group_color,
    );
    if let Some(zone) = picked_zone {
        selection.scope = EditScope::Zone {
            part: part_u8,
            group: selected_group,
            zone,
        };
    }
    if let Some((tx_id, op)) = map_edit {
        out.push(Action::Edit { part, tx_id, op });
    }
    detail_items.push(map_el);

    if let Some(active) = selected_zone_idx.and_then(|i| group_zones.iter().find(|z| z.index == i))
    {
        let (wave_el, wave_edit) = wave_loop_canvas(
            ui,
            &format!("ed-{part}-wave-{}", active.index),
            active,
            group_color,
        );
        if let Some((tx_id, op)) = wave_edit {
            out.push(Action::Edit { part, tx_id, op });
        }

        // Zone Key / Velocity / Root Controls
        let mut klo = f64::from(active.key_lo);
        let mut khi = f64::from(active.key_hi);
        let mut root = f64::from(active.root);
        let mut vlo = f64::from(active.vel_lo);
        let mut vhi = f64::from(active.vel_hi);

        let klo_r = slider(
            ui,
            format!("ed-{part}-z-{}-klo", active.index),
            "Low Key",
            &mut klo,
            0.0..=127.0,
            0.0,
            (84.0, CONTROL * 0.72),
        );
        let khi_r = slider(
            ui,
            format!("ed-{part}-z-{}-khi", active.index),
            "High Key",
            &mut khi,
            0.0..=127.0,
            127.0,
            (84.0, CONTROL * 0.72),
        );
        let root_r = slider(
            ui,
            format!("ed-{part}-z-{}-root", active.index),
            "Root Key",
            &mut root,
            0.0..=127.0,
            60.0,
            (84.0, CONTROL * 0.72),
        );
        if klo_r.changed || khi_r.changed || root_r.changed {
            let lo = (klo.round() as u8).min(127);
            let hi = (khi.round() as u8).clamp(lo, 127);
            let rt = (root.round() as u8).min(127);
            out.push(Action::Edit {
                part,
                tx_id: drag_tx_id(part, 40, active.group, active.index),
                op: EditOp::SetZoneKeyRange {
                    group: active.group,
                    zone: active.index,
                    lo,
                    hi,
                    root: rt,
                },
            });
        }

        let vlo_r = slider(
            ui,
            format!("ed-{part}-z-{}-vlo", active.index),
            "Low Velocity",
            &mut vlo,
            0.0..=127.0,
            0.0,
            (72.0, CONTROL * 0.72),
        );
        let vhi_r = slider(
            ui,
            format!("ed-{part}-z-{}-vhi", active.index),
            "High Velocity",
            &mut vhi,
            0.0..=127.0,
            127.0,
            (72.0, CONTROL * 0.72),
        );
        if vlo_r.changed || vhi_r.changed {
            let lo = (vlo.round() as u8).min(127);
            let hi = (vhi.round() as u8).clamp(lo, 127);
            out.push(Action::Edit {
                part,
                tx_id: drag_tx_id(part, 41, active.group, active.index),
                op: EditOp::SetZoneVelRange {
                    group: active.group,
                    zone: active.index,
                    lo,
                    hi,
                },
            });
        }

        // Zone Mix (Vol, Pan, Tune, Reverse)
        let mut zvol = f64::from(active.volume_db);
        let mut zpan = f64::from(active.pan);
        let mut ztune = f64::from(active.tune_semitones);
        let zv_txt = format!("{:+.1} dB", zvol);
        let zp_txt = fx_chain::format_pan(zpan);
        let zt_txt = format!("{:+.1} st", ztune);

        let zv_r = studio_knob(
            ui,
            format!("ed-{part}-z-{}-vol", active.index),
            "Zone Vol",
            &zv_txt,
            &mut zvol,
            -60.0..=12.0,
            0.0,
        );
        let zp_r = studio_knob(
            ui,
            format!("ed-{part}-z-{}-pan", active.index),
            "Zone Pan",
            &zp_txt,
            &mut zpan,
            -1.0..=1.0,
            0.0,
        );
        let zt_r = studio_knob(
            ui,
            format!("ed-{part}-z-{}-tune", active.index),
            "Zone Tune",
            &zt_txt,
            &mut ztune,
            -24.0..=24.0,
            0.0,
        );
        let rev_r = latch(
            ui,
            format!("ed-{part}-z-{}-rev", active.index),
            "Rev",
            "Reverse sample playback",
            active.reverse,
        );
        if zv_r.changed || zp_r.changed || zt_r.changed || rev_r.changed {
            let reverse = if rev_r.changed {
                !active.reverse
            } else {
                active.reverse
            };
            out.push(Action::Edit {
                part,
                tx_id: drag_tx_id(part, 42, active.group, active.index),
                op: EditOp::SetZoneMix {
                    group: active.group,
                    zone: active.index,
                    volume_db: zvol as f32,
                    pan: zpan as f32,
                    tune_semitones: ztune as f32,
                    reverse,
                },
            });
        }

        let purge_r = latch(
            ui,
            format!("ed-{part}-z-{}-purge", active.index),
            if active.purged { "Purged" } else { "Loaded" },
            "Purge zone sample from RAM",
            !active.purged,
        );
        if purge_r.changed {
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::SetZonePurged {
                    group: active.group,
                    zone: active.index,
                    purged: !active.purged,
                },
            });
        }

        let snap_r = button(
            ui,
            format!("ed-{part}-z-{}-zsnap", active.index),
            "Snap Loop 0X",
            false,
        );
        if snap_r.changed {
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::SetZoneLoop {
                    group: active.group,
                    zone: active.index,
                    start: active.loop_start,
                    end: active.loop_end,
                    crossfade: active.loop_crossfade,
                    zero_crossing_snap: true,
                },
            });
        }

        let loop_badge = if active.loop_end > active.loop_start {
            format!(
                "Start {} · End {} · Loop {}..{} (xf {})",
                active.start, active.end, active.loop_start, active.loop_end, active.loop_crossfade
            )
        } else {
            format!("Start {} · End {} · One-shot", active.start, active.end)
        };

        let inspector = col![
            row![
                section(format!(
                    "Zone {} · {}",
                    active.index + 1,
                    active.sample_name
                )),
                spacer(),
                caption(loop_badge).fill(secondary()).lines(1),
                rev_r.el,
                snap_r.el,
                purge_r.el,
            ]
            .gap(TIGHT)
            .align(Align::Center)
            .w(Len::Pct(100.)),
            wave_el,
            row![
                caption(format!("Lo {}", note_name(active.key_lo)))
                    .w(kontra_design::EDITOR_NOTE_LABEL_W)
                    .shrink(0),
                klo_r.el,
                caption(format!("Hi {}", note_name(active.key_hi)))
                    .w(kontra_design::EDITOR_NOTE_LABEL_W)
                    .shrink(0),
                khi_r.el,
                caption(format!("Root {}", note_name(active.root)))
                    .w(kontra_design::EDITOR_ROOT_LABEL_W)
                    .shrink(0),
                root_r.el,
                caption(format!("Vel {}..{}", active.vel_lo, active.vel_hi))
                    .fill(secondary())
                    .shrink(0),
                vlo_r.el,
                vhi_r.el,
            ]
            .gap(TIGHT)
            .wrap()
            .align(Align::Center)
            .w(Len::Pct(100.)),
            row![zv_r.el, zp_r.el, zt_r.el]
                .gap(SPACE)
                .wrap()
                .w(Len::Pct(100.)),
        ]
        .gap(TIGHT)
        .pad(SPACE)
        .fill(raised())
        .stroke(hairline(), HAIR)
        .w(Len::Pct(100.));
        detail_items.push(inspector);
    }

    // Scrollable zone list below (all zones in the selected group accessible)
    let mut list_rows = Vec::with_capacity(group_zones.len());
    for z in &group_zones {
        let z_sel = selected_zone_idx == Some(z.index);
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
        list_rows.push(
            row![
                caption(z.sample_name.clone()).lines(1).min_w(0).grow(1.),
                caption(range).fill(secondary()).lines(1).shrink(0),
            ]
            .gap(TIGHT)
            .align(Align::Center)
            .pad(edges(NOTCH, SPACE, NOTCH, SPACE))
            .fill(if z_sel { raised() } else { surface() })
            .stroke(hairline(), HAIR)
            .w(Len::Pct(100.))
            .id(row_id)
            .focusable()
            .cursor(Cursor::Pointer)
            .a11y(a11y_button(format!("Select zone {}", z.sample_name))),
        );
    }
    const ZONE_LIST_MAX_H: f32 = 320.0;

    detail_items.push(
        col(list_rows)
            .gap(NOTCH)
            .w(Len::Pct(100.))
            .max_h(ZONE_LIST_MAX_H)
            .scroll_y()
            .scroll_key((part, selected_group))
            .id(format!("ed-{part}-zone-list-scroll")),
    );

    col(detail_items)
        .gap(SPACE)
        .pad(SPACE)
        .fill(surface())
        .stroke(hairline(), HAIR)
        .w(Len::Pct(100.))
}
