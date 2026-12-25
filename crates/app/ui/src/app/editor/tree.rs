//! Hierarchical Structure Tree:
//! `Instrument -> Buses -> Groups -> Zones -> Scripts -> Macros`.
//!
//! 100% live-wired to Lane D CRUD `EditOp`s (`AddGroup`, `RemoveGroup`, `RenameGroup`,
//! `AddBus`, `RemoveBus`, `SetBusOutput`, `SetBusMute`, `SetBusSolo`, `SetGroupMute`,
//! `SetGroupSolo`, `SetGroupPurged`, `AddZone`, `RemoveZone`, `SetZonePurged`, `AddMacro`)
//! with inline `morf_kit_entry::entry` group rename and right-click `action_menu_at`
//! context menus.

use kontra_protocol::edit::{
    EditOp, EditScope, EditorPillar, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::container::{self, group, inspector, strip_nowrap};
use morf_kit::{Face, Role, Skin, Tokens, Tone, Type, activated, dot, label};
use morf_kit_controls::ToggleStyle;
use morf_kit_entry::{EntryOpts, entry};
use morf_kit_overlay::{MenuItem, context_menu, heading, item, separator, submenu};

use super::super::Action;
use super::widgets::{
    TreeContextTarget, WorkbenchTab, WorkbenchUiState, emit_edit, kit_btn_danger, kit_btn_ghost,
    kit_btn_soft, kit_toggle, selected_group, status_dot,
};

#[derive(Debug, Clone)]
enum TreeCtxAction {
    FocusBusFx(usize),
    SetBusOutput(usize, u8),
    ToggleBusMute(usize, bool),
    ToggleBusSolo(usize, bool),
    RemoveBus(usize),
    StartRenameGroup(usize, String),
    AddZoneToGroup(usize),
    ToggleGroupMute(usize, bool),
    ToggleGroupSolo(usize, bool),
    ToggleGroupPurge(usize, bool),
    OpenGroupMapping(usize),
    RemoveGroup(usize),
    EditZone(usize, usize),
    RevealSample(String),
    ToggleZonePurge(usize, usize, bool),
    RemoveZone(usize, usize),
}

/// Returns `Some(raw)` when `raw` points to a real sample or container file on disk
/// (including `container.nkx::sample.ncw` or `Bank.ufs/Samples/a.wav` virtual paths).
pub(super) fn existing_sample_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .split_once("::")
        .map_or(trimmed, |(container, _)| container);
    let path = std::path::Path::new(base);
    if path.exists() {
        return Some(trimmed.to_owned());
    }
    if base.contains(['/', '\\'])
        && path
            .ancestors()
            .skip(1)
            .any(|a| !a.as_os_str().is_empty() && a.is_file())
    {
        return Some(trimmed.to_owned());
    }
    None
}

fn tree_row_shell(t: &Tokens, selected: bool, body: El) -> El {
    let role = if selected { Role::Control } else { Role::Group };
    Skin::new(role).apply(t, body)
}

