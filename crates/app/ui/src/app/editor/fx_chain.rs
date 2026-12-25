//! KODA × Falcon Visual Effects Studio & Signals -> Buses Routing View + Embedded Group FX Strip.
//!
//! - 2-pane studio layout: Center (`Channels & Buses` routing strip + `Visual Effects Rack`) and
//!   Right Inspector (`Bus Properties | Insert FX | Send Levels`)
//! - Live `EditOp` wiring across signals (groups), color-accented buses, sends, and all 5 FX racks
//! - Drag-to-reorder via `morf_kit::behavior::Reorder` + `morf_kit::insertion_bar` (`MoveEffect`)
//! - Categorized multi-column effect picker via `morf_kit_overlay::action_menu_at`
//! - Real mathematical response plots (`ResponsePlotCanvas`, `curve_filled`, `bars`, `BipolarMeter`)
//!   computed directly from live effect parameters for EQ/Filter/Formant, Dynamics, Waveshaper,
//!   Reverb/Delay, and Stereo Imager/Modulation effects
//! - Single-label KODA capsule studio knobs (`morf_kit_controls::knob` + `Knob::capsule`) with
//!   modulation spans and zero label duplication.

use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use kontra_design::ScalarVal as EditorVal;
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorEffectSlot, EditorGroup, EditorParam, EditorRack,
    EditorSelection, EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::behavior::{Cx, Edit, Reorder, ReorderState, Target};
use morf_kit::container::{
    self, bar, block_of, card, cells, group, header_body, inspector, rack, section,
    sections_in_line, strip, strip_nowrap, well,
};
use morf_kit::{
    Face, Ink, ModSpan, Role, Skin, Tokens, Tone, Type, activated, contrast_ratio, dot, ink_text,
    insertion_bar, label, plate, rule, swatch,
};
use morf_kit_controls::{
    SignalGlyph, ToggleStyle, fader_meter, knob, pan_wedges, power_toggle_btn, segmented,
    signal_glyph,
};
use morf_kit_data::{
    BipolarMeter, ResponsePlotCanvas, bars, curve_filled, response_plot_canvas, ruler,
};
use morf_kit_mod::{ModPolarity, ring_arc_angles};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, select, separator};

use super::super::Action;
use super::widgets::{
    WorkbenchUiState, drag_tx_id, emit_edit, format_pan, kit_btn_danger, kit_btn_ghost,
    kit_btn_soft, kit_toggle, mod_delta_for_target, selected_group,
};
use crate::meter;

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

const OUT_LABELS: [&str; 16] = [
    "st.1", "st.2", "st.3", "st.4", "st.5", "st.6", "st.7", "st.8", "st.9", "st.10", "st.11",
    "st.12", "st.13", "st.14", "st.15", "st.16",
];

const CURVE_SAMPLES: usize = 80;
const METER_TICKS: [f64; 4] = [-48.0, -24.0, -12.0, -6.0];

#[derive(Debug, Clone)]
enum FxMenuChoice {
    Insert(String),
    Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EffectFamily {
    FilterEq,
    Dynamics,
    Waveshaper,
    Reverb,
    Delay,
    StereoImager,
    Modulation,
}

/// Renders the full KODA 2-pane Routing & Visual Effects Studio workbench tab.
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

    // 1. Top of Center: CHANNELS & BUSES Routing Strip (Signals left | Buses right)
    let routing_strip = channels_and_buses_view(ui, t, snap, part, selection, out);

    // 2. Bottom of Center: Scope selector + Visual Effects Rack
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

    let active_rack = selection.active_rack;
    let rack_title = match active_rack {
        EditorRack::Group(g) => {
            let gname = snap
                .groups
                .iter()
                .find(|x| x.index == g)
                .map_or("Group", |x| x.name.as_str());
            format!("Effects · Group {} ({gname})", g + 1)
        }
        EditorRack::Inserts => "Effects · Instrument Inserts".to_owned(),
        EditorRack::Sends => "Effects · Instrument Sends".to_owned(),
        EditorRack::Main => "Effects · Main Master".to_owned(),
        EditorRack::Bus(b) => {
            let name = snap
                .buses
                .iter()
                .find(|x| x.index == b)
                .map_or("Bus", |x| x.name.as_str());
            format!("Effects · Bus {name}")
        }
    };

    let active_count = snap
        .effects
        .iter()
        .filter(|e| e.rack == active_rack && !e.empty && !e.kind.is_empty())
        .count();

    let scope_bar = bar(
        t,
        [strip_nowrap(
            t,
            [
                label(t, &rack_title).ty(Type::Label).tone(Tone::Ink).el(),
                scope_seg.el(),
            ],
        )],
        [label(
            t,
            format!("{active_count} loaded · {} buses", snap.buses.len()),
        )
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()],
    );

    let scope = EditScope::Rack {
        part: part_u8,
        rack: active_rack,
    };
    let rack_body = fx_chain_strip(
        ui,
        t,
        snap,
        part,
        &format!("ed-{part}-fxc-rack"),
        active_rack,
        scope,
        &mut selection.rack_fx_slot,
        state,
        true,
        out,
    );

    let effects_section = group(t, [scope_bar, rack_body]);
    let center_pane = group(t, [routing_strip, effects_section])
        .grow(1.0)
        .min_w(0);

    // 3. Right Pane: KODA Bus Properties | Insert FX | Send Levels Inspector
    let inspected_bus_idx = match selection.active_rack {
        EditorRack::Bus(b) => b,
        EditorRack::Group(g) => snap
            .groups
            .iter()
            .find(|x| x.index == g)
            .map_or(0, |x| x.bus),
        _ => snap.buses.first().map_or(0, |b| b.index),
    };
    let right_pane =
        bus_right_inspector(ui, t, snap, part, inspected_bus_idx, selection, state, out)
            .w(t.size.control * 11.5)
            .shrink(0);

    sections_in_line(t, [center_pane, right_pane]).align(Align::Stretch)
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
        false,
        out,
    )
}

// ============================================================================
// 1. KODA Channels & Buses Routing Strip
// ============================================================================

#[allow(clippy::too_many_lines)]
fn channels_and_buses_view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let fader_h = t.size.control * 2.75;
    let fader_w = t.size.control * 0.95;
    let strip_w = t.size.control * 3.1;
    let ticks = METER_TICKS.map(|d| meter::db_to_norm(d) as f32);
    let zero_at = meter::db_to_norm(0.0) as f32;

    // --- Left Bank: SIGNALS (Group strips with level, pan, S/M, target Bus badge) ---
    let mut signal_strips: Vec<El> = Vec::with_capacity(snap.groups.len());
    for g in &snap.groups {
        signal_strips.push(signal_channel_strip(
            ui,
            t,
            snap,
            part,
            g,
            selection,
            (strip_w, fader_w, fader_h),
            zero_at,
            &ticks,
            out,
        ));
    }

    let signals_body = if signal_strips.is_empty() {
        well(
            t,
            [label(t, "No signal groups")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el()],
        )
    } else {
        strip_nowrap(t, signal_strips)
            .scroll_x()
            .id(format!("ed-{part}-fxc-sig-bar"))
    };

    let signals_bank = card(
        t,
        [header_body(
            t,
            bar(
                t,
                [label(t, "Signals").ty(Type::Label).tone(Tone::Ink).el()],
                [label(t, format!("{} groups", snap.groups.len()))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()],
            ),
            signals_body,
        )],
    )
    .grow(1.0)
    .min_w(0);

    // --- Right Bank: BUSES (Color-accented vertical fader_meter strips + Add Bus) ---
    let (add_bus_el, add_bus_hit) = kit_btn_soft(ui, t, format!("ed-{part}-fxc-bus-add"), "+ Bus");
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

    let mut bus_strips: Vec<El> = Vec::with_capacity(snap.buses.len());
    for b in &snap.buses {
        bus_strips.push(bus_channel_strip(
            ui,
            t,
            snap,
            part,
            b,
            selection,
            (strip_w, fader_w, fader_h),
            zero_at,
            &ticks,
            out,
        ));
    }

    let buses_body = if bus_strips.is_empty() {
        well(
            t,
            [label(t, "No buses configured")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el()],
        )
    } else {
        strip_nowrap(t, bus_strips)
            .scroll_x()
            .id(format!("ed-{part}-fxc-bus-bar"))
    };

    let buses_bank = card(
        t,
        [header_body(
            t,
            bar(
                t,
                [label(t, "Buses").ty(Type::Label).tone(Tone::Ink).el()],
                [add_bus_el],
            ),
            buses_body,
        )],
    )
    .grow(1.0)
    .min_w(0);

    sections_in_line(t, [signals_bank, buses_bank]).align(Align::Stretch)
}

