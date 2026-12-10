//! Falcon-style hierarchical Structure Tree for the unified Edit Tab:
//! `Instrument -> Buses & Auxes -> Groups / Layers -> Scripts`.

use kontra_protocol::edit::{
    EditOp, EditScope, EditorPillar, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::prelude::*;

use super::super::Action;
use crate::kit::{edges, section};
use crate::kit_editor::tree_row;
use crate::theme::{
    HAIR, MARK, NOTCH, SIDEBAR, SPACE, TIGHT, accent, hairline, ok, part_color, raised, secondary,
    surface, warning,
};
use kontra_design::{a11y_button, activated};

const TREE_WIDTH: f32 = SIDEBAR * 0.86;

/// Renders the persistent left Structure Tree sidebar.
pub(super) fn view(
    ui: &mut Ui,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let mut items = Vec::new();

    // 1. Instrument Root
    let inst_sel = matches!(selection.scope, EditScope::Part(_));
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
        inst_sel,
        None,
        None,
    );
    if inst_clicked {
        selection.scope = EditScope::Part(part_u8);
        selection.active_rack = EditorRack::Inserts;
    }
    items.push(section("Structure"));
    items.push(inst_row);

    // 2. Buses & Auxes (show up to 6 so Groups & Scripts remain visible above the fold)
    if !snap.buses.is_empty() {
        items.push(
            caption(format!("BUSES ({})", snap.buses.len()))
                .fill(secondary())
                .pad(edges(SPACE, 0., 0., NOTCH)),
        );
        for b in snap.buses.iter().take(6) {
            let is_sel = matches!(selection.scope, EditScope::Bus { bus, .. } if bus == b.index);
            let badge = format!("{:+.1} dB", b.volume_db);
            let (row_el, clicked, mute_opt, solo_opt) = tree_row(
                ui,
                &format!("ed-{part}-tree-bus-{}", b.index),
                1,
                &b.name,
                &badge,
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
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::SetBusMute {
                        bus: b.index,
                        muted,
                    },
                });
            }
            if let Some(solo) = solo_opt {
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::SetBusSolo { bus: b.index, solo },
                });
            }
            items.push(row_el);
        }
        if snap.buses.len() > 6 {
            items.push(
                caption(format!(
                    "+{} more buses (FX & Buses tab)",
                    snap.buses.len() - 6
                ))
                .fill(secondary())
                .pad(edges(0., 0., 0., SPACE)),
            );
        }
    }

    // 3. Groups / Layers
    let group_header = if selection.edit_all_groups {
        format!("GROUPS ({}) · ALL", snap.groups.len())
    } else {
        format!("GROUPS ({})", snap.groups.len())
    };
    items.push(
        caption(group_header)
            .fill(if selection.edit_all_groups {
                Fill::from(accent())
            } else {
                secondary()
            })
            .pad(edges(SPACE, 0., 0., NOTCH)),
    );
    if snap.groups.is_empty() {
        items.push(caption("No groups loaded.").fill(secondary()));
    } else {
        for g in snap.groups.iter().take(8) {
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
            items.push(row_el);
        }
        if snap.groups.len() > 8 {
            items.push(
                caption(format!("+{} more groups", snap.groups.len() - 8))
                    .fill(secondary())
                    .pad(edges(0., 0., 0., SPACE)),
            );
        }
    }

    // 4. Connected Script Slots
    items.push(
        caption(format!("SCRIPTS ({})", snap.scripts.len()))
            .fill(secondary())
            .pad(edges(SPACE, 0., 0., NOTCH)),
    );
    if snap.scripts.is_empty() {
        let add_id = format!("ed-{part}-tree-scr-empty");
        if activated(ui, &add_id) {
            selection.pillar = EditorPillar::Scripting;
        }
        items.push(
            caption("None · Click to add")
                .fill(secondary())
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
            let dot_fill = if s.bypassed {
                secondary()
            } else if s.faults > 0 {
                Fill::from(warning())
            } else {
                ok()
            };
            let is_sel = matches!(selection.scope, EditScope::Script { slot, .. } if slot == s.slot)
                && selection.pillar == EditorPillar::Scripting;
            let row_el = row![
                El::empty()
                    .w(MARK * 2.0)
                    .h(MARK * 2.0)
                    .radius(MARK)
                    .fill(dot_fill)
                    .shrink(0),
                caption(format!("{}. {}", s.slot + 1, s.name))
                    .lines(1)
                    .min_w(0)
                    .grow(1.),
                caption(s.language.clone()).fill(secondary()).shrink(0),
            ]
            .gap(TIGHT)
            .align(Align::Center)
            .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
            .fill(if is_sel { raised() } else { surface() })
            .stroke(hairline(), HAIR)
            .w(Len::Pct(100.))
            .id(sid)
            .focusable()
            .cursor(Cursor::Pointer)
            .a11y(a11y_button(format!("Script slot {}", s.slot + 1)));
            items.push(row_el);
        }
    }

    col(items)
        .gap(TIGHT)
        .pad(SPACE)
        .w(TREE_WIDTH)
        .shrink(0)
        .fill(surface())
        .stroke(hairline(), HAIR)
}