#[allow(clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let mut sections: Vec<El> = Vec::new();

    // --- 1. Instrument Root ---
    let inst_id = format!("ed-{part}-tree-inst");
    if activated(ui, &inst_id) {
        selection.scope = EditScope::Part(part_u8);
    }
    let inst_sel = matches!(selection.scope, EditScope::Part(_));
    let inst_name = if snap.library_name.is_empty() {
        "Instrument"
    } else {
        snap.library_name.as_str()
    };
    let inst_row = tree_row_shell(
        t,
        inst_sel,
        container::bar(
            t,
            [
                dot(t, Tone::Accent),
                label(t, inst_name).ty(Type::Label).tone(Tone::Ink).el(),
            ],
            [label(t, format!("{}v", snap.active_voices))
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()],
        ),
    )
    .id(&inst_id)
    .control(A11y::new("Select instrument root", "button"));
    sections.push(inst_row);

    // --- 2. Buses Section ---
    let (add_bus_el, add_bus_hit) = kit_btn_soft(ui, t, format!("ed-{part}-tree-add-bus"), "+ Bus");
    if add_bus_hit {
        emit_edit(
            out,
            part,
            0,
            EditOp::AddBus {
                name: format!("Bus {}", snap.buses.len() + 1),
            },
        );
    }
    let mut bus_rows: Vec<El> = vec![container::bar(
        t,
        [label(t, format!("Buses ({})", snap.buses.len()))
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el()],
        [add_bus_el],
    )];

    if snap.buses.is_empty() {
        bus_rows.push(
            label(t, "No buses — click + Bus to create one.")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
        );
    } else {
        for b in &snap.buses {
            let row_id = format!("ed-{part}-tree-bus-{}", b.index);
            if activated(ui, &row_id) {
                selection.scope = EditScope::Bus {
                    part: part_u8,
                    bus: b.index,
                };
                selection.active_rack = EditorRack::Bus(b.index);
            }
            if ui.clicked_with(&row_id, Button::Secondary) {
                state.tree_menu_target = Some(TreeContextTarget::Bus(b.index));
                state.tree_menu_open = true;
                if let Some(p) = ui.last_pointer() {
                    state.tree_menu_pos = Point::new(p.x, p.y);
                }
            }
            let is_sel = matches!(selection.scope, EditScope::Bus { bus, .. } if bus == b.index);

            let (out_el, out_hit) = kit_btn_ghost(
                ui,
                t,
                format!("ed-{part}-tree-bus-{}-out", b.index),
                &format!("st.{}", u16::from(b.output) + 1),
            );
            if out_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetBusOutput {
                        bus: b.index,
                        output: (b.output + 1) % 16,
                    },
                );
            }

            let (mute_el, mute_hit) = kit_toggle(
                ui,
                t,
                format!("ed-{part}-tree-bus-{}-m", b.index),
                "M",
                b.muted,
                ToggleStyle::latch(Tone::Warning),
            );
            if mute_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetBusMute {
                        bus: b.index,
                        muted: !b.muted,
                    },
                );
            }

            let (solo_el, solo_hit) = kit_toggle(
                ui,
                t,
                format!("ed-{part}-tree-bus-{}-s", b.index),
                "S",
                b.solo,
                ToggleStyle::latch(Tone::Accent),
            );
            if solo_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetBusSolo {
                        bus: b.index,
                        solo: !b.solo,
                    },
                );
            }

            let (del_el, del_hit) =
                kit_btn_danger(ui, t, format!("ed-{part}-tree-bus-{}-del", b.index), "×");
            if del_hit {
                emit_edit(out, part, 0, EditOp::RemoveBus { bus: b.index });
            }

            let name_el = strip_nowrap(
                t,
                [
                    dot(
                        t,
                        if b.muted {
                            Tone::Dim
                        } else if b.solo {
                            Tone::Accent
                        } else {
                            Tone::Success
                        },
                    ),
                    label(t, &b.name)
                        .ty(Type::Label)
                        .tone(if b.muted { Tone::Dim } else { Tone::Ink })
                        .el()
                        .lines(1)
                        .grow(1.0),
                ],
            )
            .grow(1.0)
            .id(&row_id)
            .control(A11y::new(format!("Select bus {}", b.name), "button"));

            bus_rows.push(tree_row_shell(
                t,
                is_sel,
                container::bar(t, [name_el], [out_el, mute_el, solo_el, del_el]),
            ));
        }
    }
    sections.push(group(t, bus_rows));

    // --- 3. Groups Section ---
    let (add_grp_el, add_grp_hit) =
        kit_btn_soft(ui, t, format!("ed-{part}-tree-add-grp"), "+ Group");
    if add_grp_hit {
        emit_edit(
            out,
            part,
            0,
            EditOp::AddGroup {
                name: format!("Group {}", snap.groups.len() + 1),
            },
        );
    }
    let grp_title = if selection.edit_all_groups {
        format!("Groups ({}) · ALL", snap.groups.len())
    } else {
        format!("Groups ({})", snap.groups.len())
    };
    let mut grp_rows: Vec<El> = vec![container::bar(
        t,
        [label(t, grp_title)
            .ty(Type::Caption)
            .tone(if selection.edit_all_groups {
                Tone::Warning
            } else {
                Tone::Dim
            })
            .el()],
        [add_grp_el],
    )];

    if snap.groups.is_empty() {
        grp_rows.push(
            label(t, "No groups — click + Group to create one.")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
        );
    } else {
        for g in &snap.groups {
            let row_id = format!("ed-{part}-tree-grp-{}", g.index);
            if activated(ui, &row_id) {
                selection.scope = EditScope::Group {
                    part: part_u8,
                    group: g.index,
                };
            }
            if ui.double_click(&row_id) {
                state.renaming_group = Some(g.index);
                state.rename_buf = g.name.clone();
            }
            if ui.clicked_with(&row_id, Button::Secondary) {
                state.tree_menu_target = Some(TreeContextTarget::Group(g.index));
                state.tree_menu_open = true;
                if let Some(p) = ui.last_pointer() {
                    state.tree_menu_pos = Point::new(p.x, p.y);
                }
            }
            let is_sel = matches!(
                selection.scope,
                EditScope::Group { group, .. } | EditScope::Zone { group, .. } if group == g.index
            );

            let (mute_el, mute_hit) = kit_toggle(
                ui,
                t,
                format!("ed-{part}-tree-grp-{}-m", g.index),
                "M",
                g.muted,
                ToggleStyle::latch(Tone::Warning),
            );
            if mute_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetGroupMute {
                        group: g.index,
                        muted: !g.muted,
                    },
                );
            }

            let (solo_el, solo_hit) = kit_toggle(
                ui,
                t,
                format!("ed-{part}-tree-grp-{}-s", g.index),
                "S",
                g.solo,
                ToggleStyle::latch(Tone::Accent),
            );
            if solo_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetGroupSolo {
                        group: g.index,
                        solo: !g.solo,
                    },
                );
            }

            let (purge_el, purge_hit) = kit_toggle(
                ui,
                t,
                format!("ed-{part}-tree-grp-{}-p", g.index),
                "P",
                g.purged,
                ToggleStyle::neutral(),
            );
            if purge_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetGroupPurged {
                        group: g.index,
                        purged: !g.purged,
                    },
                );
            }

            let (del_el, del_hit) =
                kit_btn_danger(ui, t, format!("ed-{part}-tree-grp-{}-del", g.index), "×");
            if del_hit {
                emit_edit(out, part, 0, EditOp::RemoveGroup { group: g.index });
            }

            let badge = if g.active_voices > 0 {
                format!("{}z·{}v", g.zone_count, g.active_voices)
            } else if g.purged {
                format!("{}z·PRG", g.zone_count)
            } else {
                format!("{}z", g.zone_count)
            };

            let lead = if state.renaming_group == Some(g.index) {
                let rename_id = format!("ed-{part}-tree-grp-{}-rename", g.index);
                let opts = EntryOpts {
                    placeholder: "Group name".to_owned(),
                    ..EntryOpts::default()
                };
                let r = entry(ui, t, &rename_id, &mut state.rename_buf, &opts);
                if r.submitted {
                    let trimmed = state.rename_buf.trim().to_owned();
                    if !trimmed.is_empty() {
                        emit_edit(
                            out,
                            part,
                            0,
                            EditOp::RenameGroup {
                                group: g.index,
                                name: trimmed,
                            },
                        );
                    }
                    state.renaming_group = None;
                }
                let (ok_el, ok_hit) = kit_btn_ghost(
                    ui,
                    t,
                    format!("ed-{part}-tree-grp-{}-rename-ok", g.index),
                    "✓",
                );
                if ok_hit {
                    let trimmed = state.rename_buf.trim().to_owned();
                    if !trimmed.is_empty() {
                        emit_edit(
                            out,
                            part,
                            0,
                            EditOp::RenameGroup {
                                group: g.index,
                                name: trimmed,
                            },
                        );
                    }
                    state.renaming_group = None;
                }
                strip_nowrap(t, [r.el.grow(1.0), ok_el]).grow(1.0)
            } else {
                strip_nowrap(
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
                        label(t, &g.name)
                            .ty(Type::Label)
                            .tone(if g.muted || g.purged {
                                Tone::Dim
                            } else {
                                Tone::Ink
                            })
                            .el()
                            .lines(1)
                            .grow(1.0),
                        label(t, badge)
                            .ty(Type::Caption)
                            .face(Face::Mono)
                            .tone(Tone::Dim)
                            .el()
                            .shrink(0),
                    ],
                )
                .grow(1.0)
                .id(&row_id)
                .control(A11y::new(format!("Select group {}", g.name), "button"))
            };

            grp_rows.push(tree_row_shell(
                t,
                is_sel || selection.edit_all_groups,
                container::bar(t, [lead], [mute_el, solo_el, purge_el, del_el]),
            ));
        }
    }
    sections.push(group(t, grp_rows));

    // --- 4. Zones of Active Group ---
    let cur_grp = selected_group(selection);
    let grp_zones: Vec<_> = snap.zones.iter().filter(|z| z.group == cur_grp).collect();
    let mut zone_rows: Vec<El> = vec![
        label(t, format!("Zones · G{} ({})", cur_grp + 1, grp_zones.len()))
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el(),
    ];

    if grp_zones.is_empty() {
        zone_rows.push(
            label(t, "No zones in group.")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
        );
    } else {
        for z in grp_zones {
            let zid = format!("ed-{part}-tree-zone-{}-{}", z.group, z.index);
            if activated(ui, &zid) {
                selection.scope = EditScope::Zone {
                    part: part_u8,
                    group: z.group,
                    zone: z.index,
                };
                selection.pillar = EditorPillar::Components;
                state.sub_tab = WorkbenchTab::MapWave;
                state.last_pillar = EditorPillar::Components;
            }
            if ui.clicked_with(&zid, Button::Secondary) {
                state.tree_menu_target = Some(TreeContextTarget::Zone {
                    group: z.group,
                    zone: z.index,
                });
                state.tree_menu_open = true;
                if let Some(p) = ui.last_pointer() {
                    state.tree_menu_pos = Point::new(p.x, p.y);
                }
            }
            let is_sel = matches!(
                selection.scope,
                EditScope::Zone { group, zone, .. } if group == z.group && zone == z.index
            );
            let name = if z.sample_name.is_empty() {
                format!("Zone {}", z.index + 1)
            } else {
                z.sample_name.clone()
            };
            zone_rows.push(
                tree_row_shell(
                    t,
                    is_sel,
                    container::bar(
                        t,
                        [label(t, name)
                            .ty(Type::Caption)
                            .tone(if z.purged { Tone::Dim } else { Tone::Ink })
                            .el()
                            .lines(1)],
                        [label(t, format!("{}–{}", z.key_lo, z.key_hi))
                            .ty(Type::Caption)
                            .face(Face::Mono)
                            .tone(Tone::Dim)
                            .el()],
                    ),
                )
                .id(&zid)
                .control(A11y::new(format!("Select zone {}", z.index + 1), "button")),
            );
        }
    }
    sections.push(group(t, zone_rows));

    // --- 5. Scripts Section ---
    let mut script_rows: Vec<El> = vec![
        label(t, format!("Scripts ({})", snap.scripts.len()))
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el(),
    ];
    if snap.scripts.is_empty() {
        let (open_scr_el, open_scr_hit) = kit_btn_ghost(
            ui,
            t,
            format!("ed-{part}-tree-scr-empty"),
            "Open Script Editor",
        );
        if open_scr_hit {
            selection.pillar = EditorPillar::Scripting;
            state.sub_tab = WorkbenchTab::Scripts;
            state.last_pillar = EditorPillar::Scripting;
        }
        script_rows.push(open_scr_el);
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
                state.sub_tab = WorkbenchTab::Scripts;
                state.last_pillar = EditorPillar::Scripting;
            }
            let is_sel = matches!(selection.scope, EditScope::Script { slot, .. } if slot == s.slot)
                && state.sub_tab == WorkbenchTab::Scripts;
            script_rows.push(
                tree_row_shell(
                    t,
                    is_sel,
                    container::bar(
                        t,
                        [
                            status_dot(t, s.bypassed, s.faults),
                            label(t, format!("{}. {}", s.slot + 1, s.name))
                                .ty(Type::Caption)
                                .tone(Tone::Ink)
                                .el()
                                .lines(1),
                        ],
                        [label(t, &s.language)
                            .ty(Type::Caption)
                            .face(Face::Mono)
                            .tone(Tone::Dim)
                            .el()],
                    ),
                )
                .id(&sid)
                .control(A11y::new(
                    format!("Select script slot {}", s.slot + 1),
                    "button",
                )),
            );
        }
    }
    sections.push(group(t, script_rows));

    // --- 6. Macros Section ---
    let (add_mac_el, add_mac_hit) =
        kit_btn_soft(ui, t, format!("ed-{part}-tree-add-macro"), "+ Macro");
    if add_mac_hit {
        emit_edit(
            out,
            part,
            0,
            EditOp::AddMacro {
                name: format!("Macro {}", snap.macros.len() + 1),
                default_value: 0.5,
            },
        );
        state.sub_tab = WorkbenchTab::MacrosUi;
    }
    let mut macro_rows: Vec<El> = vec![container::bar(
        t,
        [label(t, format!("Macros ({})", snap.macros.len()))
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el()],
        [add_mac_el],
    )];
    for m in &snap.macros {
        let mid = format!("ed-{part}-tree-macro-{}", m.index);
        if activated(ui, &mid) {
            state.macro_selected = m.index;
            state.sub_tab = WorkbenchTab::MacrosUi;
        }
        let is_sel = state.sub_tab == WorkbenchTab::MacrosUi && state.macro_selected == m.index;
        macro_rows.push(
            tree_row_shell(
                t,
                is_sel,
                container::bar(
                    t,
                    [label(t, &m.name).ty(Type::Caption).tone(Tone::Ink).el()],
                    [label(t, format!("{} binds", m.bindings.len()))
                        .ty(Type::Caption)
                        .face(Face::Mono)
                        .tone(Tone::Dim)
                        .el()],
                ),
            )
            .id(&mid)
            .control(A11y::new(format!("Select macro {}", m.name), "button")),
        );
    }
    sections.push(group(t, macro_rows));

    // --- 7. Right-Click Context Menu (`morf_kit_overlay::context_menu`) ---
    let menu_anchor = format!("ed-{part}-tree-ctx");
    let menu_items = build_context_menu_items(snap, state.tree_menu_target);
    let (menu_el, picked_action) = context_menu(
        ui,
        t,
        &menu_anchor,
        state.tree_menu_pos,
        &mut state.tree_menu_open,
        menu_items,
    );
    if let Some(action) = picked_action {
        apply_context_action(action, part, part_u8, selection, state, out);
    }

    let scroll_tree = inspector(t, sections)
        .scroll_y()
        .id(format!("ed-{part}-tree-scroll"));

    stack![scroll_tree, menu_el]
}