#[allow(clippy::too_many_arguments)]
fn signal_channel_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    g: &EditorGroup,
    selection: &mut EditorSelection,
    dims: (f32, f32, f32),
    zero_at: f32,
    ticks: &[f32; 4],
    out: &mut Vec<Action>,
) -> El {
    let (strip_w, fader_w, fader_h) = dims;
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let is_sel = selection.active_rack == EditorRack::Group(g.index);

    // Header: click to focus this group's Insert FX rack
    let hdr_id = format!("ed-{part}-fxc-sig-{}-hdr", g.index);
    if activated(ui, &hdr_id) {
        selection.active_rack = EditorRack::Group(g.index);
        selection.scope = EditScope::Group {
            part: part_u8,
            group: g.index,
        };
    }
    let header_el = strip_nowrap(
        t,
        [
            dot(
                t,
                if g.active_voices > 0 {
                    Tone::Success
                } else {
                    Tone::Dim
                },
            ),
            label(t, short_name(&g.name, 9))
                .ty(Type::Caption)
                .tone(if is_sel { Tone::Accent } else { Tone::Ink })
                .el()
                .lines(1),
        ],
    )
    .center()
    .id(&hdr_id)
    .cursor(Cursor::Pointer)
    .control(A11y::new(
        format!("Select signal group {}", g.name),
        "button",
    ))
    .tip(format!("{} · click to edit Group Insert FX", g.name));

    // Pan wedges
    let pan_txt = format_pan(f64::from(g.pan));
    let mut pan_v = EditorVal::new(
        format!("ed-{part}-fxc-sig-{}-pan", g.index),
        format!("{} Pan", g.name),
        f64::from(g.pan),
        -1.0,
        1.0,
        0.0,
        &pan_txt,
    );
    let pan_el = pan_wedges(ui, t, &mut pan_v)
        .el()
        .h(t.size.line)
        .tip(format!("Pan {pan_txt}"));
    if pan_v.changed {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 23, g.index, 1),
            EditOp::SetGroupGainPanTune {
                group: g.index,
                volume_db: g.volume_db,
                pan: pan_v.value as f32,
                tune_semitones: g.tune_semitones,
            },
        );
    }

    // Vertical fader_meter
    let vol_txt = format!("{:+.1}", g.volume_db);
    let mut fv = EditorVal::new(
        format!("ed-{part}-fxc-sig-{}-vol", g.index),
        format!("{} Level", g.name),
        f64::from(g.volume_db),
        meter::MIXER_METER_FLOOR_DB,
        meter::MIXER_METER_CEIL_DB,
        0.0,
        &vol_txt,
    );
    let activity = if g.muted || g.purged {
        0.0
    } else if g.active_voices > 0 {
        (0.35 + 0.12 * f32::from(g.active_voices.min(5))).min(0.92)
            * (meter::db_to_norm(f64::from(g.volume_db)) as f32)
    } else {
        0.0
    };
    let fader_el = fader_meter(ui, t, &mut fv, [activity, activity * 0.94])
        .zero_at(zero_at)
        .ticks(ticks)
        .cap_flush(true)
        .border(false)
        .el()
        .size(fader_w, fader_h)
        .tip(format!("{} Volume: {vol_txt} dB", g.name));
    if fv.changed {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 23, g.index, 0),
            EditOp::SetGroupGainPanTune {
                group: g.index,
                volume_db: fv.value as f32,
                pan: g.pan,
                tune_semitones: g.tune_semitones,
            },
        );
    }

    // S / M toggles
    let (s_el, s_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-fxc-sig-{}-s", g.index),
        "S",
        g.solo,
        ToggleStyle::latch(Tone::Accent),
    );
    if s_hit {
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
    let (m_el, m_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-fxc-sig-{}-m", g.index),
        "M",
        g.muted,
        ToggleStyle::latch(Tone::Warning),
    );
    if m_hit {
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

    // Target Bus badge with color accent strip (click cycles assigned target bus)
    let bus_color = bus_series_color(t, g.bus);
    let target_bus_name = snap
        .buses
        .iter()
        .find(|b| b.index == g.bus)
        .map_or("Main", |b| b.name.as_str());
    let bus_badge_id = format!("ed-{part}-fxc-sig-{}-bus", g.index);
    let bus_badge_txt = short_name(target_bus_name, 8);
    let (bus_btn_el, bus_hit) = kit_btn_ghost(ui, t, &bus_badge_id, &bus_badge_txt);
    if bus_hit && !snap.buses.is_empty() {
        let cur_pos = snap
            .buses
            .iter()
            .position(|b| b.index == g.bus)
            .unwrap_or(0);
        if let Some(next_bus) = snap.buses.get((cur_pos + 1) % snap.buses.len()) {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupSource {
                    group: g.index,
                    keytrack: g.keytrack,
                    speed: g.speed,
                    bus: next_bus.index,
                },
            );
        }
    }
    let accent_bar = plate(bus_color, [])
        .w(Len::Fill)
        .h(t.space.xxs.max(t.stroke.bold));
    let target_badge = block_of(
        t,
        [
            bus_btn_el.tip(format!("Routed to {target_bus_name} · click to cycle bus")),
            accent_bar,
        ],
    )
    .w(Len::Fill);

    let role = if is_sel { Role::Control } else { Role::Group };
    Skin::new(role)
        .apply(
            t,
            block_of(
                t,
                [
                    header_el,
                    label(t, pan_txt)
                        .ty(Type::Micro)
                        .face(Face::Mono)
                        .tone(Tone::Dim)
                        .el(),
                    pan_el,
                    fader_el,
                    label(t, vol_txt)
                        .ty(Type::Micro)
                        .face(Face::Mono)
                        .tone(Tone::Ink)
                        .el(),
                    cells(t, [s_el, m_el]),
                    target_badge,
                ],
            )
            .align(Align::Center),
        )
        .w(strip_w)
        .shrink(0)
}

