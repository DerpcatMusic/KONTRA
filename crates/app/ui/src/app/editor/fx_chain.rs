//! Multi-Chain FX & Buses Rack Console + Embedded Group Insert FX Strip.
//!
//! - Group Insert FX (Pre/Post-Amp), Instrument Insert FX, Send FX, Main FX, and Bus FX
//! - Drag-to-reorder via `morf_kit::behavior::Reorder` + `morf_kit::drop_marks::insertion_bar` (`MoveEffect`)
//! - Multi-column effect type selector via `morf_kit_overlay::action_menu_at` (`MenuPlace::default().columns(3)`)
//! - Bypass (`SetEffectBypass`), Remove (`RemoveEffect`), Insert (`InsertEffect`)
//! - Declarative physical-unit parameter knobs with `Knob::mod_span` when modulated (`SetEffectParam`).

use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::behavior::{Cx, Edit, Reorder, ReorderState, Target};
use morf_kit::container::{self, bar, card, group, rack, section, strip, strip_nowrap, well};
use morf_kit::insertion_bar;
use morf_kit::{Face, Ink, Role, Skin, Tokens, Tone, Type, activated, label};
use morf_kit_controls::{ToggleStyle, segmented};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, separator};

use super::super::Action;
use super::widgets::{
    EditorVal, WorkbenchUiState, drag_tx_id, emit_edit, kit_btn_danger, kit_btn_ghost,
    kit_btn_soft, kit_knob, kit_mix_knobs, kit_slider, kit_toggle, mod_delta_for_target,
    selected_group,
};

const DEFAULT_EFFECTS: [&str; 16] = [
    "LP Filter",
    "HP Filter",
    "BP Filter",
    "Ladder Filter",
    "Solid EQ",
    "Compressor",
    "Limiter",
    "Transient Master",
    "Tape Saturator",
    "Tube Amp",
    "Chorus",
    "Flanger",
    "Phaser",
    "Delay",
    "Convolution Reverb",
    "Stereo Modeler",
];

#[derive(Debug, Clone)]
enum FxMenuChoice {
    Insert(String),
    Clear,
}

/// Renders the full FX & Buses workbench tab.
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
    let grp = selected_group(selection);

    // Scope switcher: Group Inserts | Inst Inserts | Send FX | Main FX
    let mut main_idx = match selection.active_rack {
        EditorRack::Group(_) => 0,
        EditorRack::Inserts => 1,
        EditorRack::Sends => 2,
        EditorRack::Main => 3,
        EditorRack::Bus(_) => 4,
    };
    let scope_seg = segmented(
        ui,
        t,
        &format!("ed-{part}-fxc-scope"),
        &mut main_idx,
        &["Group Inserts", "Inst Inserts", "Send FX", "Main FX"],
    )
    .tabs()
    .neutral();
    if scope_seg.changed() {
        selection.active_rack = match main_idx {
            0 => EditorRack::Group(grp),
            1 => EditorRack::Inserts,
            2 => EditorRack::Sends,
            _ => EditorRack::Main,
        };
    }

    // Scrollable Bus Scope Bar (zero .take(N) caps — preserves `ed-{part}-fxc-scope-bus-{b}`)
    let mut bus_tabs: Vec<El> = Vec::with_capacity(snap.buses.len());
    for b in &snap.buses {
        let bid = format!("ed-{part}-fxc-scope-bus-{}", b.index);
        let is_active = selection.active_rack == EditorRack::Bus(b.index);
        let (btn_el, hit) = kit_toggle(
            ui,
            t,
            &bid,
            &format!("{} (st.{})", b.name, u16::from(b.output) + 1),
            is_active,
            ToggleStyle::neutral(),
        );
        if hit {
            selection.active_rack = EditorRack::Bus(b.index);
            selection.scope = EditScope::Bus {
                part: part_u8,
                bus: b.index,
            };
        }
        bus_tabs.push(btn_el);
    }

    let scope_header = group(
        t,
        [
            bar(
                t,
                [scope_seg.el()],
                [label(t, format!("{} buses", snap.buses.len()))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()],
            ),
            strip_nowrap(t, bus_tabs)
                .scroll_x()
                .id(format!("ed-{part}-fxc-bus-bar")),
        ],
    );

    let mut page: Vec<El> = vec![scope_header];

    // If a Bus rack is active, show live Bus Mix / Output / Sends inspector
    if let EditorRack::Bus(bus_idx) = selection.active_rack
        && let Some(bus) = snap.buses.iter().find(|b| b.index == bus_idx)
    {
        page.push(bus_inspector(ui, t, part, bus, out));
    }

    // Active FX Rack with drag-to-reorder & detailed parameter editor
    let active_rack = selection.active_rack;
    let rack_title = match active_rack {
        EditorRack::Group(g) => format!("Group {} Insert FX (Pre / Post-Amp)", g + 1),
        EditorRack::Inserts => "Instrument Insert FX".to_owned(),
        EditorRack::Sends => "Instrument Send FX".to_owned(),
        EditorRack::Main => "Main Master FX".to_owned(),
        EditorRack::Bus(b) => {
            let name = snap
                .buses
                .iter()
                .find(|x| x.index == b)
                .map_or("Bus", |x| x.name.as_str());
            format!("Bus FX · {name}")
        }
    };

    let scope = EditScope::Rack {
        part: part_u8,
        rack: active_rack,
    };
    let strip_el = fx_chain_strip(
        ui,
        t,
        snap,
        part,
        &format!("ed-{part}-fxc-rack"),
        active_rack,
        scope,
        &mut selection.rack_fx_slot,
        state,
        out,
    );
    page.push(section(t, rack_title, [strip_el]));

    group(t, page)
}

