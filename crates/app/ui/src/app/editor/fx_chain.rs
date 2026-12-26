//! Edit → FX page: signal-hierarchy breadcrumb, compact docked reusable channel strip
//! (`mixer::strip::render_channel_strip`), and Phase Plant / Falcon stacked active FX modules
//! (`fx_stack::render_rack_stack`).
//!
//! Zero duplicate mixer bays and zero fake voice-count meters: `StripSpec::channel` displays real
//! fader, pan, S/M, FX summary, and destination routing with `levels: None` when no live meter tap
//! exists.

use kontra_design::icons::Icon;
use kontra_design::ui::{self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, SPACE, TIGHT, a11y_button};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorEffectSlot, EditorGroup, EditorRack, EditorSelection,
    EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Face, ScalarValue, Tokens, Tone, Type, activated, label};
use morf_kit_controls::power_toggle_btn;

use super::super::Action;
use super::super::mixer::strip::{
    PanSlot, SmSlot, StripSpec, fx_summary, output_label, render_channel_strip,
};
use super::beside_thumb;
use super::fx_stack::{self, count_active, is_loaded};
use super::modulation::typed;
use super::widgets::{
    WorkbenchUiState, bus_color, drag_tx_id, emit_edit, format_pan, selected_group,
};

const OUT_LABELS: [&str; 16] = [
    "st.1", "st.2", "st.3", "st.4", "st.5", "st.6", "st.7", "st.8", "st.9", "st.10", "st.11",
    "st.12", "st.13", "st.14", "st.15", "st.16",
];

/// Minimum height given to the docked reusable channel strip when no parent pane rect is measured yet.
const DEFAULT_STRIP_H: f32 = CONTROL * 14.0;
/// Minimum height reserved for the docked channel strip so the fader always stays usable.
const MIN_STRIP_H: f32 = CONTROL * 10.0;

/// The `Edit → FX` page.
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let breadcrumb = breadcrumb_bar(ui, t, snap, part, selection, out);
    let selector = route_selector_bar(ui, t, snap, part, selection);

    let pane = ui
        .rect(format!("ed-{part}-main-scroll"))
        .map_or(CONTROL * 22.0, |r| r.h);
    let header_rows = if selector.is_some() { 2.0 } else { 1.0 };
    let body_h = (pane - CONTROL * header_rows).max(MIN_STRIP_H);

    let mut strip_overlays = Vec::new();
    let channel_dock = docked_channel_strip(
        ui,
        t,
        snap,
        part,
        selection,
        body_h,
        &mut strip_overlays,
        out,
    );

    let scope = EditScope::Rack {
        part: u8::try_from(part).unwrap_or(0),
        rack: selection.active_rack,
    };
    let (stack_body, picker_overlay) = fx_stack::render_rack_stack(
        ui,
        t,
        snap,
        part,
        selection.active_rack,
        scope,
        &format!("ed-{part}-fxc-rack"),
        &mut selection.rack_fx_slot,
        selection.edit_all_groups,
        state,
        out,
    );
    let stack_scroll = ui::region(t, Plane::Stage, beside_thumb(stack_body))
        .max_h(body_h)
        .min_h(body_h)
        .scroll_y()
        .id(format!("ed-{part}-fxc-scroll"))
        .flex(1.0)
        .min_w(0);

    let workspace = ui::across(t, [channel_dock, stack_scroll])
        .min_h(body_h)
        .flex(1.0);

    let mut page_rows = vec![breadcrumb];
    if let Some(sel) = selector {
        page_rows.push(sel);
    }
    page_rows.push(workspace);
    let page = ui::down(t, page_rows).w(Len::Fill).min_h(pane);

    stack(
        std::iter::once(page)
            .chain(strip_overlays)
            .chain(std::iter::once(picker_overlay)),
    )
    .w(Len::Fill)
}