#[allow(clippy::too_many_arguments)]
fn bus_channel_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    b: &EditorBus,
    selection: &mut EditorSelection,
    dims: (f32, f32, f32),
    zero_at: f32,
    ticks: &[f32; 4],
    out: &mut Vec<Action>,
) -> El {
    let (strip_w, fader_w, fader_h) = dims;
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let is_active = selection.active_rack == EditorRack::Bus(b.index);
    let bus_color = bus_series_color(t, b.index);
    let banner_ink = contrasting_tone(t, bus_color);

    // Preserves `ed-{part}-fxc-scope-bus-{b.index}` ID for bus selection!
    let bid = format!("ed-{part}-fxc-scope-bus-{}", b.index);
    if activated(ui, &bid) {
        selection.active_rack = EditorRack::Bus(b.index);
        selection.scope = EditScope::Bus {
            part: part_u8,
            bus: b.index,
        };
    }

    let banner = plate(
        bus_color,
        [ink_text(
            t,
            short_name(&b.name, 9),
            Type::Caption,
            Face::Body,
            t.tone(banner_ink),
        )
        .lines(1)
        .center()],
    )
    .w(Len::Fill)
    .h(t.size.control)
    .center()
    .cursor(Cursor::Pointer)
    .control(A11y::new(format!("Select bus {}", b.name), "button"))
    .tip(format!(
        "{} (st.{}) · click to inspect bus & FX chain",
        b.name,
        u16::from(b.output) + 1
    ))
    .id(&bid);

    // Pan wedges
    let pan_txt = format_pan(f64::from(b.pan));
    let mut pan_v = EditorVal::new(
        format!("ed-{part}-fxc-bus-{}-pan", b.index),
        format!("{} Pan", b.name),
        f64::from(b.pan),
        -1.0,
        1.0,
        0.0,
        &pan_txt,
    );
    let pan_el = pan_wedges(ui, t, &mut pan_v)
        .el()
        .h(t.size.line)
        .tip(format!("{} Pan {pan_txt}", b.name));
    if pan_v.changed {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 24, b.index, 1),
            EditOp::SetBusMix {
                bus: b.index,
                volume_db: b.volume_db,
                pan: pan_v.value as f32,
            },
        );
    }

    // Vertical fader_meter
    let vol_txt = format!("{:+.1}", b.volume_db);
    let mut fv = EditorVal::new(
        format!("ed-{part}-fxc-bus-{}-vol", b.index),
        format!("{} Volume", b.name),
        f64::from(b.volume_db),
        meter::MIXER_METER_FLOOR_DB,
        meter::MIXER_METER_CEIL_DB,
        0.0,
        &vol_txt,
    );
    let feeding_voices: u16 = snap
        .groups
        .iter()
        .filter(|g| g.bus == b.index && !g.muted)
        .map(|g| g.active_voices)
        .sum();
    let bus_peak = if b.muted || feeding_voices == 0 {
        0.0
    } else {
        (0.4 + 0.1 * f32::from(feeding_voices.min(5))).min(0.94)
            * (meter::db_to_norm(f64::from(b.volume_db)) as f32)
    };
    let fader_el = fader_meter(ui, t, &mut fv, [bus_peak, bus_peak * 0.96])
        .zero_at(zero_at)
        .ticks(ticks)
        .cap_flush(true)
        .border(false)
        .el()
        .size(fader_w, fader_h)
        .tip(format!("{} Volume: {vol_txt} dB", b.name));
    if fv.changed {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 24, b.index, 0),
            EditOp::SetBusMix {
                bus: b.index,
                volume_db: fv.value as f32,
                pan: b.pan,
            },
        );
    }

    // S / M toggles
    let (s_el, s_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-fxc-bus-{}-s", b.index),
        "S",
        b.solo,
        ToggleStyle::latch(Tone::Accent),
    );
    if s_hit {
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
    let (m_el, m_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-fxc-bus-{}-m", b.index),
        "M",
        b.muted,
        ToggleStyle::latch(Tone::Warning),
    );
    if m_hit {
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

    // Power / FX indicator dots
    let bus_fx: Vec<&EditorEffectSlot> = snap
        .effects
        .iter()
        .filter(|e| e.rack == EditorRack::Bus(b.index) && !e.empty && !e.kind.is_empty())
        .collect();
    let active_fx = bus_fx.iter().filter(|e| !e.bypassed).count();
    let fx_dot_tone = if active_fx > 0 {
        Tone::Success
    } else if !bus_fx.is_empty() {
        Tone::Warning
    } else {
        Tone::Dim
    };
    let fx_btn_id = format!("ed-{part}-fxc-bus-{}-fx", b.index);
    if activated(ui, &fx_btn_id) {
        selection.active_rack = EditorRack::Bus(b.index);
        selection.scope = EditScope::Bus {
            part: part_u8,
            bus: b.index,
        };
    }
    let fx_indicator = strip_nowrap(
        t,
        [
            dot(t, fx_dot_tone),
            label(t, format!("fx {}", bus_fx.len()))
                .ty(Type::Micro)
                .face(Face::Mono)
                .tone(if active_fx > 0 { Tone::Ink } else { Tone::Dim })
                .el(),
        ],
    )
    .center()
    .cursor(Cursor::Pointer)
    .control(A11y::new(format!("{} insert effects", b.name), "button"))
    .tip(format!(
        "{active_fx}/{} active effects on {}",
        bus_fx.len(),
        b.name
    ))
    .id(&fx_btn_id);

    let out_tag = label(t, format!("st.{}", u16::from(b.output) + 1))
        .ty(Type::Micro)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el();

    let role = if is_active {
        Role::Control
    } else {
        Role::Group
    };
    Skin::new(role)
        .apply(
            t,
            block_of(
                t,
                [
                    banner,
                    label(t, pan_txt)
                        .ty(Type::Micro)
                        .face(Face::Mono)
                        .tone(Tone::Dim)
                        .el(),
                    pan_el,
                    fader_el,
                    label(t, vol_txt)
                        .ty(Type::Micro)
                        .face(Face::Mono)
                        .tone(Tone::Ink)
                        .el(),
                    cells(t, [s_el, m_el]),
                    fx_indicator,
                    out_tag,
                ],
            )
            .align(Align::Center),
        )
        .w(strip_w)
        .shrink(0)
}

// ============================================================================
// 2. Horizontal 8-Slot FX Chain Bar + Visual Effects Rack
// ============================================================================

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
    show_all_visual_cards: bool,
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

        // Categorized multi-column `action_menu_at` type selector for this slot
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

        let led_tone = match entry {
            Some(fx) if !fx.empty && !fx.kind.is_empty() && !fx.bypassed => Tone::Success,
            Some(fx) if !fx.empty && !fx.kind.is_empty() => Tone::Warning,
            _ => Tone::Dim,
        };

        let mut controls: Vec<El> = vec![
            dot(t, led_tone),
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

    // Visual Effect Module Studio Cards (selected slot first, then remaining loaded effects in full view)
    let mut populated: Vec<&EditorEffectSlot> = existing
        .iter()
        .copied()
        .filter(|e| !e.empty && !e.kind.is_empty())
        .collect();
    populated.sort_by_key(|e| e.slot);

    let mut visual_cards: Vec<El> = Vec::new();
    if let Some(sel_fx) = populated.iter().copied().find(|e| e.slot == *selected_slot) {
        visual_cards.push(visual_effect_module_card(
            ui,
            t,
            snap,
            part,
            id_prefix,
            rack_kind,
            scope,
            sel_fx,
            max_slot,
            true,
            selected_slot,
            out,
        ));
    }
    if show_all_visual_cards {
        for fx in &populated {
            if fx.slot == *selected_slot {
                continue;
            }
            visual_cards.push(visual_effect_module_card(
                ui,
                t,
                snap,
                part,
                id_prefix,
                rack_kind,
                scope,
                fx,
                max_slot,
                false,
                selected_slot,
                out,
            ));
        }
    }

    let detail = if visual_cards.is_empty() {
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
    } else {
        group(t, visual_cards)
    };

    group(t, [rack_bar, detail])
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn visual_effect_module_card(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    id_prefix: &str,
    rack_kind: EditorRack,
    scope: EditScope,
    fx: &EditorEffectSlot,
    max_slot: usize,
    is_selected: bool,
    selected_slot: &mut u8,
    out: &mut Vec<Action>,
) -> El {
    let family = classify_effect(&fx.kind);
    let glyph_kind = family_signal_glyph(family);
    let activity = if fx.bypassed { 0.15 } else { 0.78 };

    // Module power button in header (distinct ID from slot bar `-byp-` to avoid collisions)
    let (pwr_el, pwr_hit) = power_toggle_btn(
        ui,
        t,
        format!("{id_prefix}-mod-pwr-{}", fx.slot),
        if fx.bypassed {
            format!("Enable {}", fx.kind)
        } else {
            format!("Bypass {}", fx.kind)
        },
        !fx.bypassed,
    );
    if pwr_hit {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetEffectBypass {
                scope,
                slot: fx.slot,
                bypassed: !fx.bypassed,
            },
        );
    }

    let (mv_left_el, mv_left_hit) =
        kit_btn_ghost(ui, t, format!("{id_prefix}-mv-l-{}", fx.slot), "< Move");
    let (mv_right_el, mv_right_hit) =
        kit_btn_ghost(ui, t, format!("{id_prefix}-mv-r-{}", fx.slot), "Move >");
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

    let header = bar(
        t,
        [strip_nowrap(
            t,
            [
                pwr_el,
                dot(
                    t,
                    if fx.bypassed {
                        Tone::Warning
                    } else {
                        Tone::Success
                    },
                ),
                signal_glyph(t, glyph_kind, activity, !fx.bypassed)
                    .size(t.size.icon, t.size.icon)
                    .fixed(),
                label(t, format!("{} · {}", fx.kind, family_badge(family)))
                    .ty(Type::Label)
                    .tone(if fx.bypassed { Tone::Dim } else { Tone::Ink })
                    .el(),
                label(t, format!("Slot {}", fx.slot + 1))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el(),
            ],
        )],
        [strip_nowrap(t, [mv_left_el, mv_right_el])],
    );

    // Real mathematical visual response display for this effect family
    let visual_plot = render_effect_visual(t, fx, family);

    // Single-label KODA studio capsule knobs (zero double-label duplication!)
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
        let mod_delta = mod_delta_for_target(snap, mod_grp, &param.name)
            .or_else(|| mod_delta_for_target(snap, mod_grp, &fx.kind));
        let (k_el, val, chg) = studio_capsule_knob(
            ui,
            t,
            format!("{id_prefix}-s-{}-p-{}", fx.slot, param.id),
            &param.name,
            f64::from(param.norm),
            (0.0, 1.0, f64::from(param.default_norm)),
            &disp,
            mod_delta,
        );
        if chg {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 20, usize::from(fx.slot), usize::from(param.id)),
                EditOp::SetEffectParam {
                    scope,
                    slot: fx.slot,
                    param: param.id,
                    value: val as f32,
                },
            );
        }
        knobs.push(k_el);
    }

    let knob_row = if knobs.is_empty() {
        label(t, "No exposed parameters on this effect slot.")
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el()
    } else {
        strip(t, knobs)
    };

    let body = header_body(t, header, group(t, [visual_plot, knob_row]));
    let card_el = if is_selected {
        card(t, [body])
    } else {
        Skin::new(Role::Group).apply(t, body)
    };
    if fx.bypassed {
        card_el.opacity(0.62)
    } else {
        card_el
    }
}

/// KODA-style single-label rotary capsule knob (`[ring | LABEL \n VALUE]`), avoiding the
/// double-label duplication of `Knob::el()` wrapped in extra `label()` nodes.
#[allow(clippy::too_many_arguments)]
fn studio_capsule_knob(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    title: &str,
    val: f64,
    (lo, hi, default): (f64, f64, f64),
    readout: &str,
    mod_delta: Option<f32>,
) -> (El, f64, bool) {
    let mut v = EditorVal::new(id, title, val, lo, hi, default, readout);
    let mut k = knob(ui, t, &mut v);
    if let Some(delta) = mod_delta
        && delta.abs() > 1e-4
    {
        let _ = ring_arc_angles(delta, ModPolarity::Bipolar);
        k = k.mod_span(ModSpan::new(delta));
    }
    let readout_col = block_of(
        t,
        [
            label(t, title)
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el()
                .lines(1),
            label(t, readout)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el()
                .lines(1),
        ],
    );
    let el = k.capsule(t.size.knob, readout_col);
    (el, v.value, v.changed)
}

// ============================================================================
// 3. Real Mathematical Visual Effect Displays
// ============================================================================