/// Embedded Group Insert FX strip used inside Signal Flow (preserves `ed-{part}-sf-grpfx-{grp}-slot-{slot}`).
#[allow(clippy::too_many_arguments)]
pub(super) fn group_fx_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    grp: usize,
    selected_slot: &mut u8,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let rack_kind = EditorRack::Group(grp);
    let scope = EditScope::Group {
        part: part_u8,
        group: grp,
    };
    fx_chain_strip(
        ui,
        t,
        snap,
        part,
        &format!("ed-{part}-sf-grpfx-{grp}"),
        rack_kind,
        scope,
        selected_slot,
        state,
        out,
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn fx_chain_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    id_prefix: &str,
    rack_kind: EditorRack,
    scope: EditScope,
    selected_slot: &mut u8,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let existing: Vec<&EditorEffectSlot> = snap
        .effects
        .iter()
        .filter(|e| e.rack == rack_kind)
        .collect();
    let max_slot = existing
        .iter()
        .map(|e| usize::from(e.slot) + 1)
        .max()
        .unwrap_or(0)
        .max(8);

    // Build stable handle IDs for drag-to-reorder (`morf_kit::behavior::Reorder`)
    let slot_ids: Vec<Id> = (0..max_slot)
        .map(|i| Id::from(format!("{id_prefix}-slot-{i}")))
        .collect();
    let reorder_id = Id::from(format!("{id_prefix}-reorder"));
    let mut cx = Cx::new(ui);
    let slot_rects = cx.rects(&slot_ids);
    let reorder_target = Target::new(reorder_id).handles(&slot_ids);
    let drag = cx.run(reorder_target, &Reorder::horizontal(&slot_rects), &mut ());
    for edit in drag.out {
        match edit {
            Edit::Begin { before } => {
                state.fx_reorder_from = Some((scope, before));
            }
            Edit::Commit { before, after } if before != after => {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::MoveEffect {
                        scope,
                        from: u8::try_from(before).unwrap_or(0),
                        to: u8::try_from(after).unwrap_or(0),
                    },
                );
                *selected_slot = u8::try_from(after).unwrap_or(0);
                state.fx_reorder_from = None;
            }
            Edit::Cancel { .. } | Edit::Commit { .. } => {
                state.fx_reorder_from = None;
            }
            Edit::Preview { .. } => {}
        }
    }
    let insertion_idx = cx.state::<Reorder<'_>>(reorder_id).insertion();
    let _dragged = <ReorderState>::dragged(cx.state::<Reorder<'_>>(reorder_id));

    let mut cards: Vec<El> = Vec::with_capacity(max_slot);
    for idx in 0..max_slot {
        let slot_u8 = u8::try_from(idx).unwrap_or(u8::MAX);

        let slot_id = format!("{id_prefix}-slot-{idx}");
        let entry = existing.iter().copied().find(|e| e.slot == slot_u8);
        let is_empty = entry.is_none_or(|e| e.empty || e.kind.is_empty());
        let is_sel = *selected_slot == slot_u8;

        if activated(ui, &slot_id) {
            *selected_slot = slot_u8;
        }

        let stage_tag = if matches!(rack_kind, EditorRack::Group(_)) {
            if idx < 4 { "Pre" } else { "Post" }
        } else {
            "FX"
        };

        let pick_id = format!("{id_prefix}-pick-{idx}");
        let pick_label = entry
            .filter(|e| !e.empty && !e.kind.is_empty())
            .map_or("+ Add FX", |e| e.kind.as_str());
        let (pick_el, pick_hit) = kit_btn_soft(ui, t, &pick_id, pick_label);
        if pick_hit {
            *selected_slot = slot_u8;
            let same = state.fx_picker_target == Some((scope, slot_u8));
            state.fx_picker_target = Some((scope, slot_u8));
            state.fx_picker_open = !(same && state.fx_picker_open);
        }

        // Multi-column `action_menu_at` type selector for this slot
        let menu_el = if state.fx_picker_target == Some((scope, slot_u8)) {
            let mut open = state.fx_picker_open;
            let items = build_fx_menu_items(&snap.available_effects, !is_empty);
            let (m_el, picked) = action_menu_at(
                ui,
                t,
                &pick_id,
                MenuPlace::default().columns(3),
                &mut open,
                items,
            );
            state.fx_picker_open = open;
            if let Some(choice) = picked {
                match choice {
                    FxMenuChoice::Insert(effect_kind) => {
                        emit_edit(
                            out,
                            part,
                            0,
                            EditOp::InsertEffect {
                                scope,
                                slot: slot_u8,
                                effect_kind,
                            },
                        );
                    }
                    FxMenuChoice::Clear => {
                        emit_edit(
                            out,
                            part,
                            0,
                            EditOp::RemoveEffect {
                                scope,
                                slot: slot_u8,
                            },
                        );
                    }
                }
            }
            Some(m_el)
        } else {
            None
        };

        let mut controls: Vec<El> = vec![
            label(t, format!("{stage_tag} {}", idx + 1))
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el(),
        ];

        if let Some(fx) = entry.filter(|e| !e.empty && !e.kind.is_empty()) {
            let (byp_el, byp_hit) = kit_toggle(
                ui,
                t,
                format!("{id_prefix}-byp-{idx}"),
                if fx.bypassed { "Off" } else { "On" },
                !fx.bypassed,
                ToggleStyle::latch(Tone::Accent),
            );
            if byp_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetEffectBypass {
                        scope,
                        slot: slot_u8,
                        bypassed: !fx.bypassed,
                    },
                );
            }
            let (rem_el, rem_hit) = kit_btn_danger(ui, t, format!("{id_prefix}-rem-{idx}"), "×");
            if rem_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::RemoveEffect {
                        scope,
                        slot: slot_u8,
                    },
                );
            }
            controls.push(byp_el);
            controls.push(rem_el);
        }

        let role = if is_sel { Role::Control } else { Role::Group };
        let mut slot_body = Skin::new(role)
            .apply(t, group(t, [strip_nowrap(t, controls), pick_el]))
            .id(&slot_id)
            .control(A11y::new(format!("FX slot {}", idx + 1), "button"));
        if let Some(m_el) = menu_el {
            slot_body = stack![slot_body, m_el];
        }
        cards.push(slot_body);
    }

    let rack_scroll_id = format!("{id_prefix}-scroll");
    let rack_rect = ui.rect(&rack_scroll_id);
    let rack_el = rack(t, cards).scroll_x().id(&rack_scroll_id);
    let rack_bar = if let (Some(ins), Some(rrect)) = (insertion_idx, rack_rect)
        && !slot_rects.is_empty()
    {
        let marker = insertion_bar(
            t,
            morf::prelude::Axis::X,
            Ink::Tone(Tone::Accent),
            rrect,
            &slot_rects,
            ins,
            t.rhythm().peer,
            0.16,
            0.85,
        );
        stack![rack_el, marker]
    } else {
        rack_el
    };

    // Selected slot declarative parameter knobs (with Knob::mod_span when modulated!)
    let active_fx = existing
        .iter()
        .copied()
        .find(|e| e.slot == *selected_slot && !e.empty && !e.kind.is_empty());

    let detail = if let Some(fx) = active_fx {
        let mod_grp = match rack_kind {
            EditorRack::Group(g) => g,
            _ => 0,
        };
        let mut knobs: Vec<El> = Vec::with_capacity(fx.params.len());
        for param in &fx.params {
            let disp = if param.display.is_empty() {
                format!("{:.0}%", param.norm * 100.0)
            } else {
                param.display.clone()
            };
            let mut val = EditorVal::new(
                format!("{id_prefix}-s-{}-p-{}", fx.slot, param.id),
                &param.name,
                f64::from(param.norm),
                0.0,
                1.0,
                f64::from(param.default_norm),
                &disp,
            );
            let mod_delta = mod_delta_for_target(snap, mod_grp, &param.name)
                .or_else(|| mod_delta_for_target(snap, mod_grp, &fx.kind));
            let k_el = kit_knob(ui, t, &mut val, &param.name, &disp, mod_delta);
            if val.changed {
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 20, usize::from(fx.slot), usize::from(param.id)),
                    EditOp::SetEffectParam {
                        scope,
                        slot: fx.slot,
                        param: param.id,
                        value: val.value as f32,
                    },
                );
            }
            knobs.push(k_el);
        }

        let knob_panel = if knobs.is_empty() {
            label(t, "No exposed parameters on this effect slot.")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el()
        } else {
            strip(t, knobs)
        };

        let (mv_left_el, mv_left_hit) =
            kit_btn_ghost(ui, t, format!("{id_prefix}-mv-l-{}", fx.slot), "← Move");
        let (mv_right_el, mv_right_hit) =
            kit_btn_ghost(ui, t, format!("{id_prefix}-mv-r-{}", fx.slot), "Move →");
        if mv_left_hit && fx.slot > 0 {
            let to = fx.slot - 1;
            emit_edit(
                out,
                part,
                0,
                EditOp::MoveEffect {
                    scope,
                    from: fx.slot,
                    to,
                },
            );
            *selected_slot = to;
        }
        if mv_right_hit && usize::from(fx.slot) + 1 < max_slot {
            let to = fx.slot + 1;
            emit_edit(
                out,
                part,
                0,
                EditOp::MoveEffect {
                    scope,
                    from: fx.slot,
                    to,
                },
            );
            *selected_slot = to;
        }

        card(
            t,
            [
                bar(
                    t,
                    [label(t, format!("Slot {} · {}", fx.slot + 1, fx.kind))
                        .ty(Type::Label)
                        .tone(Tone::Ink)
                        .el()],
                    [mv_left_el, mv_right_el],
                ),
                knob_panel,
            ],
        )
    } else {
        well(
            t,
            [label(
                t,
                "Click + Add FX on any slot to insert an effect, or drag slots to reorder.",
            )
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el()],
        )
    };

    group(t, [rack_bar, detail])
}

