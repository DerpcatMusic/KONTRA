//! Falcon-style hierarchical Structure Tree for the unified Edit Tab.

use kontra_design::{a11y_button, activated};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorPillar, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::prelude::*;

use super::super::Action;
use super::{emit_edit, script_dot};
use crate::kit::{
    Role as SurfaceRole, accent_cap, dim, edges, htight, ink_cap, on_plane, on_raised, section,
    vtight,
};
use crate::kit_editor::tree_row;
use crate::theme::{NOTCH, SIDEBAR, SPACE, TIGHT, accent, part_color};

const TREE_WIDTH: f32 = SIDEBAR * 0.86;
const TREE_MAX_H: f32 = 560.0;

pub(super) fn view(
    ui: &mut Ui,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let mut items = vec![section("Structure")];

    let inst_badge = if snap.active_voices > 0 {
        format!(
            "{:+.1} dB · {}v",
            snap.instrument_volume_db, snap.active_voices
        )
    } else {
        format!("{:+.1} dB", snap.instrument_volume_db)
    };
    let (inst_row, inst_clicked, _, _) = tree_row(
        ui,
        &format!("ed-{part}-tree-inst"),
        0,
        if snap.library_name.is_empty() {
            "Instrument"
        } else {
            &snap.library_name
        },
        &inst_badge,
        accent(),
        matches!(selection.scope, EditScope::Part(_)),
        None,
        None,
    );
    if inst_clicked {
        selection.scope = EditScope::Part(part_u8);
        selection.active_rack = EditorRack::Inserts;
    }
    items.push(inst_row);

    if !snap.buses.is_empty() {
        items.push(dim(format!("BUSES ({})", snap.buses.len())).pad(edges(SPACE, 0., 0., NOTCH)));
        for b in &snap.buses {
            let is_sel = matches!(selection.scope, EditScope::Bus { bus, .. } if bus == b.index);
            let (row_el, clicked, mute_opt, solo_opt) = tree_row(
                ui,
                &format!("ed-{part}-tree-bus-{}", b.index),
                1,
                &b.name,
                &format!("{:+.1} dB", b.volume_db),
                part_color(b.index + 8),
                is_sel,
                Some(b.muted),
                Some(b.solo),
            );
            if clicked {
                selection.scope = EditScope::Bus {
                    part: part_u8,
                    bus: b.index,
                };
                selection.active_rack = EditorRack::Bus(b.index);
            }
            if let Some(muted) = mute_opt {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetBusMute {
                        bus: b.index,
                        muted,
                    },
                );
            }
            if let Some(solo) = solo_opt {
                emit_edit(out, part, 0, EditOp::SetBusSolo { bus: b.index, solo });
            }
            items.push(row_el);
        }
    }

    let group_header = if selection.edit_all_groups {
        accent_cap(format!("GROUPS ({}) · ALL", snap.groups.len()))
    } else {
        dim(format!("GROUPS ({})", snap.groups.len()))
    };
    items.push(group_header.pad(edges(SPACE, 0., 0., NOTCH)));
    if snap.groups.is_empty() {
        items.push(dim("No groups loaded."));
    } else {
        for g in &snap.groups {
            let is_sel = matches!(
                selection.scope,
                EditScope::Group { group, .. } | EditScope::Zone { group, .. } if group == g.index
            );
            let badge = if g.active_voices > 0 {
                format!("{}z · {}v", g.zone_count, g.active_voices)
            } else if g.purged {
                format!("{}z · PRG", g.zone_count)
            } else {
                format!("{}z", g.zone_count)
            };
            let (row_el, clicked, mute_opt, solo_opt) = tree_row(
                ui,
                &format!("ed-{part}-tree-grp-{}", g.index),
                1,
                &g.name,
                &badge,
                part_color(g.index),
                is_sel || selection.edit_all_groups,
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
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetGroupMute {
                        group: g.index,
                        muted,
                    },
                );
            }
            if let Some(solo) = solo_opt {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetGroupSolo {
                        group: g.index,
                        solo,
                    },
                );
            }
            items.push(row_el);
        }
    }

    items.push(dim(format!("SCRIPTS ({})", snap.scripts.len())).pad(edges(SPACE, 0., 0., NOTCH)));
    if snap.scripts.is_empty() {
        let add_id = format!("ed-{part}-tree-scr-empty");
        if activated(ui, &add_id) {
            selection.pillar = EditorPillar::Scripting;
        }
        items.push(
            dim("None · Click to add")
                .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
                .id(add_id)
                .focusable()
                .cursor(Cursor::Pointer)
                .a11y(a11y_button("Open script editor")),
        );
    } else {
        for s in &snap.scripts {
            let sid = format!("ed-{part}-tree-scr-{}", s.slot);
            if activated(ui, &sid) {
                selection.scope = EditScope::Script {
                    part: part_u8,
                    slot: s.slot,
                };
                selection.script_slot = s.slot;
                selection.pillar = EditorPillar::Scripting;
            }
            let is_sel = matches!(selection.scope, EditScope::Script { slot, .. } if slot == s.slot)
                && selection.pillar == EditorPillar::Scripting;
            let row_body = htight([
                script_dot(s.bypassed, s.faults),
                ink_cap(format!("{}. {}", s.slot + 1, s.name))
                    .lines(1)
                    .min_w(0)
                    .grow(1.),
                dim(s.language.clone()).shrink(0),
            ])
            .pad(edges(TIGHT, SPACE, TIGHT, SPACE));
            items.push(
                if is_sel {
                    on_raised(row_body)
                } else {
                    on_plane(SurfaceRole::Group, row_body)
                }
                .id(sid)
                .focusable()
                .cursor(Cursor::Pointer)
                .a11y(a11y_button(format!("Script slot {}", s.slot + 1))),
            );
        }
    }

    on_plane(
        SurfaceRole::Group,
        vtight(items).pad(SPACE).w(TREE_WIDTH).max_h(TREE_MAX_H),
    )
    .shrink(0)
    .scroll_y()
    .id(format!("ed-{part}-tree-scroll"))
}