fn render_effect_visual(t: &Tokens, fx: &EditorEffectSlot, family: EffectFamily) -> El {
    let plot_h = t.size.control * 5.2;
    let accent = t.tone(if fx.bypassed { Tone::Dim } else { Tone::Accent });
    let secondary = t.tone(if fx.bypassed {
        Tone::Dim
    } else {
        Tone::Success
    });
    let warn = t.tone(if fx.bypassed {
        Tone::Dim
    } else {
        Tone::Warning
    });

    match family {
        EffectFamily::FilterEq => {
            let curve = compute_filter_eq_curve(&fx.kind, &fx.params, CURVE_SAMPLES);
            let freq_grid = [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0]
                .into_iter()
                .map(freq_to_x)
                .collect();
            let db_grid = vec![1.0 / 6.0, 2.0 / 6.0, 4.0 / 6.0, 5.0 / 6.0];
            let plot = response_plot_canvas(
                ResponsePlotCanvas::from_tokens(t)
                    .curve(curve)
                    .grid(db_grid, freq_grid)
                    .zero(0.5)
                    .diverging(accent, warn)
                    .plot_ink(accent),
            )
            .w(Len::Fill)
            .h(plot_h);
            let axis = ruler(
                t,
                vec![
                    (freq_to_x(20.0) as f32, "20".into()),
                    (freq_to_x(100.0) as f32, "100".into()),
                    (freq_to_x(500.0) as f32, "500".into()),
                    (freq_to_x(1_000.0) as f32, "1k".into()),
                    (freq_to_x(5_000.0) as f32, "5k".into()),
                    (freq_to_x(20_000.0) as f32, "20k".into()),
                ],
            );
            well(t, [block_of(t, [plot, axis])])
        }
        EffectFamily::Dynamics => {
            let dyn_data = compute_dynamics_curve(&fx.kind, &fx.params, CURVE_SAMPLES);
            let grid_lines = vec![0.2, 0.4, 0.6, 0.8];
            let plot = response_plot_canvas(
                ResponsePlotCanvas::from_tokens(t)
                    .curve(dyn_data.transfer)
                    .own(dyn_data.reference, t.tone(Tone::Dim))
                    .reduction(vec![dyn_data.reduction])
                    .grid(grid_lines.clone(), grid_lines)
                    .zero(0.5)
                    .plot_ink(accent)
                    .edge_color(warn),
            )
            .w(Len::Fill)
            .h(plot_h);
            let axis = ruler(
                t,
                vec![
                    (0.0, "-60 dB".into()),
                    (1.0 / 3.0, "-40".into()),
                    (2.0 / 3.0, "-20".into()),
                    (1.0, "0 dB".into()),
                ],
            );
            let gr_meter = bar(
                t,
                [label(t, "GR")
                    .ty(Type::Micro)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()],
                [BipolarMeter::from_tokens(t, -dyn_data.gr_preview)
                    .colors(secondary, warn)
                    .el()
                    .w(t.size.control * 5.0)
                    .h(t.size.dot)],
            );
            well(t, [block_of(t, [plot, axis, gr_meter])])
        }
        EffectFamily::Waveshaper => {
            let ws = compute_waveshaper_curve(&fx.kind, &fx.params, CURVE_SAMPLES);
            let grid_lines = vec![0.25, 0.75];
            let plot = response_plot_canvas(
                ResponsePlotCanvas::from_tokens(t)
                    .curve(ws.transfer)
                    .own(ws.reference, t.tone(Tone::Dim))
                    .grid(grid_lines.clone(), grid_lines)
                    .zero(0.5)
                    .diverging(accent, secondary)
                    .plot_ink(accent),
            )
            .w(Len::Fill)
            .h(plot_h)
            .grow(1.0);

            let harm_bars: Vec<(f32, Color)> = ws
                .harmonics
                .iter()
                .enumerate()
                .map(|(i, &lvl)| {
                    let c = if i == 0 {
                        t.tone(Tone::Dim)
                    } else if i % 2 == 1 {
                        accent
                    } else {
                        warn
                    };
                    (lvl, c)
                })
                .collect();
            let harm_panel = block_of(
                t,
                [
                    label(t, "Harmonics")
                        .ty(Type::Micro)
                        .face(Face::Mono)
                        .tone(Tone::Dim)
                        .el(),
                    bars(t, &harm_bars, Tone::Well).h(plot_h - t.size.line),
                ],
            )
            .w(t.size.control * 3.8)
            .shrink(0);

            well(
                t,
                [sections_in_line(t, [plot, harm_panel]).align(Align::Stretch)],
            )
        }
        EffectFamily::Reverb => {
            let rev = compute_reverb_decay(&fx.params, CURVE_SAMPLES);
            let plot = response_plot_canvas(
                ResponsePlotCanvas::from_tokens(t)
                    .curve(rev.lf_decay)
                    .own(rev.hf_decay, secondary)
                    .grid(vec![0.25, 0.5, 0.75], vec![0.2, 0.4, 0.6, 0.8])
                    .zero(0.96)
                    .diverging(accent, accent)
                    .plot_ink(accent),
            )
            .w(Len::Fill)
            .h(plot_h);
            let axis = ruler(
                t,
                vec![
                    (0.0, "0 ms".into()),
                    (0.25, rev.tick_25),
                    (0.5, rev.tick_50),
                    (1.0, rev.tick_100),
                ],
            );
            well(t, [block_of(t, [plot, axis])])
        }
        EffectFamily::Delay => {
            let dly = compute_delay_taps(&fx.kind, &fx.params);
            let tap_bars: Vec<(f32, Color)> = dly
                .taps
                .iter()
                .enumerate()
                .map(|(i, &(lvl, is_right))| {
                    let c = if is_right {
                        secondary
                    } else if i == 0 {
                        accent
                    } else {
                        t.color.series((i % 4) as u8)
                    };
                    (lvl, c)
                })
                .collect();
            let env_pts: Arc<[(f32, f32)]> = Arc::from(dly.envelope);
            let tap_view = stack![
                bars(t, &tap_bars, Tone::Well).h(plot_h),
                curve_filled(t, env_pts, Tone::Accent, t.stroke.regular, 0.16)
                    .w(Len::Fill)
                    .h(plot_h)
            ];
            let axis = ruler(
                t,
                vec![
                    (0.0, "Dry".into()),
                    (0.33, dly.tick_a),
                    (0.66, dly.tick_b),
                    (1.0, dly.tick_c),
                ],
            );
            well(t, [block_of(t, [tap_view, axis])])
        }
        EffectFamily::StereoImager => {
            let st = compute_stereo_imager(&fx.params, CURVE_SAMPLES);
            // Left: M/S stereo vector field lobe + balance meter (KODA Stereo Imager left pane)
            let field_plot = response_plot_canvas(
                ResponsePlotCanvas::from_tokens(t)
                    .curve(st.field_lobe)
                    .own(st.field_axis, t.tone(Tone::Dim))
                    .grid(vec![0.25, 0.5, 0.75], vec![0.25, 0.5, 0.75])
                    .zero(0.95)
                    .diverging(accent, accent)
                    .plot_ink(accent),
            )
            .w(Len::Fill)
            .h(plot_h);
            let field_col = block_of(
                t,
                [
                    field_plot,
                    BipolarMeter::from_tokens(t, st.balance)
                        .colors(accent, accent)
                        .el()
                        .w(Len::Fill)
                        .h(t.size.dot),
                ],
            )
            .w(t.size.control * 6.5)
            .shrink(0);

            // Right: Stereo Width vs Frequency (20 Hz - 20 kHz, 0% - 200%, KODA right pane)
            let freq_grid = [50.0, 100.0, 500.0, 1000.0, 5000.0, 10000.0]
                .into_iter()
                .map(freq_to_x)
                .collect();
            let width_plot = response_plot_canvas(
                ResponsePlotCanvas::from_tokens(t)
                    .curve(st.width_curve)
                    .grid(vec![0.25, 0.5, 0.75], freq_grid)
                    .zero(0.5)
                    .diverging(accent, secondary)
                    .plot_ink(accent),
            )
            .w(Len::Fill)
            .h(plot_h);
            let width_axis = ruler(
                t,
                vec![
                    (freq_to_x(50.0) as f32, "50".into()),
                    (freq_to_x(100.0) as f32, "100".into()),
                    (freq_to_x(500.0) as f32, "500".into()),
                    (freq_to_x(1_000.0) as f32, "1k".into()),
                    (freq_to_x(5_000.0) as f32, "5k".into()),
                    (freq_to_x(10_000.0) as f32, "10k".into()),
                ],
            );
            let width_col = block_of(t, [width_plot, width_axis]).grow(1.0).min_w(0);

            well(
                t,
                [sections_in_line(t, [field_col, width_col]).align(Align::Stretch)],
            )
        }
        EffectFamily::Modulation => {
            let mod_data = compute_modulation_curve(&fx.kind, &fx.params, CURVE_SAMPLES);
            let plot = response_plot_canvas(
                ResponsePlotCanvas::from_tokens(t)
                    .curve(mod_data.primary)
                    .own(mod_data.secondary, secondary)
                    .grid(vec![0.25, 0.5, 0.75], vec![0.25, 0.5, 0.75])
                    .zero(0.5)
                    .diverging(accent, secondary)
                    .plot_ink(accent),
            )
            .w(Len::Fill)
            .h(plot_h);
            let axis = ruler(
                t,
                vec![
                    (0.0, mod_data.x0),
                    (0.5, mod_data.x50),
                    (1.0, mod_data.x100),
                ],
            );
            well(t, [block_of(t, [plot, axis])])
        }
    }
}