fn build_context_menu_items(
    snap: &EditorSnapshot,
    target: Option<TreeContextTarget>,
) -> Vec<MenuItem<TreeCtxAction>> {
    match target {
        Some(TreeContextTarget::Bus(bus_idx)) => {
            let Some(bus) = snap.buses.iter().find(|b| b.index == bus_idx) else {
                return Vec::new();
            };
            let outs: Vec<MenuItem<TreeCtxAction>> = (0u8..16)
                .map(|o| {
                    item(
                        format!("st.{}", u16::from(o) + 1),
                        TreeCtxAction::SetBusOutput(bus_idx, o),
                    )
                    .selected(bus.output == o)
                })
                .collect();
            vec![
                heading(format!("Bus: {}", bus.name)),
                item("Inspect Bus FX", TreeCtxAction::FocusBusFx(bus_idx)),
                submenu("Output Pair", outs),
                separator(),
                item(
                    "Mute Bus",
                    TreeCtxAction::ToggleBusMute(bus_idx, !bus.muted),
                )
                .toggle(bus.muted),
                item("Solo Bus", TreeCtxAction::ToggleBusSolo(bus_idx, !bus.solo)).toggle(bus.solo),
                separator(),
                item("Remove Bus", TreeCtxAction::RemoveBus(bus_idx)),
            ]
        }
        Some(TreeContextTarget::Group(grp_idx)) => {
            let Some(grp) = snap.groups.iter().find(|g| g.index == grp_idx) else {
                return Vec::new();
            };
            vec![
                heading(format!("Group: {}", grp.name)),
                item(
                    "Rename Group",
                    TreeCtxAction::StartRenameGroup(grp_idx, grp.name.clone()),
                ),
                item("Open Map & Wave", TreeCtxAction::OpenGroupMapping(grp_idx)),
                item("Add Zone", TreeCtxAction::AddZoneToGroup(grp_idx)),
                separator(),
                item(
                    "Mute Group",
                    TreeCtxAction::ToggleGroupMute(grp_idx, !grp.muted),
                )
                .toggle(grp.muted),
                item(
                    "Solo Group",
                    TreeCtxAction::ToggleGroupSolo(grp_idx, !grp.solo),
                )
                .toggle(grp.solo),
                item(
                    "Purge Group Samples",
                    TreeCtxAction::ToggleGroupPurge(grp_idx, !grp.purged),
                )
                .toggle(grp.purged),
                separator(),
                item("Remove Group", TreeCtxAction::RemoveGroup(grp_idx)),
            ]
        }
        Some(TreeContextTarget::Zone { group, zone }) => {
            let Some(z) = snap
                .zones
                .iter()
                .find(|z| z.group == group && z.index == zone)
            else {
                return Vec::new();
            };
            let mut rows = vec![
                heading(format!("Zone {}: {}", z.index + 1, z.sample_name)),
                item(
                    "Inspect in Map & Wave",
                    TreeCtxAction::EditZone(group, zone),
                ),
            ];
            if let Some(sample_path) = existing_sample_path(&z.sample_name) {
                rows.push(item(
                    "Open Sample Location",
                    TreeCtxAction::RevealSample(sample_path),
                ));
            }
            rows.push(
                item(
                    "Purge Sample",
                    TreeCtxAction::ToggleZonePurge(group, zone, !z.purged),
                )
                .toggle(z.purged),
            );
            rows.push(separator());
            rows.push(item("Remove Zone", TreeCtxAction::RemoveZone(group, zone)));
            rows
        }
        None => Vec::new(),
    }
}