fn build_fx_menu_items(available: &[String], has_existing: bool) -> Vec<MenuItem<FxMenuChoice>> {
    let mut rows: Vec<MenuItem<FxMenuChoice>> = vec![heading("Insert Effect")];
    if available.is_empty() {
        for &fx in &DEFAULT_EFFECTS {
            rows.push(item(fx, FxMenuChoice::Insert(fx.to_owned())));
        }
    } else {
        for fx in available {
            rows.push(item(fx.clone(), FxMenuChoice::Insert(fx.clone())));
        }
    }
    if has_existing {
        rows.push(separator());
        rows.push(item("Remove Effect", FxMenuChoice::Clear));
    }
    rows
}

fn bus_inspector(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    bus: &kontra_protocol::edit::EditorBus,
    out: &mut Vec<Action>,
) -> El {
    let mut mix = [f64::from(bus.volume_db), f64::from(bus.pan), 0.0];
    let (changed, mix_el) = kit_mix_knobs(
        ui,
        t,
        &format!("ed-{part}-bus-{}", bus.index),
        ["Bus Vol", "Bus Pan", "Trim"],
        &mut mix,
        [None, None, None],
    );
    if changed {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 21, bus.index, 0),
            EditOp::SetBusMix {
                bus: bus.index,
                volume_db: mix[0] as f32,
                pan: mix[1] as f32,
            },
        );
    }

    let (mute_el, mute_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-bus-{}-mute", bus.index),
        "Mute",
        bus.muted,
        ToggleStyle::latch(Tone::Warning),
    );
    if mute_hit {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetBusMute {
                bus: bus.index,
                muted: !bus.muted,
            },
        );
    }
    let (solo_el, solo_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-bus-{}-solo", bus.index),
        "Solo",
        bus.solo,
        ToggleStyle::latch(Tone::Accent),
    );
    if solo_hit {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetBusSolo {
                bus: bus.index,
                solo: !bus.solo,
            },
        );
    }

    let mut out_idx = usize::from(bus.output.min(15));
    let out_labels: [&str; 16] = [
        "st.1", "st.2", "st.3", "st.4", "st.5", "st.6", "st.7", "st.8", "st.9", "st.10", "st.11",
        "st.12", "st.13", "st.14", "st.15", "st.16",
    ];
    let out_r = morf_kit_overlay::select(
        ui,
        t,
        &format!("ed-{part}-bus-{}-out-sel", bus.index),
        &mut out_idx,
        &out_labels,
    );
    if out_r.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetBusOutput {
                bus: bus.index,
                output: u8::try_from(out_idx).unwrap_or(0),
            },
        );
    }

    let mut send_rows: Vec<El> = Vec::with_capacity(bus.sends.len());
    for &(send_idx, ref send_name, level_db) in &bus.sends {
        let mut sv = EditorVal::new(
            format!("ed-{part}-bus-{}-send-{send_idx}", bus.index),
            send_name,
            f64::from(level_db),
            -60.0,
            6.0,
            -60.0,
            format!("{level_db:+.1} dB"),
        );
        let el = kit_slider(
            ui,
            t,
            &mut sv,
            send_name,
            &format!("{level_db:+.1} dB"),
            None,
        );
        if sv.changed {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 22, bus.index, usize::from(send_idx)),
                EditOp::SetBusSend {
                    bus: bus.index,
                    send: send_idx,
                    level_db: sv.value as f32,
                },
            );
        }
        send_rows.push(el);
    }

    let mut body = vec![bar(
        t,
        [mix_el],
        [
            container::field_row(t, "Output", out_r.el),
            mute_el,
            solo_el,
        ],
    )];
    if !send_rows.is_empty() {
        body.push(group(t, send_rows));
    }

    section(t, format!("Bus Console · {}", bus.name), [card(t, body)])
}