// ============================================================================
// 4. Right Inspector: BUS PROPERTIES | INSERT FX | SEND LEVELS
// ============================================================================

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn bus_right_inspector(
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
        return inspector(
            t,
            [section(
                t,
                "Bus Inspector",
                [label(t, "No buses available")
                    .ty(Type::Caption)
                    .tone(Tone::Dim)
                    .el()],
            )],
        );
    };

    let part_u8 = u8::try_from(part).unwrap_or(0);
    let bus_color = bus_series_color(t, bus.index);

    // Selection header
    let sel_header = card(
        t,
        [bar(
            t,
            [block_of(
                t,
                [
                    label(t, "Selection").ty(Type::Caption).tone(Tone::Dim).el(),
                    label(t, &bus.name).ty(Type::Label).tone(Tone::Ink).el(),
                ],
            )],
            [swatch(t, bus_color)],
        )],
    );

    // --- BUS PROPERTIES ---
    let lbl_w = t.size.control * 2.2;
    let vol_disp = format!("{:+.1} dB", bus.volume_db);
    let mut vol_v = EditorVal::new(
        format!("ed-{part}-bus-{}-vol", bus.index),
        "Volume",
        f64::from(bus.volume_db),
        -60.0,
        12.0,
        0.0,
        &vol_disp,
    );
    let vol_ctrl = strip_nowrap(
        t,
        [
            morf_kit_controls::slider(ui, t, &mut vol_v).el().grow(1.0),
            label(t, &vol_disp)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el()
                .shrink(0),
        ],
    )
    .grow(1.0);
    if vol_v.changed {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 21, bus.index, 0),
            EditOp::SetBusMix {
                bus: bus.index,
                volume_db: vol_v.value as f32,
                pan: bus.pan,
            },
        );
    }
    let vol_el = container::form_pair(t, "Volume", lbl_w, vol_ctrl);

    let pan_txt = format_pan(f64::from(bus.pan));
    let mut pan_v = EditorVal::new(
        format!("ed-{part}-bus-{}-pan", bus.index),
        "Pan",
        f64::from(bus.pan),
        -1.0,
        1.0,
        0.0,
        &pan_txt,
    );
    let pan_ctrl = strip_nowrap(
        t,
        [
            pan_wedges(ui, t, &mut pan_v).el().h(t.size.line).grow(1.0),
            label(t, &pan_txt)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el()
                .shrink(0),
        ],
    )
    .grow(1.0);
    if pan_v.changed {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 21, bus.index, 1),
            EditOp::SetBusMix {
                bus: bus.index,
                volume_db: bus.volume_db,
                pan: pan_v.value as f32,
            },
        );
    }
    let pan_row = container::form_pair(t, "Pan", lbl_w, pan_ctrl);

    let mut out_idx = usize::from(bus.output.min(15));
    let out_r = select(
        ui,
        t,
        &format!("ed-{part}-bus-{}-out-sel", bus.index),
        &mut out_idx,
        &OUT_LABELS,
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
    let out_row = container::form_pair(t, "Output", lbl_w, out_r.el);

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

    let (add_el, add_hit) =
        kit_btn_soft(ui, t, format!("ed-{part}-bus-{}-add", bus.index), "+ Bus");
    if add_hit {
        emit_edit(
            out,
            part,
            0,
            EditOp::AddBus {
                name: format!("Bus {}", snap.buses.len() + 1),
            },
        );
    }
    let mut bus_actions = vec![mute_el, solo_el, add_el];
    if bus.index > 0 && snap.buses.len() > 1 {
        let (rem_el, rem_hit) =
            kit_btn_danger(ui, t, format!("ed-{part}-bus-{}-rem", bus.index), "Remove");
        if rem_hit {
            emit_edit(out, part, 0, EditOp::RemoveBus { bus: bus.index });
            if selection.active_rack == EditorRack::Bus(bus.index) {
                selection.active_rack = EditorRack::Bus(0);
            }
        }
        bus_actions.push(rem_el);
    }

    let props_section = section(
        t,
        "Bus Properties",
        [card(
            t,
            [group(t, [vol_el, pan_row, out_row, strip(t, bus_actions)])],
        )],
    );

    // --- INSERT FX (1..8 numbered list + Bypass All, matching koda-routing.png) ---
    let bus_rack = EditorRack::Bus(bus.index);
    let bus_scope = EditScope::Rack {
        part: part_u8,
        rack: bus_rack,
    };
    let bus_slots: Vec<&EditorEffectSlot> =
        snap.effects.iter().filter(|e| e.rack == bus_rack).collect();
    let populated_bus_fx: Vec<&EditorEffectSlot> = bus_slots
        .iter()
        .copied()
        .filter(|e| !e.empty && !e.kind.is_empty())
        .collect();
    let all_bypassed = !populated_bus_fx.is_empty() && populated_bus_fx.iter().all(|e| e.bypassed);

    let (bypass_all_el, bypass_all_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-fxc-insp-bypass-all"),
        "Bypass All",
        all_bypassed,
        ToggleStyle::latch(Tone::Warning),
    );
    if bypass_all_hit && !populated_bus_fx.is_empty() {
        let target_bypass = !all_bypassed;
        for fx in &populated_bus_fx {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetEffectBypass {
                    scope: bus_scope,
                    slot: fx.slot,
                    bypassed: target_bypass,
                },
            );
        }
    }

    let mut fx_rows: Vec<El> = Vec::with_capacity(8);
    for slot_idx in 0u8..8 {
        let entry = bus_slots
            .iter()
            .copied()
            .find(|e| e.slot == slot_idx && !e.empty && !e.kind.is_empty());
        let num_el = label(t, format!("{}", slot_idx + 1))
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el()
            .w(t.size.line)
            .shrink(0);

        let row_el = if let Some(fx) = entry {
            let (byp_el, byp_hit) = power_toggle_btn(
                ui,
                t,
                format!("ed-{part}-fxc-insp-fx-byp-{slot_idx}"),
                if fx.bypassed {
                    "Enable FX"
                } else {
                    "Bypass FX"
                },
                !fx.bypassed,
            );
            if byp_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetEffectBypass {
                        scope: bus_scope,
                        slot: slot_idx,
                        bypassed: !fx.bypassed,
                    },
                );
            }
            let (slot_btn, slot_hit) =
                kit_btn_soft(ui, t, format!("ed-{part}-fxc-insp-fx-{slot_idx}"), &fx.kind);
            if slot_hit {
                selection.active_rack = bus_rack;
                selection.rack_fx_slot = slot_idx;
            }
            let (rem_el, rem_hit) =
                kit_btn_danger(ui, t, format!("ed-{part}-fxc-insp-fx-rem-{slot_idx}"), "×");
            if rem_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::RemoveEffect {
                        scope: bus_scope,
                        slot: slot_idx,
                    },
                );
            }
            strip_nowrap(t, [num_el, byp_el, slot_btn.grow(1.0), rem_el])
        } else {
            let (add_slot_el, add_slot_hit) =
                kit_btn_ghost(ui, t, format!("ed-{part}-fxc-insp-fx-{slot_idx}"), "+");
            if add_slot_hit {
                selection.active_rack = bus_rack;
                selection.rack_fx_slot = slot_idx;
                state.fx_picker_target = Some((bus_scope, slot_idx));
                state.fx_picker_open = true;
            }
            strip_nowrap(t, [num_el, dot(t, Tone::Dim), add_slot_el.grow(1.0)])
        };
        fx_rows.push(row_el);
    }

    let insert_fx_section = section(
        t,
        "Insert FX",
        [card(
            t,
            [header_body(
                t,
                bar(
                    t,
                    [label(t, format!("{}/8 slots", populated_bus_fx.len()))
                        .ty(Type::Caption)
                        .face(Face::Mono)
                        .tone(Tone::Dim)
                        .el()],
                    [bypass_all_el],
                ),
                block_of(t, fx_rows),
            )],
        )],
    );

    // --- SEND LEVELS (dial per send, matching koda-routing.png) ---
    let mut send_dials: Vec<El> = Vec::with_capacity(bus.sends.len());
    for &(send_idx, ref send_name, level_db) in &bus.sends {
        let disp = format!("{level_db:+.1} dB");
        let (dial_el, next_val, chg) = studio_capsule_knob(
            ui,
            t,
            format!("ed-{part}-bus-{}-send-{send_idx}", bus.index),
            &format!("{} · {send_name}", send_idx + 1),
            f64::from(level_db),
            (-60.0, 6.0, -60.0),
            &disp,
            None,
        );
        if chg {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 22, bus.index, usize::from(send_idx)),
                EditOp::SetBusSend {
                    bus: bus.index,
                    send: send_idx,
                    level_db: next_val as f32,
                },
            );
        }
        send_dials.push(dial_el);
    }

    let sends_body = if send_dials.is_empty() {
        label(t, "No send destinations configured.")
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el()
    } else {
        group(t, send_dials)
    };
    let sends_section = section(t, "Send Levels", [card(t, [sends_body])]);

    inspector(
        t,
        [
            sel_header,
            rule(t),
            props_section,
            rule(t),
            insert_fx_section,
            rule(t),
            sends_section,
        ],
    )
    .id(format!("ed-{part}-fxc-inspector"))
}

// ============================================================================
// 5. Categorized Multi-Column FX Menu (Preserves row `:1` == "LP Filter")
// ============================================================================

fn build_fx_menu_items(available: &[String], has_existing: bool) -> Vec<MenuItem<FxMenuChoice>> {
    let source: Vec<String> = if available.is_empty() {
        DEFAULT_EFFECTS.iter().map(|&s| s.to_owned()).collect()
    } else {
        available.to_vec()
    };

    let mut eq_filter = Vec::new();
    let mut dynamics = Vec::new();
    let mut drive = Vec::new();
    let mut space_mod = Vec::new();

    for fx in source {
        match classify_effect(&fx) {
            EffectFamily::FilterEq => eq_filter.push(fx),
            EffectFamily::Dynamics => dynamics.push(fx),
            EffectFamily::Waveshaper => drive.push(fx),
            EffectFamily::Reverb
            | EffectFamily::Delay
            | EffectFamily::StereoImager
            | EffectFamily::Modulation => space_mod.push(fx),
        }
    }

    let mut rows: Vec<MenuItem<FxMenuChoice>> = Vec::new();
    for (title, group_items) in [
        ("EQ & Filters", eq_filter),
        ("Dynamics", dynamics),
        ("Drive & Amp", drive),
        ("Space & Mod", space_mod),
    ] {
        if group_items.is_empty() {
            continue;
        }
        rows.push(heading(title));
        for fx in group_items {
            rows.push(item(fx.clone(), FxMenuChoice::Insert(fx)));
        }
    }

    if has_existing {
        rows.push(separator());
        rows.push(item("Remove Effect", FxMenuChoice::Clear));
    }
    rows
}

// ============================================================================
// 6. Pure Mathematical DSP Curve Evaluators (Unit-Tested)
// ============================================================================

fn classify_effect(kind: &str) -> EffectFamily {
    let k = kind.to_ascii_lowercase();
    if k.contains("eq")
        || k.contains("filter")
        || k.contains("formant")
        || k.contains("ladder")
        || k.contains("svf")
        || k.contains("wah")
        || k.contains("cabinet")
        || k.contains("spectral")
    {
        EffectFamily::FilterEq
    } else if k.contains("comp")
        || k.contains("limit")
        || k.contains("gate")
        || k.contains("transient")
        || k.contains("maxim")
        || k.contains("strip")
    {
        EffectFamily::Dynamics
    } else if k.contains("drive")
        || k.contains("sat")
        || k.contains("tape")
        || k.contains("dist")
        || k.contains("bite")
        || k.contains("clip")
        || k.contains("shaper")
        || k.contains("tube")
        || k.contains("amp")
        || k.contains("fuzz")
        || k.contains("preamp")
        || k.contains("chainsaw")
        || k.contains("lo-fi")
        || k.contains("crush")
        || k.contains("ring")
    {
        EffectFamily::Waveshaper
    } else if k.contains("reverb") || k.contains("convol") {
        EffectFamily::Reverb
    } else if k.contains("delay") || k.contains("grain") {
        EffectFamily::Delay
    } else if k.contains("stereo") || k.contains("imager") || k.contains("surround") {
        EffectFamily::StereoImager
    } else {
        EffectFamily::Modulation
    }
}

fn family_signal_glyph(family: EffectFamily) -> SignalGlyph {
    match family {
        EffectFamily::FilterEq => SignalGlyph::Spectrum,
        EffectFamily::Dynamics => SignalGlyph::Amp,
        EffectFamily::Waveshaper => SignalGlyph::Drive,
        EffectFamily::Reverb | EffectFamily::Delay => SignalGlyph::Sat,
        EffectFamily::StereoImager => SignalGlyph::Stereo,
        EffectFamily::Modulation => SignalGlyph::Wave,
    }
}

const fn family_badge(family: EffectFamily) -> &'static str {
    match family {
        EffectFamily::FilterEq => "Filter / EQ",
        EffectFamily::Dynamics => "Dynamics",
        EffectFamily::Waveshaper => "Drive",
        EffectFamily::Reverb => "Reverb",
        EffectFamily::Delay => "Delay",
        EffectFamily::StereoImager => "Stereo",
        EffectFamily::Modulation => "Modulation",
    }
}