/// Top Signal-Hierarchy Breadcrumb Bar (`Plane::Panel`):
/// `[Group (<name>) · N]  →  [Bus (<name>) · N]  →  [Main · N]  |  [Inserts] [Sends]  |  [+ Bus]`
fn breadcrumb_bar(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let active_group = resolve_active_group(snap, selection);
    let active_bus = resolve_active_bus(snap, selection, active_group);

    let mut chain: Vec<El> = Vec::with_capacity(7);
    if let Some(g) = active_group {
        let rack = EditorRack::Group(g.index);
        let n = count_active(snap, rack);
        let active = selection.active_rack == rack;
        let id = format!("ed-{part}-fxc-crumb-group");
        let node = crumb_node(
            ui,
            t,
            &id,
            &format!("Group ({}) \u{b7} {n}", g.name),
            active,
            format!("Edit Group {} FX chain ({n} active)", g.name),
        );
        if node.1 {
            selection.active_rack = rack;
            selection.scope = EditScope::Group {
                part: part_u8,
                group: g.index,
            };
        }
        chain.push(node.0);
        chain.push(mono_arrow(t));
    }

    if let Some(b) = active_bus {
        let rack = EditorRack::Bus(b.index);
        let n = count_active(snap, rack);
        let active = selection.active_rack == rack;
        let id = format!("ed-{part}-fxc-crumb-bus");
        let node = crumb_node(
            ui,
            t,
            &id,
            &format!("Bus ({}) \u{b7} {n}", b.name),
            active,
            format!("Edit Bus {} FX chain ({n} active)", b.name),
        );
        if node.1 {
            selection.active_rack = rack;
            selection.scope = EditScope::Bus {
                part: part_u8,
                bus: b.index,
            };
        }
        chain.push(node.0);
        chain.push(mono_arrow(t));
    }

    let main_n = count_active(snap, EditorRack::Main);
    let main_node = crumb_node(
        ui,
        t,
        &format!("ed-{part}-fxc-crumb-main"),
        &format!("Main \u{b7} {main_n}"),
        selection.active_rack == EditorRack::Main,
        format!("Edit Main FX chain ({main_n} active)"),
    );
    if main_node.1 {
        selection.active_rack = EditorRack::Main;
        selection.scope = EditScope::Rack {
            part: part_u8,
            rack: EditorRack::Main,
        };
    }
    chain.push(main_node.0);

    let ins_n = count_active(snap, EditorRack::Inserts);
    let ins_node = crumb_node(
        ui,
        t,
        &format!("ed-{part}-fxc-crumb-inserts"),
        &format!("Inserts \u{b7} {ins_n}"),
        selection.active_rack == EditorRack::Inserts,
        format!("Edit Instrument Inserts ({ins_n} active)"),
    );
    if ins_node.1 {
        selection.active_rack = EditorRack::Inserts;
        selection.scope = EditScope::Rack {
            part: part_u8,
            rack: EditorRack::Inserts,
        };
    }

    let snd_n = count_active(snap, EditorRack::Sends);
    let snd_node = crumb_node(
        ui,
        t,
        &format!("ed-{part}-fxc-crumb-sends"),
        &format!("Sends \u{b7} {snd_n}"),
        selection.active_rack == EditorRack::Sends,
        format!("Edit Instrument Sends ({snd_n} active)"),
    );
    if snd_node.1 {
        selection.active_rack = EditorRack::Sends;
        selection.scope = EditScope::Rack {
            part: part_u8,
            rack: EditorRack::Sends,
        };
    }

    let left_flow = row(chain).align(Align::Center).shrink(0);
    let aux_stages = row([ins_node.0, snd_node.0]).align(Align::Center).shrink(0);
    let start = ui::across(t, [left_flow, aux_stages])
        .scroll_x()
        .id(format!("ed-{part}-fxc-scope"));

    let add_id = format!("ed-{part}-fxc-bus-add");
    let add = ui::press(ui, t, &add_id, None, "+ Bus", PressTone::Quiet);
    if add.changed {
        let name = format!("Bus {}", snap.buses.len() + 1);
        emit_edit(out, part, 0, EditOp::AddBus { name });
    }

    ui::head(t, Plane::Panel, start, add.el)
}

/// Compact scrollable selector bar shown when multiple Buses or Groups exist, allowing 1-click
/// switching between any bus or group without duplicating mixer strips.
fn route_selector_bar(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
) -> Option<El> {
    let show_buses = snap.buses.len() > 1;
    let show_groups =
        matches!(selection.active_rack, EditorRack::Group(_)) && snap.groups.len() > 1;
    if !show_buses && !show_groups {
        return None;
    }
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let mut items: Vec<El> = Vec::new();

    if show_groups {
        items.push(
            row([fact(t, "Groups")])
                .align(Align::Center)
                .pad((SPACE, 0.0))
                .shrink(0),
        );
        for g in &snap.groups {
            let rack = EditorRack::Group(g.index);
            let id = format!("ed-{part}-fxc-scope-grp-{}", g.index);
            let n = count_active(snap, rack);
            let active = selection.active_rack == rack;
            let (btn, hit) = selector_chip(ui, t, &id, &g.name, n, active, Some(bus_color(g.bus)));
            if hit {
                selection.active_rack = rack;
                selection.scope = EditScope::Group {
                    part: part_u8,
                    group: g.index,
                };
            }
            items.push(btn);
        }
    }

    if show_buses {
        items.push(
            row([fact(t, "Buses")])
                .align(Align::Center)
                .pad((SPACE, 0.0))
                .shrink(0),
        );
        for b in &snap.buses {
            let rack = EditorRack::Bus(b.index);
            let id = format!("ed-{part}-fxc-scope-bus-{}", b.index);
            let n = count_active(snap, rack);
            let active = selection.active_rack == rack;
            let (btn, hit) =
                selector_chip(ui, t, &id, &b.name, n, active, Some(bus_color(b.index)));
            if hit {
                selection.active_rack = rack;
                selection.scope = EditScope::Bus {
                    part: part_u8,
                    bus: b.index,
                };
            }
            items.push(btn);
        }
    }

    let strip = row(items)
        .align(Align::Center)
        .h(CONTROL)
        .scroll_x()
        .id(format!("ed-{part}-fxc-route-bar"));
    Some(ui::region(t, Plane::Sidebar, strip).h(CONTROL).shrink(0))
}

