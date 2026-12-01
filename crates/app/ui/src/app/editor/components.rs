//! Components pillar: Hierarchy Tree (`Part -> Group -> Zone`), interactive
//! Key×Velocity mapping canvas with edge-drag handles, Wave/Loop/Crossfade
//! canvas, and per-zone purge/audition controls.

use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;

use super::super::Action;
use crate::keyboard::note_name;
use crate::kit::{button, edges, interactive, latch, section};
use crate::kit_editor::{mapping_canvas, tree_row, wave_loop_canvas};
use crate::theme::{HAIR, SIDEBAR, SPACE, TIGHT, hairline, part_color, secondary};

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

    let mut tree_items = vec![section("Hierarchy")];
    if snap.groups.is_empty() {
        tree_items.push(body("No groups loaded.".to_owned()).fill(secondary()));
    } else {
        for g in &snap.groups {
            let is_sel = matches!(
                selection.scope,
                EditScope::Group { group, .. } if group == g.index
            );
            let badge = if g.fired_last_note {
                format!("{}z · {} · LIVE", g.zone_count, g.start_rule_summary)
            } else {
                format!("{}z · {}", g.zone_count, g.start_rule_summary)
            };
            let (row_el, clicked, mute_opt, solo_opt) = tree_row(
                ui,
                &format!("ed-{part}-grp-{}", g.index),
                0,
                &g.name,
                &badge,
                part_color(g.index),
                is_sel,
                Some(g.muted),
                Some(g.solo),
            );
            if clicked {
                selection.scope = EditScope::Group {
                    part: part_u8,
                    group: g.index,
                };
            }
            if let Some(muted) = mute_opt {
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::SetGroupMute {
                        group: g.index,
                        muted,
                    },
                });
            }
            if let Some(solo) = solo_opt {
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::SetGroupSolo {
                        group: g.index,
                        solo,
                    },
                });
            }
            tree_items.push(row_el);
        }
    }

    let tree_pane = col(tree_items)
        .gap(TIGHT)
        .pad(SPACE)
        .w(SIDEBAR)
        .shrink(0)
        .fill(Role::Surface)
        .stroke(hairline())
        .stroke_width(HAIR);

    let mut detail_items = Vec::new();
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
    detail_items.push(
        row![
            section(&format!("Group {} Zones & Wave", selected_group + 1)),
            spacer(),
            automap_r.el,
        ]
        .gap(SPACE)
        .align(Align::Center)
        .w(Len::Pct(100.)),
    );

    let group_zones: Vec<_> = snap
        .zones
        .iter()
        .filter(|z| z.group == selected_group)
        .take(32)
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
                "Select a group with zones to edit key/velocity ranges, loops, and purge state."
                    .to_owned(),
            )
            .fill(secondary()),
        );
    } else {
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

        if let Some(active) =
            selected_zone_idx.and_then(|i| group_zones.iter().find(|z| z.index == i))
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
            let loop_badge = if active.loop_end > active.loop_start {
                format!(
                    "Loop {}..{} · xf {}",
                    active.loop_start, active.loop_end, active.loop_crossfade
                )
            } else {
                "One-shot / Drag markers to loop".to_owned()
            };
            detail_items.push(
                col![
                    row![
                        section(&format!("Wave · {}", active.sample_name)),
                        spacer(),
                        caption(loop_badge).fill(secondary()).lines(1),
                    ]
                    .gap(SPACE)
                    .align(Align::Center)
                    .w(Len::Pct(100.)),
                    wave_el,
                ]
                .gap(TIGHT)
                .w(Len::Pct(100.)),
            );
        }

        for z in group_zones {
            let is_sel = selected_zone_idx == Some(z.index);
            let row_id = format!("ed-{part}-z-{}", z.index);
            if ui.get(row_id.as_str()).activated() {
                selection.scope = EditScope::Zone {
                    part: part_u8,
                    group: z.group,
                    zone: z.index,
                };
            }
            let key_span = format!(
                "{}–{} (root {}) · vel {}–{}",
                note_name(z.key_lo),
                note_name(z.key_hi),
                note_name(z.root),
                z.vel_lo,
                z.vel_hi
            );
            let loop_info = if z.loop_end > z.loop_start {
                format!(
                    "Loop {}..{} (xf {})",
                    z.loop_start, z.loop_end, z.loop_crossfade
                )
            } else {
                "One-shot".to_owned()
            };
            let purge_r = latch(
                ui,
                format!("ed-{part}-z-{}-purge", z.index),
                if z.purged { "Purged" } else { "Loaded" },
                "Toggle zone purge",
                z.purged,
            );
            if purge_r.changed {
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::SetZonePurged {
                        group: z.group,
                        zone: z.index,
                        purged: !z.purged,
                    },
                });
            }
            let snap_r = button(
                ui,
                format!("ed-{part}-z-{}-zsnap", z.index),
                "0-Snap",
                false,
            );
            if snap_r.changed {
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::SetZoneLoop {
                        group: z.group,
                        zone: z.index,
                        start: z.loop_start,
                        end: z.loop_end,
                        crossfade: z.loop_crossfade,
                        zero_crossing_snap: true,
                    },
                });
            }
            let aud_r = button(ui, format!("ed-{part}-z-{}-play", z.index), "Play", false);
            if aud_r.changed {
                out.push(Action::Audition {
                    part,
                    zone: z.index,
                });
            }
            let zrow = row![
                col![
                    body(z.sample_name.clone()).lines(1).min_w(0),
                    caption(format!("{key_span} · {loop_info}"))
                        .fill(secondary())
                        .lines(1),
                ]
                .gap(TIGHT)
                .grow(1.),
                aud_r.el,
                snap_r.el,
                purge_r.el,
            ]
            .gap(SPACE)
            .align(Align::Center)
            .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
            .fill(if is_sel { Role::Raised } else { Role::Surface })
            .stroke(hairline())
            .stroke_width(HAIR)
            .w(Len::Pct(100.))
            .focusable()
            .a11y(A11y::Button)
            .named(z.sample_name.clone())
            .id(row_id);
            detail_items.push(interactive(zrow));
        }
    }

    let detail_pane = col(detail_items)
        .gap(TIGHT)
        .pad(SPACE)
        .grow(1.)
        .min_w(0)
        .fill(Role::Surface)
        .stroke(hairline())
        .stroke_width(HAIR);

    row![tree_pane, detail_pane].gap(SPACE).w(Len::Pct(100.))
}