fn find_param_norm(params: &[EditorParam], needles: &[&str]) -> Option<f64> {
    for &needle in needles {
        if let Some(p) = params
            .iter()
            .find(|p| p.name.to_ascii_lowercase().contains(needle))
        {
            return Some(f64::from(p.norm).clamp(0.0, 1.0));
        }
    }
    None
}

fn log_map(norm: f64, lo: f64, hi: f64) -> f64 {
    lo * (hi / lo).powf(norm.clamp(0.0, 1.0))
}

fn freq_to_x(hz: f64) -> f64 {
    (hz.clamp(20.0, 20_000.0) / 20.0).ln() / (20_000.0_f64 / 20.0).ln()
}

fn x_to_freq(x: f64) -> f64 {
    20.0 * (20_000.0_f64 / 20.0).powf(x.clamp(0.0, 1.0))
}

fn db_to_plot_y(db: f64, span_db: f64) -> f64 {
    (0.5 - db / (2.0 * span_db)).clamp(0.03, 0.97)
}

/// Peaking bell magnitude response in dB at frequency `f` (Hz).
fn bell_db(f: f64, f0: f64, gain_db: f64, q: f64) -> f64 {
    if gain_db.abs() < 1e-4 {
        return 0.0;
    }
    let r = (f / f0.max(10.0)).max(1e-6);
    let a = 10.0_f64.powf(gain_db / 40.0);
    let u = (r - 1.0 / r) * q.max(0.2);
    let mag_sq = (u * u + a * a) / (u * u + 1.0 / (a * a));
    10.0 * mag_sq.max(1e-9).log10()
}

/// Evaluates real log-frequency magnitude response (`20 Hz - 20 kHz`, `±18 dB`) for filters, EQs,
/// and formant processors from live `EditorParam`s.
fn compute_filter_eq_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> Vec<(f64, f64)> {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let is_eq = k.contains("eq");
    let is_formant = k.contains("formant") || k.contains("wah");

    let mut pts = Vec::with_capacity(n);
    if is_eq {
        struct EqBandDef {
            freq_keys: &'static [&'static str],
            gain_keys: &'static [&'static str],
            q_keys: &'static [&'static str],
            default_hz: f64,
        }
        const BAND_DEFS: [EqBandDef; 4] = [
            EqBandDef {
                freq_keys: &["low freq", "b1 freq"],
                gain_keys: &["low gain", "b1 gain"],
                q_keys: &["low q"],
                default_hz: 100.0,
            },
            EqBandDef {
                freq_keys: &["lomid freq", "b2 freq"],
                gain_keys: &["lomid gain", "b2 gain"],
                q_keys: &["lomid q"],
                default_hz: 450.0,
            },
            EqBandDef {
                freq_keys: &["himid freq", "b3 freq"],
                gain_keys: &["himid gain", "b3 gain"],
                q_keys: &["himid q"],
                default_hz: 2_200.0,
            },
            EqBandDef {
                freq_keys: &["high freq", "b4 freq"],
                gain_keys: &["high gain", "b4 gain"],
                q_keys: &["high q"],
                default_hz: 8_500.0,
            },
        ];
        let bands: Vec<(f64, f64, f64)> = BAND_DEFS
            .iter()
            .map(|def| {
                let f0 = find_param_norm(params, def.freq_keys)
                    .map_or(def.default_hz, |v| log_map(v, 20.0, 20_000.0));
                let g = find_param_norm(params, def.gain_keys).map_or(0.0, |v| (v - 0.5) * 48.0);
                let q = find_param_norm(params, def.q_keys).map_or(1.2, |v| log_map(v, 0.3, 12.0));
                (f0, g, q)
            })
            .collect();
        let hp_hz = find_param_norm(params, &["hp freq"])
            .filter(|&v| v > 0.01)
            .map(|v| log_map(v, 20.0, 2_000.0));
        let lp_hz = find_param_norm(params, &["lp freq"])
            .filter(|&v| v < 0.99)
            .map(|v| log_map(v, 1_000.0, 20_000.0));

        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let f = x_to_freq(x);
            let mut db = 0.0;
            for &(f0, g, q) in &bands {
                db += bell_db(f, f0, g, q);
            }
            if let Some(hp) = hp_hz {
                db -= 10.0 * (1.0 + (hp / f).powi(4)).log10();
            }
            if let Some(lp) = lp_hz {
                db -= 10.0 * (1.0 + (f / lp).powi(4)).log10();
            }
            pts.push((x, db_to_plot_y(db, 18.0)));
        }
        return pts;
    }

    if is_formant {
        let talk = find_param_norm(params, &["talk", "cutoff", "freq"]).unwrap_or(0.5);
        let sharp = find_param_norm(params, &["sharp", "res", "q"]).unwrap_or(0.5);
        let size = find_param_norm(params, &["size"]).unwrap_or(0.5);
        let scale = 0.65 + 0.7 * size;
        let f1 = (280.0 + 520.0 * (talk * PI).sin()) * scale;
        let f2 = (850.0 + 1_450.0 * talk) * scale;
        let f3 = (2_200.0 + 900.0 * (1.0 - talk)) * scale;
        let q = 2.0 + 7.5 * sharp;
        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let f = x_to_freq(x);
            let db = bell_db(f, f1, 11.0, q)
                + bell_db(f, f2, 9.5, q * 1.1)
                + bell_db(f, f3, 6.5, q * 1.2)
                - 4.0;
            pts.push((x, db_to_plot_y(db, 18.0)));
        }
        return pts;
    }

    // Resonant LP / HP / BP / Ladder / SVF / Cascade filter
    let cutoff = find_param_norm(params, &["cutoff", "freq", "tone"])
        .map_or(2_400.0, |v| log_map(v, 20.0, 20_000.0));
    let q = find_param_norm(params, &["res", "q"]).map_or(0.85, |v| log_map(v, 0.5, 14.0));
    let gain_db = find_param_norm(params, &["gain"]).map_or(0.0, |v| (v - 0.5) * 24.0);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(1.0);
    let is_hp = k.contains("hp") || k.contains("high");
    let is_bp = k.contains("bp") || k.contains("band");
    let steep = k.contains("ladder") || k.contains("cascade") || k.contains("4p");

    let d = 1.0 / q.max(0.35);
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let f = x_to_freq(x);
        let r = f / cutoff.max(20.0);
        let denom = ((1.0 - r * r).powi(2) + (r * d).powi(2)).sqrt().max(1e-6);
        let mut mag = if is_hp {
            (r * r) / denom
        } else if is_bp {
            (r * d) / denom
        } else {
            1.0 / denom
        };
        if steep {
            mag *= 1.0 / (1.0 + r.powi(4)).sqrt();
        }
        let blended = (1.0 - mix) + mix * mag;
        let db = 20.0 * blended.max(1e-3).log10() + gain_db * 0.25;
        pts.push((x, db_to_plot_y(db, 18.0)));
    }
    pts
}

struct DynamicsCurveData {
    transfer: Vec<(f64, f64)>,
    reference: Vec<(f64, f64)>,
    reduction: Vec<(f64, f64)>,
    gr_preview: f32,
}

/// Evaluates real soft-knee compressor, brickwall limiter, gate, or transient shaper curve.
fn compute_dynamics_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> DynamicsCurveData {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let mut transfer = Vec::with_capacity(n);
    let mut reference = Vec::with_capacity(n);
    let mut reduction = Vec::with_capacity(n);

    if k.contains("transient") {
        let atk = find_param_norm(params, &["attack"]).map_or(0.0, |v| (v - 0.5) * 2.0);
        let sus = find_param_norm(params, &["sustain"]).map_or(0.0, |v| (v - 0.5) * 2.0);
        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let base = if x < 0.08 {
                (x / 0.08) * 0.78
            } else {
                0.78 * (-3.8 * (x - 0.08)).exp()
            };
            let atk_env = (-((x - 0.08) / 0.06).powi(2)).exp();
            let sus_env = if x > 0.14 {
                ((x - 0.14) / 0.2).min(1.0)
            } else {
                0.0
            };
            let shaped =
                (base * (1.0 + 0.48 * atk * atk_env + 0.45 * sus * sus_env)).clamp(0.0, 0.96);
            reference.push((x, (0.94 - base * 0.88).clamp(0.04, 0.96)));
            transfer.push((x, (0.94 - shaped * 0.88).clamp(0.04, 0.96)));
            reduction.push((x, 0.94));
        }
        return DynamicsCurveData {
            transfer,
            reference,
            reduction,
            gr_preview: (atk.abs().max(sus.abs()) * 0.7) as f32,
        };
    }

    let is_limiter = k.contains("limit") || k.contains("maxim");
    let is_gate = k.contains("gate");

    let thresh_db = if is_limiter {
        find_param_norm(params, &["ceiling", "thresh"]).map_or(-6.0, |v| -24.0 + 24.0 * v)
    } else {
        find_param_norm(params, &["thresh"]).map_or(-18.0, |v| -60.0 + 60.0 * v)
    };
    let ratio = if is_limiter {
        100.0
    } else {
        find_param_norm(params, &["ratio"]).map_or(4.0, |v| log_map(v, 1.0, 20.0))
    };
    let knee_db = if is_limiter {
        2.0
    } else {
        find_param_norm(params, &["knee"]).map_or(6.0, |v| 24.0 * v)
    };
    let input_boost = if is_limiter {
        find_param_norm(params, &["input", "drive"]).map_or(6.0, |v| 24.0 * v)
    } else {
        0.0
    };
    let makeup_db = find_param_norm(params, &["makeup", "gain"])
        .map_or(0.0, |v| -12.0 + 36.0 * v)
        .clamp(-12.0, 18.0);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(1.0);

    let mut max_gr_db = 0.0_f64;
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let in_db = -60.0 + 60.0 * x;
        let driven_db = (in_db + input_boost).min(12.0);
        let out_wet = if is_gate {
            if in_db >= thresh_db {
                in_db
            } else {
                let below = thresh_db - in_db;
                (thresh_db - below * ratio.min(12.0)).max(-60.0)
            }
        } else {
            let diff = driven_db - thresh_db;
            if knee_db > 0.01 && 2.0 * diff.abs() <= knee_db {
                let d = diff + knee_db * 0.5;
                driven_db + ((1.0 / ratio) - 1.0) * d * d / (2.0 * knee_db)
            } else if diff > 0.0 {
                thresh_db + diff / ratio
            } else {
                driven_db
            }
        };
        let out_db = (in_db + mix * (out_wet - in_db) + makeup_db * 0.35).clamp(-60.0, 0.0);
        let gr = (driven_db.min(0.0) - out_wet).max(0.0);
        max_gr_db = max_gr_db.max(gr);

        let ref_y = (1.0 - x).clamp(0.03, 0.97);
        let out_y = (1.0 - (out_db + 60.0) / 60.0).clamp(0.03, 0.97);
        let gr_y = (0.5 + (gr / 30.0) * 0.45).clamp(0.5, 0.95);

        reference.push((x, ref_y));
        transfer.push((x, out_y));
        reduction.push((x, gr_y));
    }

    DynamicsCurveData {
        transfer,
        reference,
        reduction,
        gr_preview: (max_gr_db / 24.0).clamp(0.0, 1.0) as f32,
    }
}