fn selector_chip(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    name: &str,
    fx_count: usize,
    active: bool,
    color: Option<Color>,
) -> (El, bool) {
    let label_str = if fx_count > 0 {
        format!("{name} \u{b7} {fx_count}")
    } else {
        name.to_owned()
    };
    let tone = if active {
        PressTone::Primary
    } else {
        PressTone::Quiet
    };
    let btn = ui::press(ui, t, id, None, &label_str, tone);
    let el = match color {
        Some(c) => {
            let dot = morf_kit::swatch(t, c).size(TIGHT, TIGHT).shrink(0);
            let face = row([dot, btn.el])
                .align(Align::Center)
                .pad((TIGHT, 0.0))
                .shrink(0);
            if active {
                ui::region(t, Plane::Control, face).shrink(0)
            } else {
                face
            }
        }
        None => btn.el,
    }
    .tip(format!("{name} ({fx_count} active effects)"));
    (el, btn.changed)
}

fn crumb_node(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    label_str: &str,
    active: bool,
    tip: String,
) -> (El, bool) {
    let tone = if active {
        PressTone::Primary
    } else {
        PressTone::Quiet
    };
    let r = ui::press(ui, t, id, None, label_str, tone);
    (r.el.tip(tip), r.changed)
}

fn mono_arrow(t: &Tokens) -> El {
    let arrow = label(t, "\u{2192}")
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .shrink(0);
    row([arrow]).center().pad((TIGHT, 0.0)).h(CONTROL).shrink(0)
}

fn resolve_active_group<'a>(
    snap: &'a EditorSnapshot,
    selection: &EditorSelection,
) -> Option<&'a EditorGroup> {
    if let EditorRack::Group(g) = selection.active_rack
        && let Some(found) = snap.groups.iter().find(|x| x.index == g)
    {
        return Some(found);
    }
    if let Some(g) = selected_group(selection)
        && let Some(found) = snap.groups.iter().find(|x| x.index == g)
    {
        return Some(found);
    }
    if let EditorRack::Bus(b) = selection.active_rack
        && let Some(found) = snap.groups.iter().find(|x| x.bus == b)
    {
        return Some(found);
    }
    snap.groups.first()
}

fn resolve_active_bus<'a>(
    snap: &'a EditorSnapshot,
    selection: &EditorSelection,
    active_group: Option<&EditorGroup>,
) -> Option<&'a EditorBus> {
    if let EditorRack::Bus(b) = selection.active_rack
        && let Some(found) = snap.buses.iter().find(|x| x.index == b)
    {
        return Some(found);
    }
    if let Some(g) = active_group
        && let Some(found) = snap.buses.iter().find(|x| x.index == g.bus)
    {
        return Some(found);
    }
    snap.buses.first()
}