fn apply_context_action(
    action: TreeCtxAction,
    part: usize,
    part_u8: u8,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) {
    match action {
        TreeCtxAction::FocusBusFx(bus) => {
            selection.scope = EditScope::Bus { part: part_u8, bus };
            selection.active_rack = EditorRack::Bus(bus);
            selection.pillar = EditorPillar::Processing;
            state.sub_tab = WorkbenchTab::FxBuses;
            state.last_pillar = EditorPillar::Processing;
        }
        TreeCtxAction::SetBusOutput(bus, output) => {
            emit_edit(out, part, 0, EditOp::SetBusOutput { bus, output });
        }
        TreeCtxAction::ToggleBusMute(bus, muted) => {
            emit_edit(out, part, 0, EditOp::SetBusMute { bus, muted });
        }
        TreeCtxAction::ToggleBusSolo(bus, solo) => {
            emit_edit(out, part, 0, EditOp::SetBusSolo { bus, solo });
        }
        TreeCtxAction::RemoveBus(bus) => {
            emit_edit(out, part, 0, EditOp::RemoveBus { bus });
        }
        TreeCtxAction::StartRenameGroup(group, current_name) => {
            state.renaming_group = Some(group);
            state.rename_buf = current_name;
        }
        TreeCtxAction::AddZoneToGroup(group) => {
            emit_edit(
                out,
                part,
                0,
                EditOp::AddZone {
                    group,
                    path: format!("sample_g{}_new.wav", group + 1),
                    key_lo: 36,
                    key_hi: 84,
                    root: 60,
                    vel_lo: 1,
                    vel_hi: 127,
                },
            );
        }
        TreeCtxAction::ToggleGroupMute(group, muted) => {
            emit_edit(out, part, 0, EditOp::SetGroupMute { group, muted });
        }
        TreeCtxAction::ToggleGroupSolo(group, solo) => {
            emit_edit(out, part, 0, EditOp::SetGroupSolo { group, solo });
        }
        TreeCtxAction::ToggleGroupPurge(group, purged) => {
            emit_edit(out, part, 0, EditOp::SetGroupPurged { group, purged });
        }
        TreeCtxAction::OpenGroupMapping(group) => {
            selection.scope = EditScope::Group {
                part: part_u8,
                group,
            };
            selection.pillar = EditorPillar::Components;
            state.sub_tab = WorkbenchTab::MapWave;
            state.last_pillar = EditorPillar::Components;
        }
        TreeCtxAction::RemoveGroup(group) => {
            emit_edit(out, part, 0, EditOp::RemoveGroup { group });
        }
        TreeCtxAction::EditZone(group, zone) => {
            selection.scope = EditScope::Zone {
                part: part_u8,
                group,
                zone,
            };
            selection.pillar = EditorPillar::Components;
            state.sub_tab = WorkbenchTab::MapWave;
            state.last_pillar = EditorPillar::Components;
        }
        TreeCtxAction::RevealSample(path) => {
            out.push(Action::RevealPath(path));
        }
        TreeCtxAction::ToggleZonePurge(group, zone, purged) => {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetZonePurged {
                    group,
                    zone,
                    purged,
                },
            );
        }
        TreeCtxAction::RemoveZone(group, zone) => {
            emit_edit(out, part, 0, EditOp::RemoveZone { group, zone });
        }
    }
}