struct WaveshaperData {
    transfer: Vec<(f64, f64)>,
    reference: Vec<(f64, f64)>,
    harmonics: [f32; 6],
}

/// Evaluates real nonlinear waveshaper transfer function (`-1..+1`) + exact DFT harmonic energy.
fn compute_waveshaper_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> WaveshaperData {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let drive_norm = find_param_norm(
        params,
        &["drive", "gain", "sustain", "sat", "amount", "bits"],
    )
    .unwrap_or(0.55);
    let asym = find_param_norm(params, &["asym", "bias"]).map_or(0.0, |v| (v - 0.5) * 0.9);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(1.0);
    let is_lofi = k.contains("lo-fi") || k.contains("crush");
    let is_clip = k.contains("clip") || k.contains("fuzz") || k.contains("bite");

    let eval_shaper = |x: f64| -> f64 {
        let wet = if is_lofi {
            let steps = (2.0 + 10.0 * (1.0 - drive_norm)).round().max(2.0);
            (x * steps).round() / steps
        } else if is_clip {
            let g = 1.0 + 11.0 * drive_norm;
            let s = g * (x + asym * x * x);
            (s / (1.0 + s.abs().powf(2.5)).powf(1.0 / 2.5)).clamp(-1.0, 1.0)
        } else {
            let g = 1.0 + 7.5 * drive_norm;
            let norm_denom = g.tanh().max(1e-4);
            ((g * (x + asym * x * x)).tanh() - (g * asym * 0.0).tanh()) / norm_denom
        };
        ((1.0 - mix) * x + mix * wet).clamp(-1.0, 1.0)
    };

    let mut transfer = Vec::with_capacity(n);
    let mut reference = Vec::with_capacity(n);
    for i in 0..n {
        let u = i as f64 / (n - 1) as f64;
        let x = u * 2.0 - 1.0;
        let y = eval_shaper(x);
        reference.push((u, (0.5 - 0.44 * x).clamp(0.04, 0.96)));
        transfer.push((u, (0.5 - 0.44 * y).clamp(0.04, 0.96)));
    }

    // Exact 6-harmonic DFT of f(sin(theta)) over 64 phases
    let mut harmonics = [0.0_f32; 6];
    let dft_n = 64;
    let mut h1 = 1e-6_f64;
    for (idx, slot) in harmonics.iter_mut().enumerate() {
        let h = (idx + 1) as f64;
        let (mut re, mut im) = (0.0, 0.0);
        for s in 0..dft_n {
            let theta = TAU * (s as f64) / (dft_n as f64);
            let y = eval_shaper(theta.sin());
            re += y * (h * theta).cos();
            im += y * (h * theta).sin();
        }
        let mag = (re * re + im * im).sqrt() / (dft_n as f64);
        if idx == 0 {
            h1 = mag.max(1e-4);
            *slot = 0.88;
        } else {
            *slot = ((mag / h1).powf(0.45) * 0.95).clamp(0.04, 0.95) as f32;
        }
    }

    WaveshaperData {
        transfer,
        reference,
        harmonics,
    }
}

struct ReverbDecayData {
    lf_decay: Vec<(f64, f64)>,
    hf_decay: Vec<(f64, f64)>,
    tick_25: String,
    tick_50: String,
    tick_100: String,
}

fn compute_reverb_decay(params: &[EditorParam], n_pts: usize) -> ReverbDecayData {
    let n = n_pts.max(8);
    let decay_s =
        find_param_norm(params, &["decay", "time", "size"]).map_or(2.2, |v| log_map(v, 0.15, 12.0));
    let predelay_ms = find_param_norm(params, &["pre"]).map_or(18.0, |v| 250.0 * v);
    let damping = find_param_norm(params, &["damp"]).unwrap_or(0.45);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(0.45);

    let total_s = (decay_s + predelay_ms / 1000.0).max(0.25);
    let pre_frac = ((predelay_ms / 1000.0) / total_s).clamp(0.0, 0.35);

    let mut lf_decay = Vec::with_capacity(n);
    let mut hf_decay = Vec::with_capacity(n);
    let hf_tau = (decay_s * (1.0 - 0.72 * damping)).max(0.05);

    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let t_s = x * total_s;
        let (lf, hf) = if x < pre_frac {
            let er = if i == 0 { 0.85 } else { 0.08 * mix };
            (er, er * 0.9)
        } else {
            let dt = (t_s - predelay_ms / 1000.0).max(0.0);
            let scale = 0.35 + 0.62 * mix;
            let a_lf = scale * (-2.6 * dt / decay_s).exp();
            let a_hf = scale * (-2.6 * dt / hf_tau).exp();
            (a_lf, a_hf)
        };
        lf_decay.push((x, (0.94 - 0.86 * lf).clamp(0.05, 0.95)));
        hf_decay.push((x, (0.94 - 0.86 * hf).clamp(0.05, 0.95)));
    }

    let fmt_s = |s: f64| {
        if s < 1.0 {
            format!("{:.0} ms", s * 1000.0)
        } else {
            format!("{s:.1} s")
        }
    };
    ReverbDecayData {
        lf_decay,
        hf_decay,
        tick_25: fmt_s(total_s * 0.25),
        tick_50: fmt_s(total_s * 0.5),
        tick_100: fmt_s(total_s),
    }
}

struct DelayTapsData {
    taps: Vec<(f32, bool)>,
    envelope: Vec<(f32, f32)>,
    tick_a: String,
    tick_b: String,
    tick_c: String,
}

fn compute_delay_taps(kind: &str, params: &[EditorParam]) -> DelayTapsData {
    let k = kind.to_ascii_lowercase();
    let is_dual = k.contains("dual");
    let time_ms =
        find_param_norm(params, &["time l", "time"]).map_or(280.0, |v| log_map(v, 10.0, 1500.0));
    let fb_l = find_param_norm(params, &["fb l", "feedback"]).map_or(0.45, |v| v * 0.92);
    let fb_r = find_param_norm(params, &["fb r", "cross"]).map_or(fb_l * 0.88, |v| v * 0.92);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(0.4);

    let tap_count = 12usize;
    let mut taps = Vec::with_capacity(tap_count);
    let mut envelope = Vec::with_capacity(tap_count);
    for i in 0..tap_count {
        let is_right = is_dual && i % 2 == 1;
        let lvl = if i == 0 {
            0.92
        } else {
            let fb = if is_right { fb_r } else { fb_l };
            let exp_i = if is_dual { i.div_ceil(2) } else { i };
            ((0.35 + 0.65 * mix) * fb.powi(exp_i as i32)).clamp(0.03, 0.92)
        };
        taps.push((lvl as f32, is_right));
        envelope.push((
            i as f32 / (tap_count - 1) as f32,
            (0.95 - lvl * 0.88).clamp(0.05, 0.95) as f32,
        ));
    }

    let fmt_ms = |ms: f64| {
        if ms >= 1000.0 {
            format!("{:.2} s", ms / 1000.0)
        } else {
            format!("{ms:.0} ms")
        }
    };
    DelayTapsData {
        taps,
        envelope,
        tick_a: fmt_ms(time_ms),
        tick_b: fmt_ms(time_ms * 3.0),
        tick_c: fmt_ms(time_ms * 6.0),
    }
}

struct StereoImagerData {
    field_lobe: Vec<(f64, f64)>,
    field_axis: Vec<(f64, f64)>,
    width_curve: Vec<(f64, f64)>,
    balance: f32,
}

/// Evaluates KODA Stereo Imager dual-graph model: M/S stereo lobe + mono-bass width response.
fn compute_stereo_imager(params: &[EditorParam], n_pts: usize) -> StereoImagerData {
    let n = n_pts.max(8);
    let width = find_param_norm(params, &["width", "stereo", "spread"]).unwrap_or(0.5) * 2.0;
    let balance = find_param_norm(params, &["pan", "bal", "rotate"]).map_or(0.0, |v| v * 2.0 - 1.0);
    let mono_hz =
        find_param_norm(params, &["mono", "low", "freq"]).map_or(80.0, |v| log_map(v, 20.0, 600.0));

    // Left: stereo field lobe anchored at bottom center (0.5, 0.92), fanning out by width & rotate
    let spread_rad = (0.12 + 0.58 * width.clamp(0.0, 2.0)).min(1.25);
    let rot_rad = balance * 0.45;
    let r = 0.72;
    let left_a = rot_rad - spread_rad;
    let right_a = rot_rad + spread_rad;
    let tip_l = (
        (0.5 + r * left_a.sin()).clamp(0.06, 0.94),
        (0.92 - r * left_a.cos()).clamp(0.08, 0.92),
    );
    let tip_r = (
        (0.5 + r * right_a.sin()).clamp(0.06, 0.94),
        (0.92 - r * right_a.cos()).clamp(0.08, 0.92),
    );
    let tip_mid = (
        (0.5 + r * 0.85 * rot_rad.sin()).clamp(0.06, 0.94),
        (0.92 - r * 0.85 * rot_rad.cos()).clamp(0.08, 0.92),
    );
    let field_lobe = vec![(0.5, 0.92), tip_l, tip_mid, tip_r, (0.5, 0.92)];
    let field_axis = vec![(0.5, 0.92), tip_mid];

    // Right: stereo width (0..200%) vs frequency (20 Hz..20 kHz) with mono-bass crossover slope
    let mut width_curve = Vec::with_capacity(n);
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let f = x_to_freq(x);
        let ratio_sq = (f / mono_hz.max(20.0)).powi(2);
        let w_at_f = width * (ratio_sq / (1.0 + ratio_sq));
        // 0% at y=0.95, 100% at y=0.50, 200% at y=0.05
        let y = (0.95 - (w_at_f / 2.0) * 0.90).clamp(0.05, 0.95);
        width_curve.push((x, y));
    }

    StereoImagerData {
        field_lobe,
        field_axis,
        width_curve,
        balance: balance as f32,
    }
}