/// Docked compact left Channel Strip reusing `crate::app::mixer::strip::render_channel_strip` +
/// `StripSpec::channel` — exact same visual face & compact width as the Console Mixer, with ZERO
/// fake voice-count meters (`levels: None`).
#[allow(clippy::too_many_arguments)]
fn docked_channel_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    body_h: f32,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let fx_pairs: Vec<(&str, bool)> = snap
        .effects
        .iter()
        .filter(|e| e.rack == selection.active_rack && is_loaded(e))
        .map(|e| (e.kind.as_str(), e.bypassed))
        .collect();
    let fx_bay = fx_summary(t, &fx_pairs);

    let prefix = format!("ed-{part}-fxc-ch");
    let has_bus_sends = matches!(selection.active_rack, EditorRack::Bus(b) if snap
        .buses
        .iter()
        .find(|x| x.index == b)
        .is_some_and(|bus| !bus.sends.is_empty()));
    let sends_reserve = if has_bus_sends { CONTROL * 3.0 } else { 0.0 };
    let strip_h = (body_h - CONTROL - sends_reserve)
        .max(MIN_STRIP_H)
        .min(DEFAULT_STRIP_H.max(body_h - CONTROL));
    let base_w = StripSpec::channel(&prefix, "", "", strip_h).width;
    let dock_w = base_w.max(CONTROL * 4.5);
    let meter_w = (dock_w - SPACE * 2.0).max(CONTROL);

    let (stage_title, header_end, strip_el, extra_rows) = match selection.active_rack {
        EditorRack::Group(g_idx) => {
            if let Some(g) = snap.groups.iter().find(|x| x.index == g_idx) {
                let route_el = bus_cycle(ui, t, snap, part, format!("{prefix}-route"), g, out);
                let mut spec = StripSpec::channel(&prefix, &g.name, "Group", strip_h);
                spec.width = dock_w;
                spec.meter_w = meter_w;
                spec.color = Some(bus_color(g.bus));
                spec.volume_db = f64::from(g.volume_db);
                spec.levels = None;
                spec.fx_bay = fx_bay;
                spec.pan = PanSlot::Editable {
                    id: format!("{prefix}-pan"),
                    value: f64::from(g.pan),
                };
                spec.sm = SmSlot::Toggles {
                    solo_id: format!("{prefix}-solo"),
                    mute_id: format!("{prefix}-mute"),
                    solo_tip: "Solo group",
                    mute_tip: "Mute group",
                    solo: g.solo,
                    mute: g.muted,
                    enabled: true,
                };
                spec.route_el = route_el;
                let (el, ev) = render_channel_strip(ui, t, spec, overlays);
                if let Some(vol) = ev.volume {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 23, g.index, 0),
                        EditOp::SetGroupGainPanTune {
                            group: g.index,
                            volume_db: vol as f32,
                            pan: g.pan,
                            tune_semitones: g.tune_semitones,
                        },
                    );
                }
                if let Some(pan) = ev.pan {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 23, g.index, 1),
                        EditOp::SetGroupGainPanTune {
                            group: g.index,
                            volume_db: g.volume_db,
                            pan: pan as f32,
                            tune_semitones: g.tune_semitones,
                        },
                    );
                }
                if ev.solo_hit {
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
                if ev.mute_hit {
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
                ("Channel", row([]), el, Vec::new())
            } else {
                fallback_instrument_strip(
                    ui, t, snap, part, &prefix, "Main", dock_w, meter_w, strip_h, fx_bay, overlays,
                    out,
                )
            }
        }
        EditorRack::Bus(b_idx) => {
            if let Some(b) = snap.buses.iter().find(|x| x.index == b_idx) {
                let route_el = bus_output_cycle(ui, t, part, format!("{prefix}-route"), b, out);
                let mut spec = StripSpec::channel(&prefix, &b.name, "Bus", strip_h);
                spec.width = dock_w;
                spec.meter_w = meter_w;
                spec.color = Some(bus_color(b.index));
                spec.volume_db = f64::from(b.volume_db);
                spec.levels = None;
                spec.fx_bay = fx_bay;
                spec.pan = PanSlot::Editable {
                    id: format!("{prefix}-pan"),
                    value: f64::from(b.pan),
                };
                spec.sm = SmSlot::Toggles {
                    solo_id: format!("{prefix}-solo"),
                    mute_id: format!("{prefix}-mute"),
                    solo_tip: "Solo bus",
                    mute_tip: "Mute bus",
                    solo: b.solo,
                    mute: b.muted,
                    enabled: true,
                };
                spec.route_el = route_el;
                let (el, ev) = render_channel_strip(ui, t, spec, overlays);
                if let Some(vol) = ev.volume {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 24, b.index, 0),
                        EditOp::SetBusMix {
                            bus: b.index,
                            volume_db: vol as f32,
                            pan: b.pan,
                        },
                    );
                }
                if let Some(pan) = ev.pan {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 24, b.index, 1),
                        EditOp::SetBusMix {
                            bus: b.index,
                            volume_db: b.volume_db,
                            pan: pan as f32,
                        },
                    );
                }
                if ev.solo_hit {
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
                if ev.mute_hit {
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

                let rem_btn = if b.index > 0 && snap.buses.len() > 1 {
                    let rem = ui::press(
                        ui,
                        t,
                        format!("ed-{part}-bus-{}-rem", b.index),
                        Some(Icon::Close),
                        "Remove bus",
                        PressTone::Danger,
                    );
                    if rem.changed {
                        emit_edit(out, part, 0, EditOp::RemoveBus { bus: b.index });
                        selection.active_rack = EditorRack::Bus(0);
                    }
                    rem.el
                } else {
                    row([])
                };

                let mut sends = Vec::new();
                if !b.sends.is_empty() {
                    sends.push(ui::head(t, Plane::Sidebar, fact(t, "Sends"), row([])));
                    for &(send, ref name, level_db) in &b.sends {
                        let mut now = f64::from(level_db);
                        let mut v = level(
                            format!("ed-{part}-bus-{}-send-{send}", b.index),
                            &mut now,
                            6.0,
                            -60.0,
                        )
                        .label(name.clone());
                        let bar = ui::param(ui, t, ParamKind::Level, &mut v, None);
                        drop(v);
                        if bar.changed {
                            emit_edit(
                                out,
                                part,
                                drag_tx_id(part, 22, b.index, usize::from(send)),
                                EditOp::SetBusSend {
                                    bus: b.index,
                                    send,
                                    level_db: now as f32,
                                },
                            );
                        }
                        sends.push(bar.el);
                    }
                }
                ("Bus", rem_btn, el, sends)
            } else {
                fallback_instrument_strip(
                    ui, t, snap, part, &prefix, "Main", dock_w, meter_w, strip_h, fx_bay, overlays,
                    out,
                )
            }
        }
        EditorRack::Inserts => fallback_instrument_strip(
            ui, t, snap, part, &prefix, "Inserts", dock_w, meter_w, strip_h, fx_bay, overlays, out,
        ),
        EditorRack::Sends => fallback_instrument_strip(
            ui, t, snap, part, &prefix, "Sends", dock_w, meter_w, strip_h, fx_bay, overlays, out,
        ),
        EditorRack::Main => fallback_instrument_strip(
            ui, t, snap, part, &prefix, "Main", dock_w, meter_w, strip_h, fx_bay, overlays, out,
        ),
    };

    let head = ui::head(t, Plane::Sidebar, fact(t, stage_title), header_end);
    let mut rows = vec![head, strip_el];
    rows.extend(extra_rows);
    ui::region(t, Plane::Sidebar, ui::down(t, rows))
        .w(dock_w)
        .shrink(0)
        .id(format!("ed-{part}-fxc-inspector"))
}

