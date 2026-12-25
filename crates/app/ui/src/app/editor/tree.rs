//! The structure tree: one flush `Plane::Sidebar` (`#1c1c1c`) panel of control-high rows
//! (`ui::item`), a hairline between its tiers.
//!
//! Keyswitches, buses, groups with their zones, scripts and macros, over a `Plane::Well` filter
//! (`ui::entry`) at the foot. Solo always stands left of mute (`S M`). Right-click a bus, group
//! or zone for its framed `Plane::Popup` menu (a zone's holds `Open Sample Location`).

use kontra_design::ui::{self, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{Icon, activated, note_name, part_color};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorPillar, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Tokens, Tone, dot};
use morf_kit_overlay::{MenuItem, context_menu, heading, item, separator, submenu};

use super::super::{Action, Part};
use super::frame_menu;
use super::widgets::{
    TreeContextTarget, WorkbenchTab, WorkbenchUiState, bus_color, emit_edit, selected_group,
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

struct ArticulationEntry {
    name: String,
    keyswitch: Option<String>,
    part_index: Option<usize>,
    group_index: Option<usize>,
    active: bool,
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

/// A tier's name and how many it holds.
fn tier(t: &Tokens, name: &str, count: usize) -> El {
    strip_nowrap(
        t,
        [
            ui::text(t, name, TextSize::Caption, TextTone::Secondary),
            ui::num(t, count.to_string(), "0"),
        ],
    )
}

fn collect_articulations(p: &Part, snap: &EditorSnapshot) -> Vec<ArticulationEntry> {
    if !p.articulations.is_empty() {
        return p
            .articulations
            .iter()
            .enumerate()
            .map(|(i, (name, ks))| {
                let lower = name.to_ascii_lowercase();
                let group_index = snap.groups.iter().find_map(|g| {
                    let g_name = g.name.to_ascii_lowercase();
                    let g_rule = g.start_rule_summary.to_ascii_lowercase();
                    (g_rule.contains(&lower)
                        || g_name.contains(&lower)
                        || lower.split_whitespace().next().is_some_and(|w| {
                            w.len() >= 3 && (g_name.contains(w) || g_rule.contains(w))
                        }))
                    .then_some(g.index)
                });
                ArticulationEntry {
                    name: name.clone(),
                    keyswitch: ks.map(note_name),
                    part_index: Some(i),
                    group_index,
                    active: i == p.articulation,
                }
            })
            .collect();
    }

    // Fallback: extract keyswitch articulations from group start rules (e.g. "KS C1 (Sustained)")
    let mut derived = Vec::new();
    for g in &snap.groups {
        let rule_str = g.start_rule_summary.trim();
        if let Some(rest) = rule_str
            .strip_prefix("KS ")
            .or_else(|| rule_str.strip_prefix("ks "))
        {
            let (ks_note, art_name) = match rest.split_once('(') {
                Some((note, tail)) => (
                    note.trim().to_owned(),
                    tail.trim_end_matches(')').trim().to_owned(),
                ),
                None => (rest.trim().to_owned(), g.name.clone()),
            };
            let display_name = if art_name.is_empty() {
                g.name.clone()
            } else {
                art_name
            };
            if !derived
                .iter()
                .any(|e: &ArticulationEntry| e.name.eq_ignore_ascii_case(&display_name))
            {
                derived.push(ArticulationEntry {
                    name: display_name,
                    keyswitch: (!ks_note.is_empty()).then_some(ks_note),
                    part_index: None,
                    group_index: Some(g.index),
                    active: g.fired_last_note || derived.is_empty(),
                });
            }
        }
    }
    derived
}

fn group_matches_art(g: &kontra_protocol::edit::EditorGroup, art: &ArticulationEntry) -> bool {
    if art.group_index == Some(g.index) {
        return true;
    }
    let needle = art.name.to_ascii_lowercase();
    let g_name = g.name.to_ascii_lowercase();
    let g_rule = g.start_rule_summary.to_ascii_lowercase();
    if g_rule.contains(&needle) || g_name.contains(&needle) {
        return true;
    }
    if let Some(ks) = &art.keyswitch
        && g_rule.contains(&ks.to_ascii_lowercase())
    {
        return true;
    }
    needle
        .split_whitespace()
        .filter(|w| w.len() >= 3)
        .any(|w| g_name.contains(w) || g_rule.contains(w))
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    p: &Part,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let mut sections: Vec<El> = Vec::new();
    let filter_q = state.tree_filter.trim().to_ascii_lowercase();

    // --- 0. Instrument Root Header ---
    let inst_id = format!("ed-{part}-tree-inst");
    if activated(ui, &inst_id) {
        selection.scope = EditScope::Part(part_u8);
        state.tree_art_filter = None;
    }
    let inst_sel = matches!(selection.scope, EditScope::Part(_));
    let inst_name = if snap.library_name.is_empty() {
        "Instrument"
    } else {
        snap.library_name.as_str()
    };
    let inst_row = ui::item(
        t,
        &inst_id,
        inst_sel,
        None,
        ui::text(t, inst_name, TextSize::Body, TextTone::Primary),
        row([]),
    )
    .control(A11y::new("Select instrument root", "button"));
    sections.push(inst_row);

    // --- 1. TIER 1: ARTICULATIONS / KEYSWITCHES ---
    let articulations = collect_articulations(p, snap);
    if !articulations.is_empty() {
        let art_header_end = if state.tree_art_filter.is_some() {
            let clear = ui::press(
                ui,
                t,
                format!("ed-{part}-tree-art-clear"),
                None,
                "All",
                PressTone::Quiet,
            );
            if clear.changed {
                state.tree_art_filter = None;
            }
            clear.el
        } else {
            row([])
        };

        let mut art_rows: Vec<El> = vec![ui::head(
            t,
            Plane::Sidebar,
            tier(t, "Keyswitches", articulations.len()),
            art_header_end,
        )];

        for (i, art) in articulations.iter().enumerate() {
            let art_id = format!("ed-{part}-tree-art-{i}");
            let is_filtered = state.tree_art_filter == Some(i);
            let is_active = art.active || is_filtered;

            if activated(ui, &art_id) {
                if let Some(p_idx) = art.part_index {
                    out.push(Action::Articulation(part, p_idx));
                }
                if is_filtered {
                    state.tree_art_filter = None;
                } else {
                    state.tree_art_filter = Some(i);
                    if let Some(gid) = art.group_index {
                        selection.scope = EditScope::Group {
                            part: part_u8,
                            group: gid,
                        };
                    }
                }
            }

            let name_el = ui::text(
                t,
                &art.name,
                TextSize::Body,
                if is_active {
                    TextTone::Primary
                } else {
                    TextTone::Secondary
                },
            );
            let end = art
                .keyswitch
                .as_deref()
                .map_or_else(|| row([]), |ks| ui::num(t, ks, "C#-2"));
            art_rows.push(
                ui::item(t, &art_id, is_active, Some(part_color(i)), name_el, end).control(
                    A11y::new(format!("Select articulation {}", art.name), "button"),
                ),
            );
        }

        sections.push(col(art_rows).align(Align::Stretch).shrink(0));
    }

    // --- 2. TIER 2: BUSES / SIGNALS ---
    let add_bus = ui::press(
        ui,
        t,
        format!("ed-{part}-tree-add-bus"),
        Some(Icon::Plus),
        "Add bus",
        PressTone::Quiet,
    );
    if add_bus.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::AddBus {
                name: format!("Bus {}", snap.buses.len() + 1),
            },
        );
    }
    let mut bus_rows: Vec<El> = vec![ui::head(
        t,
        Plane::Sidebar,
        tier(t, "Buses", snap.buses.len()),
        add_bus.el,
    )];

    for b in &snap.buses {
        if !filter_q.is_empty() && !b.name.to_ascii_lowercase().contains(&filter_q) {
            continue;
        }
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
            if let Some(pos) = ui.last_pointer() {
                state.tree_menu_pos = Point::new(pos.x, pos.y);
            }
        }
        let is_sel = matches!(selection.scope, EditScope::Bus { bus, .. } if bus == b.index);

        let out_r = ui::press(
            ui,
            t,
            format!("ed-{part}-tree-bus-{}-out", b.index),
            None,
            &format!("st.{}", u16::from(b.output) + 1),
            PressTone::Quiet,
        );
        if out_r.changed {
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

        // S stands left of M, always.
        let mut solo = b.solo;
        let solo_r = ui::switch(
            ui,
            t,
            format!("ed-{part}-tree-bus-{}-s", b.index),
            SwitchKind::Solo,
            "Solo bus",
            &mut solo,
            true,
        );
        if solo_r.changed {
            emit_edit(out, part, 0, EditOp::SetBusSolo { bus: b.index, solo });
        }

        let mut muted = b.muted;
        let mute_r = ui::switch(
            ui,
            t,
            format!("ed-{part}-tree-bus-{}-m", b.index),
            SwitchKind::Mute,
            "Mute bus",
            &mut muted,
            true,
        );
        if mute_r.changed {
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

        let del_r = ui::press(
            ui,
            t,
            format!("ed-{part}-tree-bus-{}-del", b.index),
            Some(Icon::Close),
            "Remove bus",
            PressTone::Danger,
        );
        if del_r.changed {
            emit_edit(out, part, 0, EditOp::RemoveBus { bus: b.index });
        }

        let mark = if b.muted {
            t.tone(Tone::Dim)
        } else {
            bus_color(b.index)
        };
        let name_el = ui::text(
            t,
            &b.name,
            TextSize::Body,
            if b.muted {
                TextTone::Secondary
            } else {
                TextTone::Primary
            },
        );
        let controls = ui::across(t, [out_r.el, solo_r.el, mute_r.el, del_r.el]);
        bus_rows.push(
            ui::item(t, &row_id, is_sel, Some(mark), name_el, controls)
                .control(A11y::new(format!("Select bus {}", b.name), "button")),
        );
    }
    sections.push(col(bus_rows).align(Align::Stretch).shrink(0));

    // --- 3. TIER 3: GROUPS & NESTED ZONES ---
    let add_grp = ui::press(
        ui,
        t,
        format!("ed-{part}-tree-add-grp"),
        Some(Icon::Plus),
        "Add group",
        PressTone::Quiet,
    );
    if add_grp.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::AddGroup {
                name: format!("Group {}", snap.groups.len() + 1),
            },
        );
    }

    let active_art = state.tree_art_filter.and_then(|idx| articulations.get(idx));
    let art_matches_any =
        active_art.is_some_and(|art| snap.groups.iter().any(|g| group_matches_art(g, art)));

    let mut grp_head_parts = vec![tier(t, "Groups", snap.groups.len())];
    if selection.edit_all_groups {
        grp_head_parts.push(dot(t, Tone::Warning));
    }
    let mut edit_all = selection.edit_all_groups;
    let all_r = ui::switch(
        ui,
        t,
        format!("ed-{part}-edit-all-groups"),
        SwitchKind::Plain,
        "All",
        &mut edit_all,
        true,
    );
    if all_r.changed {
        selection.edit_all_groups = edit_all;
    }
    let mut grp_rows: Vec<El> = vec![ui::head(
        t,
        Plane::Sidebar,
        strip_nowrap(t, grp_head_parts),
        ui::across(t, [all_r.el.tip("Edits reach every group"), add_grp.el]),
    )];

    let cur_grp = selected_group(selection);
    for g in &snap.groups {
        if let Some(art) = active_art
            && art_matches_any
            && !group_matches_art(g, art)
        {
            continue;
        }
        let matching_zones: Vec<_> = snap
            .zones
            .iter()
            .filter(|z| {
                z.group == g.index
                    && (filter_q.is_empty()
                        || z.sample_name.to_ascii_lowercase().contains(&filter_q))
            })
            .collect();
        let grp_name_matches = filter_q.is_empty()
            || g.name.to_ascii_lowercase().contains(&filter_q)
            || g.start_rule_summary
                .to_ascii_lowercase()
                .contains(&filter_q);
        if !grp_name_matches && matching_zones.is_empty() {
            continue;
        }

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
            if let Some(pos) = ui.last_pointer() {
                state.tree_menu_pos = Point::new(pos.x, pos.y);
            }
        }
        let is_sel = matches!(
            selection.scope,
            EditScope::Group { group, .. } | EditScope::Zone { group, .. } if group == g.index
        );
        let is_expanded = (is_sel || Some(g.index) == cur_grp || !filter_q.is_empty())
            && !state.tree_collapsed_groups.contains(&g.index);

        let exp_id = format!("ed-{part}-tree-grp-{}-exp", g.index);
        let arrow = if is_expanded { Icon::Down } else { Icon::Right };
        let exp_r = ui::press(
            ui,
            t,
            &exp_id,
            Some(arrow),
            &format!("Toggle zones for {}", g.name),
            PressTone::Quiet,
        );
        if exp_r.changed {
            if is_expanded {
                state.tree_collapsed_groups.insert(g.index);
            } else {
                state.tree_collapsed_groups.remove(&g.index);
                selection.scope = EditScope::Group {
                    part: part_u8,
                    group: g.index,
                };
            }
        }

        // S stands left of M, always.
        let mut solo = g.solo;
        let solo_r = ui::switch(
            ui,
            t,
            format!("ed-{part}-tree-grp-{}-s", g.index),
            SwitchKind::Solo,
            "Solo group",
            &mut solo,
            true,
        );
        if solo_r.changed {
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

        let mut muted = g.muted;
        let mute_r = ui::switch(
            ui,
            t,
            format!("ed-{part}-tree-grp-{}-m", g.index),
            SwitchKind::Mute,
            "Mute group",
            &mut muted,
            true,
        );
        if mute_r.changed {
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

        let mut purged = g.purged;
        let purge_r = ui::switch(
            ui,
            t,
            format!("ed-{part}-tree-grp-{}-p", g.index),
            SwitchKind::Plain,
            "P",
            &mut purged,
            true,
        );
        if purge_r.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupPurged {
                    group: g.index,
                    purged,
                },
            );
        }

        let del_r = ui::press(
            ui,
            t,
            format!("ed-{part}-tree-grp-{}-del", g.index),
            Some(Icon::Close),
            "Remove group",
            PressTone::Danger,
        );
        if del_r.changed {
            emit_edit(out, part, 0, EditOp::RemoveGroup { group: g.index });
        }

        let mark = if g.muted || g.purged {
            t.tone(Tone::Dim)
        } else {
            bus_color(g.bus)
        };
        let end = ui::across(
            t,
            [
                solo_r.el,
                mute_r.el,
                purge_r.el.tip("Purge group samples"),
                del_r.el,
            ],
        );

        let grp_row = if state.renaming_group == Some(g.index) {
            let rename_id = format!("ed-{part}-tree-grp-{}-rename", g.index);
            let r = ui::entry(ui, t, &rename_id, "Group name", &mut state.rename_buf);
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
            let ok = ui::press(
                ui,
                t,
                format!("ed-{part}-tree-grp-{}-rename-ok", g.index),
                None,
                "OK",
                PressTone::Primary,
            );
            if ok.changed {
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
            ui::item(
                t,
                &row_id,
                true,
                Some(mark),
                strip_nowrap(t, [r.el.grow(1.0), ok.el]).grow(1.0),
                end,
            )
        } else {
            let lead = strip_nowrap(
                t,
                [
                    exp_r.el,
                    ui::text(
                        t,
                        &g.name,
                        TextSize::Body,
                        if g.muted || g.purged {
                            TextTone::Secondary
                        } else {
                            TextTone::Primary
                        },
                    ),
                    spacer(),
                    ui::num(t, g.zone_count.to_string(), "00"),
                ],
            )
            .flex(1.0)
            .min_w(0);
            ui::item(
                t,
                &row_id,
                is_sel || selection.edit_all_groups,
                Some(mark),
                lead,
                end,
            )
            .control(A11y::new(format!("Select group {}", g.name), "button"))
        };
        grp_rows.push(grp_row);

        // Nested Zones directly under the expanded group (preserves right-click Reveal!)
        if is_expanded {
            let zones_to_show: Vec<_> = if grp_name_matches && !filter_q.is_empty() {
                snap.zones.iter().filter(|z| z.group == g.index).collect()
            } else {
                matching_zones
            };
            for z in zones_to_show {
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
                    if let Some(pos) = ui.last_pointer() {
                        state.tree_menu_pos = Point::new(pos.x, pos.y);
                    }
                }
                let z_sel = matches!(
                    selection.scope,
                    EditScope::Zone { group, zone, .. } if group == z.group && zone == z.index
                );
                let z_name = if z.sample_name.is_empty() {
                    format!("Zone {}", z.index + 1)
                } else {
                    z.sample_name.clone()
                };
                let range_str = format!("{} {}", note_name(z.key_lo), note_name(z.key_hi));
                let z_lead = row([ui::text(
                    t,
                    z_name,
                    TextSize::Caption,
                    if z.purged {
                        TextTone::Secondary
                    } else {
                        TextTone::Primary
                    },
                )])
                .pad((0.0, 0.0, 0.0, t.space.l))
                .min_w(0);
                grp_rows.push(
                    ui::item(t, &zid, z_sel, None, z_lead, ui::num(t, range_str, "C-2"))
                        .control(A11y::new(format!("Select zone {}", z.index + 1), "button")),
                );
            }
        }
    }
    sections.push(col(grp_rows).align(Align::Stretch).shrink(0));

    // --- 4. Compact Scripts & Macros Footer inside scroll tree ---
    if !snap.scripts.is_empty() {
        let mut script_rows: Vec<El> = vec![ui::head(
            t,
            Plane::Sidebar,
            tier(t, "Scripts", snap.scripts.len()),
            row([]),
        )];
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
            let tone = if s.bypassed {
                Tone::Dim
            } else if s.faults > 0 {
                Tone::Warning
            } else {
                Tone::Success
            };
            let lead = strip_nowrap(
                t,
                [
                    dot(t, tone),
                    ui::text(t, s.name.as_str(), TextSize::Caption, TextTone::Primary),
                ],
            );
            script_rows.push(
                ui::item(t, &sid, is_sel, None, lead, ui::num(t, &s.language, "Luau")).control(
                    A11y::new(format!("Select script slot {}", s.slot + 1), "button"),
                ),
            );
        }
        sections.push(col(script_rows).align(Align::Stretch).shrink(0));
    }

    let add_mac = ui::press(
        ui,
        t,
        format!("ed-{part}-tree-add-macro"),
        Some(Icon::Plus),
        "Add macro",
        PressTone::Quiet,
    );
    if add_mac.changed {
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
    let mut macro_rows: Vec<El> = vec![ui::head(
        t,
        Plane::Sidebar,
        tier(t, "Macros", snap.macros.len()),
        add_mac.el,
    )];
    for m in &snap.macros {
        let mid = format!("ed-{part}-tree-macro-{}", m.index);
        if activated(ui, &mid) {
            state.macro_selected = m.index;
            state.sub_tab = WorkbenchTab::MacrosUi;
        }
        let is_sel = state.sub_tab == WorkbenchTab::MacrosUi && state.macro_selected == m.index;
        macro_rows.push(
            ui::item(
                t,
                &mid,
                is_sel,
                None,
                ui::text(t, &m.name, TextSize::Caption, TextTone::Primary),
                ui::num(t, m.bindings.len().to_string(), "0"),
            )
            .control(A11y::new(format!("Select macro {}", m.name), "button")),
        );
    }
    sections.push(col(macro_rows).align(Align::Stretch).shrink(0));

    // --- 5. Bottom Pinned Filter Input (`Plane::Well` via `ui::entry`) ---
    let filter_r = ui::entry(
        ui,
        t,
        &format!("ed-{part}-tree-filter"),
        "Filter",
        &mut state.tree_filter,
    );
    let filter_bar = if state.tree_filter.is_empty() {
        filter_r.el
    } else {
        let clr = ui::press(
            ui,
            t,
            format!("ed-{part}-tree-filter-clear"),
            Some(Icon::Close),
            "Clear filter",
            PressTone::Quiet,
        );
        if clr.changed {
            state.tree_filter.clear();
        }
        strip_nowrap(t, [filter_r.el.grow(1.0), clr.el])
    };

    // --- 6. Right-Click Context Menu (`Plane::Popup` framed via `ui::menu` + `ui::framed`) ---
    let menu_anchor = format!("ed-{part}-tree-ctx");
    let menu_items = build_context_menu_items(snap, state.tree_menu_target);
    let (menu_el, picked_action) = context_menu(
        ui,
        &ui::menu(t),
        &menu_anchor,
        state.tree_menu_pos,
        &mut state.tree_menu_open,
        menu_items,
    );
    let menu_el = frame_menu(t, menu_el);
    if let Some(action) = picked_action {
        apply_context_action(action, part, part_u8, selection, state, out);
    }

    let scroll_tree = ui::down(t, sections)
        .shrink(1.0)
        // Clear of the scroll thumb.
        .pad((0.0, t.space.s, 0.0, 0.0))
        .grow(1.0)
        .min_h(0)
        .scroll_y()
        .id(format!("ed-{part}-tree-scroll"));

    let panel_col = ui::down(t, [scroll_tree, filter_bar.shrink(0)])
        .w(Len::Pct(100.0))
        .min_w(0)
        .h(Len::Pct(100.0));
    stack![ui::region(t, Plane::Sidebar, panel_col), menu_el]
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
                item("Solo Bus", TreeCtxAction::ToggleBusSolo(bus_idx, !bus.solo)).toggle(bus.solo),
                item(
                    "Mute Bus",
                    TreeCtxAction::ToggleBusMute(bus_idx, !bus.muted),
                )
                .toggle(bus.muted),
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
                    "Solo Group",
                    TreeCtxAction::ToggleGroupSolo(grp_idx, !grp.solo),
                )
                .toggle(grp.solo),
                item(
                    "Mute Group",
                    TreeCtxAction::ToggleGroupMute(grp_idx, !grp.muted),
                )
                .toggle(grp.muted),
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