struct ModCurveData {
    primary: Vec<(f64, f64)>,
    secondary: Vec<(f64, f64)>,
    x0: String,
    x50: String,
    x100: String,
}

fn compute_modulation_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> ModCurveData {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let rate_norm = find_param_norm(params, &["rate", "speed"]).unwrap_or(0.35);
    let depth = find_param_norm(params, &["depth", "spread", "mix"]).unwrap_or(0.55);
    let feedback = find_param_norm(params, &["feedback", "res"]).unwrap_or(0.4);

    let mut primary = Vec::with_capacity(n);
    let mut secondary = Vec::with_capacity(n);

    if k.contains("phaser") || k.contains("flanger") || k.contains("comb") {
        let center = find_param_norm(params, &["center", "freq"]).unwrap_or(0.5);
        let notches = if k.contains("flanger") || k.contains("comb") {
            6.0 + 6.0 * center
        } else {
            2.5 + 3.5 * center
        };
        let phase_shift = rate_norm * PI;
        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let comb1 = (x * notches * TAU + phase_shift).cos();
            let comb2 = (x * notches * TAU + phase_shift + 0.9).cos();
            let mag1 = 0.5 - 0.36 * depth * (0.4 + 0.6 * feedback) * comb1;
            let mag2 = 0.5 - 0.24 * depth * comb2;
            primary.push((x, mag1.clamp(0.06, 0.94)));
            secondary.push((x, mag2.clamp(0.06, 0.94)));
        }
        return ModCurveData {
            primary,
            secondary,
            x0: "20 Hz".into(),
            x50: "1 kHz".into(),
            x100: "20 kHz".into(),
        };
    }

    // Chorus / Vibrato / Tremolo / Rotary / Detune / Gater: LFO waveform modulation contour
    let cycles = 1.0 + 4.0 * rate_norm;
    let is_gater = k.contains("gater");
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let p = x * cycles * TAU;
        let w1 = if is_gater {
            if p.sin() >= 0.0 { 1.0 } else { -1.0 }
        } else {
            p.sin()
        };
        let w2 = (p + 1.25).sin();
        primary.push((x, (0.5 - 0.40 * depth * w1).clamp(0.06, 0.94)));
        secondary.push((x, (0.5 - 0.28 * depth * w2).clamp(0.06, 0.94)));
    }
    let hz = log_map(rate_norm, 0.05, 12.0);
    ModCurveData {
        primary,
        secondary,
        x0: "0°".into(),
        x50: format!("{hz:.2} Hz"),
        x100: "360°".into(),
    }
}

// ============================================================================
// 7. Small Visual Helpers (100% Tokenized)
// ============================================================================

fn bus_series_color(t: &Tokens, bus_index: usize) -> Color {
    t.color.series(u8::try_from(bus_index % 16).unwrap_or(0))
}

fn contrasting_tone(t: &Tokens, bg: Color) -> Tone {
    let dark = contrast_ratio(bg, t.tone(Tone::Canvas));
    let light = contrast_ratio(bg, t.tone(Tone::Ink));
    if dark >= light {
        Tone::Canvas
    } else {
        Tone::Ink
    }
}

fn short_name(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

// ============================================================================
// 8. Unit Tests: Mathematical DSP Curves & Live KODA UI Interaction Contracts
// ============================================================================

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::app::{self, App, Part, PartTab};
    use kontra_protocol::edit::EditorPillar;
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
    fn filter_eq_curve_responds_to_cutoff_and_eq_boost() {
        // Lowpass filter at low cutoff attenuates high frequencies much more than low frequencies.
        let lp_low = compute_filter_eq_curve(
            "LP Filter",
            &[
                make_param(0, "Cutoff", 0.25),
                make_param(1, "Resonance", 0.2),
            ],
            64,
        );
        let lp_hi = compute_filter_eq_curve(
            "LP Filter",
            &[
                make_param(0, "Cutoff", 0.85),
                make_param(1, "Resonance", 0.2),
            ],
            64,
        );
        // Smaller y is higher dB (0.0 = +18 dB, 1.0 = -18 dB).
        assert!(
            lp_low[63].1 > lp_low[0].1 + 0.25,
            "LP filter must attenuate highs relative to lows: low={:?} high={:?}",
            lp_low[0],
            lp_low[63]
        );
        assert!(
            lp_low[48].1 > lp_hi[48].1 + 0.15,
            "raising cutoff must lift high-frequency response"
        );

        // Parametric EQ boost on Low Gain lifts low-end y toward 0.0 (higher dB).
        let eq_flat = compute_filter_eq_curve(
            "Solid EQ",
            &[
                make_param(0, "Low Freq", 0.25),
                make_param(1, "Low Gain", 0.5),
            ],
            64,
        );
        let eq_boost = compute_filter_eq_curve(
            "Solid EQ",
            &[
                make_param(0, "Low Freq", 0.25),
                make_param(1, "Low Gain", 0.85),
            ],
            64,
        );
        assert!(
            eq_boost[16].1 < eq_flat[16].1 - 0.15,
            "EQ boost must lift response curve above 0 dB"
        );
    }

    #[test]
    fn dynamics_curve_shows_compression_below_unity_above_threshold() {
        let comp = compute_dynamics_curve(
            "Compressor",
            &[
                make_param(0, "Threshold", 0.5),
                make_param(1, "Ratio", 0.8),
                make_param(4, "Knee", 0.2),
            ],
            64,
        );
        // At 0 dB input (last sample), compressed output y must be lower (larger y) than unity ref.
        assert!(
            comp.transfer[63].1 > comp.reference[63].1 + 0.15,
            "compressor must attenuate peaks above threshold"
        );
        assert!(comp.gr_preview > 0.2, "GR preview must reflect compression");
    }

    #[test]
    fn waveshaper_curve_is_nonlinear_and_generates_harmonics() {
        let low_drive = compute_waveshaper_curve(
            "Tape Saturator",
            &[
                make_param(0, "Drive", 0.05),
                make_param(1, "Asymmetry", 0.5),
            ],
            64,
        );
        let high_drive = compute_waveshaper_curve(
            "Tape Saturator",
            &[
                make_param(0, "Drive", 0.9),
                make_param(1, "Asymmetry", 0.75),
            ],
            64,
        );
        assert!(
            high_drive.harmonics[1] > low_drive.harmonics[1] + 0.05
                || high_drive.harmonics[2] > low_drive.harmonics[2] + 0.05,
            "higher drive/asymmetry must increase harmonic overtone energy"
        );
    }

    #[test]
    fn reverb_delay_and_stereo_imager_respond_to_live_params() {
        let rev_damped = compute_reverb_decay(
            &[make_param(0, "Decay", 0.6), make_param(3, "Damping", 0.9)],
            64,
        );
        // High frequencies decay faster than low frequencies when damped (larger y = quieter).
        assert!(
            rev_damped.hf_decay[32].1 > rev_damped.lf_decay[32].1 + 0.05,
            "HF curve must decay faster than LF curve under damping"
        );

        let dly = compute_delay_taps(
            "Dual Delay",
            &[make_param(0, "Time L", 0.5), make_param(2, "FB L", 0.7)],
        );
        assert_eq!(dly.taps.len(), 12);
        assert!(dly.taps[0].0 > dly.taps[11].0);

        let wide = compute_stereo_imager(
            &[make_param(0, "Width", 0.9), make_param(1, "Mono", 0.3)],
            64,
        );
        // Mono bass at 20 Hz must be narrower (larger y) than full width at 10 kHz (smaller y).
        assert!(
            wide.width_curve[0].1 > wide.width_curve[60].1 + 0.25,
            "mono bass crossover must narrow lows relative to highs"
        );
    }

    #[test]
    fn koda_routing_view_wires_bus_crud_bypass_all_and_signal_routing() {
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
                active_voices: 2,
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

        let mut bench = Bench::new((1280.0, 860.0));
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
        let wide_pix = bench.render(1.0);
        assert!(wide_pix.width() > 0 && wide_pix.height() > 0);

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

        // Signal target Bus badge cycles group 0 -> bus 1 via SetGroupSource
        let acts = click_id(&mut bench, &mut app, "ed-0-fxc-sig-0-bus");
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

        // Right Inspector Bypass All emits SetEffectBypass for both populated slots on Bus 0
        let acts = click_id(&mut bench, &mut app, "ed-0-fxc-insp-bypass-all");
        let bypassed_slots: Vec<u8> = acts
            .iter()
            .filter_map(|a| match a {
                Action::Edit {
                    part: 0,
                    op:
                        EditOp::SetEffectBypass {
                            slot,
                            bypassed: true,
                            ..
                        },
                    ..
                } => Some(*slot),
                _ => None,
            })
            .collect();
        assert_eq!(bypassed_slots, vec![0, 1]);

        // Select Bus 1 in the bus routing strip -> Remove Bus button appears and emits RemoveBus(1)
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