#[allow(clippy::too_many_arguments)]
fn fallback_instrument_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    prefix: &str,
    kind: &'static str,
    dock_w: f32,
    meter_w: f32,
    strip_h: f32,
    fx_bay: El,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> (&'static str, El, El, Vec<El>) {
    let name = if snap.library_name.is_empty() {
        "Main"
    } else {
        snap.library_name.as_str()
    };
    let mut spec = StripSpec::channel(prefix, name, kind, strip_h);
    spec.width = dock_w;
    spec.meter_w = meter_w;
    spec.color = None;
    spec.volume_db = f64::from(snap.instrument_volume_db);
    spec.levels = None;
    spec.fx_bay = fx_bay;
    spec.pan = PanSlot::Editable {
        id: format!("{prefix}-pan"),
        value: f64::from(snap.instrument_pan),
    };
    spec.sm = SmSlot::Toggles {
        solo_id: format!("{prefix}-solo"),
        mute_id: format!("{prefix}-mute"),
        solo_tip: "Solo",
        mute_tip: "Mute",
        solo: false,
        mute: false,
        enabled: false,
    };
    spec.route_el = output_label(t, "st.1");
    let (el, ev) = render_channel_strip(ui, t, spec, overlays);
    if let Some(vol) = ev.volume {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 25, 0, 0),
            EditOp::SetInstrumentMix {
                volume_db: vol as f32,
                pan: snap.instrument_pan,
                tune_semitones: snap.instrument_tune_semitones,
            },
        );
    }
    if let Some(pan) = ev.pan {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 25, 0, 1),
            EditOp::SetInstrumentMix {
                volume_db: snap.instrument_volume_db,
                pan: pan as f32,
                tune_semitones: snap.instrument_tune_semitones,
            },
        );
    }
    (kind, row([]), el, Vec::new())
}

/// The bus a group plays into; a press cycles it to the next bus.
fn bus_cycle(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    id: String,
    g: &EditorGroup,
    out: &mut Vec<Action>,
) -> El {
    let at = snap.buses.iter().position(|b| b.index == g.bus);
    let name = at
        .and_then(|i| snap.buses.get(i))
        .map_or("Main", |b| b.name.as_str());
    let press = ui::press(ui, t, id, None, name, PressTone::Quiet);
    if press.changed
        && let Some(next) = snap
            .buses
            .get((at.unwrap_or(0) + 1) % snap.buses.len().max(1))
    {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetGroupSource {
                group: g.index,
                keytrack: g.keytrack,
                speed: g.speed,
                bus: next.index,
            },
        );
    }
    press
        .el
        .grow(1.0)
        .min_w(0)
        .h(Len::Fill)
        .tip(format!("Routed to {name}. Click for the next bus"))
}

/// Output stereo pair of a bus (`st.1`..`st.16`); a press cycles to the next pair.
fn bus_output_cycle(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    id: String,
    b: &EditorBus,
    out: &mut Vec<Action>,
) -> El {
    let cur = usize::from(b.output.min(15));
    let label_str = OUT_LABELS.get(cur).copied().unwrap_or("st.1");
    let press = ui::press(ui, t, id, None, label_str, PressTone::Quiet);
    if press.changed {
        let next = ((cur + 1) % OUT_LABELS.len()) as u8;
        emit_edit(
            out,
            part,
            0,
            EditOp::SetBusOutput {
                bus: b.index,
                output: next,
            },
        );
    }
    press
        .el
        .grow(1.0)
        .min_w(0)
        .h(Len::Fill)
        .tip(format!("Output {label_str}. Click for next stereo pair"))
}

/// The insert effects of one group, embedded inside `Edit → Setup` (`signal_flow.rs`).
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
    let scope = EditScope::Group {
        part: u8::try_from(part).unwrap_or(0),
        group: grp,
    };
    let (body, picker) = fx_stack::render_rack_stack(
        ui,
        t,
        snap,
        part,
        EditorRack::Group(grp),
        scope,
        &format!("ed-{part}-sf-grpfx-{grp}"),
        selected_slot,
        false,
        state,
        out,
    );
    stack([body, picker])
}

/// Bus detail inspector kept for `signal_flow.rs` when a Bus is selected in `Edit → Setup`.
#[allow(clippy::too_many_arguments)]
pub(super) fn bus_right_inspector(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    bus_idx: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let Some(bus) = snap
        .buses
        .iter()
        .find(|b| b.index == bus_idx)
        .or_else(|| snap.buses.first())
    else {
        return row![];
    };
    let id = |what: &str| format!("ed-{part}-bus-{}-{what}", bus.index);

    let rem = (bus.index > 0 && snap.buses.len() > 1)
        .then(|| ui::press(ui, t, id("rem"), None, "Remove", PressTone::Danger));
    if rem.as_ref().is_some_and(|r| r.changed) {
        emit_edit(out, part, 0, EditOp::RemoveBus { bus: bus.index });
        if selection.active_rack == EditorRack::Bus(bus.index) {
            selection.active_rack = EditorRack::Bus(0);
        }
    }
    let title = ui::item(
        t,
        &id("title"),
        false,
        Some(bus_color(bus.index)),
        ui::text(t, &bus.name, TextSize::Body, TextTone::Primary),
        rem.map_or_else(|| row![], |r| r.el),
    )
    .cursor(Cursor::Default);

    let mut volume = f64::from(bus.volume_db);
    let mut v = level(id("vol"), &mut volume, 12.0, 0.0).label("Volume");
    let vol = ui::param(ui, t, ParamKind::Level, &mut v, None);
    drop(v);
    let mut pan = f64::from(bus.pan);
    let mut v = ScalarValue::new(id("pan"), &mut pan, -1.0..=1.0)
        .label("Pan")
        .default(0.0)
        .bipolar(true)
        .format(format_pan)
        .no_parse();
    let pan_bar = ui::param(ui, t, ParamKind::Bar, &mut v, None);
    drop(v);
    if vol.changed || pan_bar.changed {
        let op = EditOp::SetBusMix {
            bus: bus.index,
            volume_db: volume as f32,
            pan: pan as f32,
        };
        let tx = drag_tx_id(part, 21, bus.index, usize::from(pan_bar.changed));
        emit_edit(out, part, tx, op);
    }
    let mut output = usize::from(bus.output.min(15));
    let picker = ui::pick(ui, t, &id("out-sel"), "Output", &mut output, &OUT_LABELS);
    if picker.changed {
        let op = EditOp::SetBusOutput {
            bus: bus.index,
            output: u8::try_from(output).unwrap_or(0),
        };
        emit_edit(out, part, 0, op);
    }
    let output_row = ui::head(t, Plane::Sidebar, fact(t, "Output"), picker.el);

    let mut blocks = vec![title, vol.el, pan_bar.el, output_row];
    blocks.extend(bus_inserts(ui, t, snap, part, bus, selection, state, out));
    if !bus.sends.is_empty() {
        blocks.push(ui::head(t, Plane::Sidebar, fact(t, "Sends"), row![]));
    }
    for &(send, ref name, level_db) in &bus.sends {
        let mut now = f64::from(level_db);
        let mut v = level(id(&format!("send-{send}")), &mut now, 6.0, -60.0).label(name.clone());
        let bar = ui::param(ui, t, ParamKind::Level, &mut v, None);
        drop(v);
        if bar.changed {
            let op = EditOp::SetBusSend {
                bus: bus.index,
                send,
                level_db: now as f32,
            };
            let tx = drag_tx_id(part, 22, bus.index, usize::from(send));
            emit_edit(out, part, tx, op);
        }
        blocks.push(bar.el);
    }
    ui::region(t, Plane::Sidebar, ui::down(t, blocks)).id(format!("ed-{part}-fxc-inspector"))
}

/// A level from -60 dB up to `max`.
fn level(id: String, db: &mut f64, max: f64, default: f64) -> ScalarValue<'_> {
    ScalarValue::new(id, db, -60.0..=max)
        .default(default)
        .format(|v| format!("{v:+.1} dB"))
        .parse(|s| typed(s, 1.0))
        .widest_text("-60.0 dB")
}

#[allow(clippy::too_many_arguments)]
fn bus_inserts(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    bus: &EditorBus,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> Vec<El> {
    let rack = EditorRack::Bus(bus.index);
    let scope = EditScope::Rack {
        part: u8::try_from(part).unwrap_or(0),
        rack,
    };
    let effects: Vec<&EditorEffectSlot> = snap
        .effects
        .iter()
        .filter(|e| e.rack == rack && is_loaded(e))
        .collect();
    let id = |what: &str| format!("ed-{part}-fxc-insp-{what}");
    let mut off = !effects.is_empty() && effects.iter().all(|e| e.bypassed);
    let all = ui::switch(
        ui,
        t,
        id("bypass-all"),
        SwitchKind::Plain,
        "Bypass all",
        &mut off,
        !effects.is_empty(),
    );
    if all.changed {
        for fx in &effects {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetEffectBypass {
                    scope,
                    slot: fx.slot,
                    bypassed: off,
                },
            );
        }
    }
    let mut rows = vec![ui::head(t, Plane::Sidebar, fact(t, "Inserts"), all.el)];
    for fx in &effects {
        let slot = fx.slot;
        let row_id = id(&format!("fx-{slot}"));
        if activated(ui, &row_id) {
            selection.active_rack = rack;
            selection.rack_fx_slot = slot;
            state.selected_fx_slot = Some(usize::from(slot));
        }
        let number = ui::num(t, (slot + 1).to_string(), "8");
        let hint = if fx.bypassed {
            "Enable FX"
        } else {
            "Bypass FX"
        };
        let (byp, byp_hit) =
            power_toggle_btn(ui, t, id(&format!("fx-byp-{slot}")), hint, !fx.bypassed);
        if byp_hit {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetEffectBypass {
                    scope,
                    slot,
                    bypassed: !fx.bypassed,
                },
            );
        }
        let rem = ui::press(
            ui,
            t,
            id(&format!("fx-rem-{slot}")),
            Some(Icon::Close),
            "Remove effect",
            PressTone::Danger,
        );
        if rem.changed {
            emit_edit(out, part, 0, EditOp::RemoveEffect { scope, slot });
        }
        let tone = if fx.bypassed {
            TextTone::Secondary
        } else {
            TextTone::Primary
        };
        let lead = strip_nowrap(t, [number, ui::text(t, &fx.kind, TextSize::Body, tone)]);
        let picked = selection.active_rack == rack && selection.rack_fx_slot == slot;
        rows.push(
            ui::item(
                t,
                &row_id,
                picked,
                None,
                lead,
                row![byp, rem.el].align(Align::Center),
            )
            .control(a11y_button(format!("Edit {}", fx.kind))),
        );
    }
    rows
}

fn fact(t: &Tokens, s: &str) -> El {
    ui::text(t, s, TextSize::Caption, TextTone::Secondary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{self, App, Part, PartTab};
    use kontra_protocol::edit::{EditorParam, EditorPillar};
    use morf_kit::testing::{Bench, centre};

    fn make_param(id: u16, name: &str, norm: f32) -> EditorParam {
        EditorParam {
            id,
            name: name.into(),
            norm,
            default_norm: 0.5,
            display: String::new(),
            pinned: false,
        }
    }

    #[test]
    fn breadcrumb_reusable_strip_and_bus_crud_wire_cleanly() {
        let mut app = App::default();
        app.view.browser_hidden = true;
        app.view.editor_selection.pillar = EditorPillar::Processing;
        app.view.editor_selection.active_rack = EditorRack::Bus(0);
        app.view.editor_selection.rack_fx_slot = 0;

        let snap = EditorSnapshot {
            part: 0,
            library_name: "Javelin Strings".into(),
            format_tag: "Kontakt".into(),
            buses: vec![
                EditorBus {
                    index: 0,
                    name: "Main".into(),
                    volume_db: 0.0,
                    pan: 0.0,
                    muted: false,
                    solo: false,
                    output: 0,
                    sends: vec![(0, "Hall".into(), -12.0)],
                },
                EditorBus {
                    index: 1,
                    name: "Close".into(),
                    volume_db: -2.0,
                    pan: 0.0,
                    muted: false,
                    solo: false,
                    output: 1,
                    sends: Vec::new(),
                },
            ],
            groups: vec![EditorGroup {
                index: 0,
                name: "Strings".into(),
                zone_count: 1,
                active_voices: 4,
                bus: 0,
                keytrack: 1.0,
                speed: 1.0,
                ..EditorGroup::default()
            }],
            effects: vec![
                EditorEffectSlot {
                    rack: EditorRack::Bus(0),
                    slot: 0,
                    kind: "Stereo Modeler".into(),
                    empty: false,
                    bypassed: false,
                    params: vec![make_param(0, "Width", 0.45), make_param(1, "Pan", 0.5)],
                },
                EditorEffectSlot {
                    rack: EditorRack::Bus(0),
                    slot: 1,
                    kind: "Tape Saturator".into(),
                    empty: false,
                    bypassed: false,
                    params: vec![make_param(0, "Drive", 0.65)],
                },
            ],
            available_effects: vec![
                "LP Filter".into(),
                "Compressor".into(),
                "Tape Saturator".into(),
                "Stereo Modeler".into(),
            ],
            ..EditorSnapshot::default()
        };

        let mut part = Part {
            name: "Javelin Strings".into(),
            open: true,
            tab: PartTab::Editor,
            editor: Some(snap),
            ..Part::default()
        };
        part.groups = vec!["Strings".into()];
        app.parts.push(part);

        let mut bench = Bench::new((1280.0, 820.0));
        let settle = |b: &mut Bench, a: &mut App| {
            for _ in 0..3 {
                b.frame(Input::default(), &mut |ui| app::view(ui, a).el);
            }
        };
        let click_id = |b: &mut Bench, a: &mut App, id: &str| -> Vec<Action> {
            let p = centre(b.rect(id));
            let mut acts = Vec::new();
            b.hover(p, &mut |ui| {
                let r = app::view(ui, a);
                acts.extend(r.changed);
                r.el
            });
            b.press(p, &mut |ui| {
                let r = app::view(ui, a);
                acts.extend(r.changed);
                r.el
            });
            b.release(p, &mut |ui| {
                let r = app::view(ui, a);
                acts.extend(r.changed);
                r.el
            });
            acts
        };

        settle(&mut bench, &mut app);
        assert!(bench.ui.rect("ed-0-fxc-ch-strip").is_some());
        assert!(bench.ui.rect("ed-0-fxc-crumb-group").is_some());
        assert!(bench.ui.rect("ed-0-fxc-crumb-bus").is_some());
        assert!(bench.ui.rect("ed-0-fxc-crumb-main").is_some());

        // + Bus emits AddBus
        let acts = click_id(&mut bench, &mut app, "ed-0-fxc-bus-add");
        assert!(acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::AddBus { .. },
                ..
            }
        )));

        // Switch to Group via breadcrumb -> channel strip route cycles group bus 0 -> 1
        let _ = click_id(&mut bench, &mut app, "ed-0-fxc-crumb-group");
        settle(&mut bench, &mut app);
        assert_eq!(app.view.editor_selection.active_rack, EditorRack::Group(0));
        let acts = click_id(&mut bench, &mut app, "ed-0-fxc-ch-route");
        assert!(acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::SetGroupSource {
                    group: 0,
                    bus: 1,
                    ..
                },
                ..
            }
        )));

        // Switch to Bus 1 via selector bar -> Remove Bus button emits RemoveBus(1)
        let _ = click_id(&mut bench, &mut app, "ed-0-fxc-scope-bus-1");
        settle(&mut bench, &mut app);
        assert_eq!(app.view.editor_selection.active_rack, EditorRack::Bus(1));
        let acts = click_id(&mut bench, &mut app, "ed-0-bus-1-rem");
        assert!(acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::RemoveBus { bus: 1 },
                ..
            }
        )));
    }
}
