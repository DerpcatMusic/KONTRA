//! Sound shares the current group, modulation bank and mixer channel across
//! the source editor and the signal graph. Only the central view scrolls.

use std::collections::BTreeSet;
use std::sync::Arc;

use kontra_design::ui::{
    self, EffectKind, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone,
};
use kontra_design::{CONTROL, Icon, SPACE, TIGHT, activated};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorEnvelope, EditorGroup, EditorPillar, EditorRack,
    EditorSelection, EditorSnapshot,
};
use morf::geometry::{Point, Rect as GeomRect};
use morf::prelude::*;
use morf_kit::container::{group, strip, strip_nowrap};
use morf_kit::{Face, ScalarValue, Taper, Tokens, Tone, Type, Value, dot, label};
use morf_kit_controls::{SignalGlyph, signal_glyph};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, PointSpec, SegmentMode};
use morf_kit_data::{ResponsePlotCanvas, curve_filled, guide_line, response_plot_canvas};

use super::super::Action;
use super::super::mixer::strip::{PanSlot, SmSlot, StripSpec, output_label, render_channel_strip};
use super::bus_rows;
use super::mod_link::{self, LinkCx};
use super::mod_reach;
use super::widgets::{
    WorkbenchTab, WorkbenchUiState, bus_color, drag_tx_id, emit_edit, hash_val, is_spoken,
    leading_number, mod_ring_for_target, resolve_group, shown_scale, strongest_mod_route,
    target_groups,
};

/// Maximum group FX slots before `+ Add effect` disables cleanly.
const MAX_GROUP_FX_SLOTS: u8 = 8;
/// Floor in dB for Sustain level readout / drag.
const SUSTAIN_FLOOR_DB: f64 = -60.0;
/// Opacity of a disabled `+` trigger when all 8 slots are occupied.
const DISABLED_OPACITY: f32 = 0.42;

// Keep the focused curve, sources and route controls usable beside the channel grid.
const BANK_MIN_WIDTH: f32 = CONTROL * 22.5;
mod bank;
use bank::modulators_band;

const DEFAULT_SETUP_EFFECTS: &[EffectKind<'static>] = &[
    EffectKind {
        name: "LP Filter",
        family: "Filter",
    },
    EffectKind {
        name: "HP Filter",
        family: "Filter",
    },
    EffectKind {
        name: "BP Filter",
        family: "Filter",
    },
    EffectKind {
        name: "Formant",
        family: "Filter",
    },
    #[cfg(feature = "compat")]
    EffectKind {
        name: "Solid EQ",
        family: "EQ",
    },
    EffectKind {
        name: "Console EQ",
        family: "EQ",
    },
    EffectKind {
        name: "Compressor",
        family: "Dynamics",
    },
    EffectKind {
        name: "Multiband Comp",
        family: "Dynamics",
    },
    EffectKind {
        name: "Limiter",
        family: "Dynamics",
    },
    EffectKind {
        name: "Transient",
        family: "Dynamics",
    },
    EffectKind {
        name: "Gate",
        family: "Dynamics",
    },
    EffectKind {
        name: "Tape Saturator",
        family: "Saturation",
    },
    EffectKind {
        name: "Tube Amp",
        family: "Saturation",
    },
    EffectKind {
        name: "Overdrive",
        family: "Saturation",
    },
    EffectKind {
        name: "Clipper",
        family: "Saturation",
    },
    EffectKind {
        name: "Lo-Fi",
        family: "Saturation",
    },
    EffectKind {
        name: "Chorus",
        family: "Modulation",
    },
    EffectKind {
        name: "Phaser",
        family: "Modulation",
    },
    EffectKind {
        name: "Flanger",
        family: "Modulation",
    },
    EffectKind {
        name: "Tremolo",
        family: "Modulation",
    },
    EffectKind {
        name: "Delay",
        family: "Space",
    },
    EffectKind {
        name: "Convolution Reverb",
        family: "Space",
    },
    EffectKind {
        name: "Gain",
        family: "Utility",
    },
    EffectKind {
        name: "Stereo Modeler",
        family: "Utility",
    },
];

/// Local view toggles for Sound kept in `ui.local`.
#[derive(Default)]
struct SetupLocalState {
    /// Anchor ID for the currently open `ui::effect_picker` (`+ Add` or a module's `Replace`).
    picker_anchor: String,
}

/// Geist Mono glyph for signal arrows (`→` is only bundled in Geist Mono).
fn mono(t: &Tokens, s: &str) -> El {
    label(t, s)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .shrink(0)
}

fn effect_catalog(snap: &EditorSnapshot) -> Vec<EffectKind<'_>> {
    if !snap.available_effects.is_empty() {
        return snap
            .available_effects
            .iter()
            .map(|name| EffectKind {
                name: name.as_str(),
                family: super::fx_visual::effect_family(name),
            })
            .collect();
    }
    DEFAULT_SETUP_EFFECTS.to_vec()
}

fn sustain_to_db(linear: f64) -> f64 {
    if linear <= 1e-3 {
        SUSTAIN_FLOOR_DB
    } else {
        (20.0 * linear.log10()).clamp(SUSTAIN_FLOOR_DB, 0.0)
    }
}

fn db_to_sustain(db: f64) -> f64 {
    if db <= SUSTAIN_FLOOR_DB + 0.05 {
        0.0
    } else {
        10.0_f64.powf(db.clamp(SUSTAIN_FLOOR_DB, 0.0) / 20.0)
    }
}

fn format_sustain_db(db: f64) -> String {
    if db <= SUSTAIN_FLOOR_DB + 0.05 {
        "-\u{221e} dB".to_owned()
    } else {
        format!("{db:.1} dB")
    }
}

fn is_level_param(name: &str, readout: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    readout.trim().ends_with("dB")
        && (lower.contains("vol")
            || lower.contains("level")
            || lower.contains("output")
            || lower.contains("thresh")
            || lower.contains("ceil")
            || lower.contains("input")
            || lower.contains("sustain"))
}

mod graph;

#[allow(clippy::too_many_arguments)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
    p: &super::Part,
    pane_h: f32,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    // A bus is selected: show its own controls, never a group's.
    let bus = match selection.scope {
        EditScope::Bus { bus, .. }
        | EditScope::Rack {
            rack: EditorRack::Bus(bus),
            ..
        } => Some(bus),
        _ => None,
    };
    let active_group = resolve_group(snap, selection, state)
        .and_then(|grp| snap.groups.iter().find(|g| g.index == grp));

    let mut bands = vec![path_line(
        ui,
        t,
        snap,
        part,
        part_u8,
        active_group,
        bus,
        selection,
        state,
    )];
    if state.setup_master_open {
        bands.push(master_bars(ui, t, snap, part, out));
    }
    if let Some(bus) = bus {
        bands.push(bus_rows::view(
            ui, t, snap, part, bus, selection, state, out, p,
        ));
        return super::scroll_pane(
            t,
            part,
            ui::region(t, Plane::Stage, group(t, bands).pad(SPACE)),
            pane_h,
        );
    }
    let Some(g) = active_group else {
        if snap.groups.is_empty() {
            bands.push(ui::section(
                t,
                "Sound",
                row([]),
                row![ui::text(
                    t,
                    "No groups in this instrument",
                    TextSize::Caption,
                    TextTone::Secondary,
                )]
                .pad(SPACE),
            ));
        } else {
            let mut choices: Vec<El> = Vec::with_capacity(snap.groups.len());
            for grp in &snap.groups {
                let pick = ui::press(
                    ui,
                    t,
                    format!("ed-{part}-sf-pick-grp-{}", grp.index),
                    None,
                    &grp.name,
                    PressTone::Quiet,
                );
                if pick.changed {
                    selection.scope = EditScope::Group {
                        part: part_u8,
                        group: grp.index,
                    };
                    selection.active_rack = EditorRack::Group(grp.index);
                    state.last_valid_group = Some(grp.index);
                    state.explicit_root = false;
                }
                choices.push(pick.el);
            }
            bands.push(ui::section(
                t,
                "Select a group to edit",
                row([]),
                strip(t, choices).pad(SPACE),
            ));
        }
        return super::scroll_pane(
            t,
            part,
            ui::region(t, Plane::Stage, group(t, bands).pad(SPACE)),
            pane_h,
        );
    };

    let targets = target_groups(snap, selection.edit_all_groups, g.index);
    let link_cx = LinkCx {
        part,
        group: g.index,
        groups: &targets,
        snap,
    };

    let local_id = format!("ed-{part}-sf-local-state");
    let mut local = std::mem::take(ui.local::<SetupLocalState>(local_id.as_str()));
    let mut overlays: Vec<El> = Vec::new();

    // The channel strip and modulation bank stay put while processing scrolls.
    let samples =
        sample_focus(ui, t, snap, part, selection, state, out).id(format!("ed-{part}-sf-samples"));
    let center = if state.setup_graph_open {
        let board = graph::view(ui, t, snap, part, selection, state, out, p.output);
        let amp = amp_envelope_block(ui, t, link_cx, g, state, out);
        group(t, [board.shrink(0), samples.shrink(0), amp.shrink(0)])
    } else {
        let source = source_and_amp_stage(ui, t, link_cx, g, state, out);
        let (effects, picker) = group_fx_stage(
            ui, t, link_cx, part_u8, g, selection, state, &mut local, out,
        );
        overlays.push(picker);
        let processors = strip_nowrap(t, [source.flex(1.25).min_w(0), effects.flex(1.).min_w(0)])
            .align(Align::Start);
        group(t, [samples.shrink(0), processors.shrink(0)])
    };
    bands.push(
        super::scroll_pane(t, part, center, pane_h)
            .flex(1.0)
            .min_h(0),
    );
    let maximized = *ui.local::<bool>(format!("ed-{part}-sf-max"));
    if !maximized {
        let bank = modulators_band(ui, t, link_cx, g, selection, state, out);
        let bank = bank
            .min_w(BANK_MIN_WIDTH)
            .shrink(0)
            .id(format!("ed-{part}-sf-bank"));
        let viewport = format!("ed-{part}-sf-bank-view");
        let width = ui
            .rect(&viewport)
            .map_or(BANK_MIN_WIDTH, |r| r.w.max(BANK_MIN_WIDTH));
        if ui
            .rect(format!("ed-{part}-sf-bank"))
            .is_none_or(|r| (r.w - width).abs() > 0.5)
        {
            ui.request_frame();
        }
        bands.push(
            row([bank.w(width)])
                .w(Len::Fill)
                .scroll_x()
                .shrink(0)
                .id(viewport),
        );
    }
    let before_rail = selection.pillar;
    let hidden = *ui.local::<bool>(format!("ed-{part}-sf-hidden"));
    let strip = if hidden || maximized {
        row([])
    } else {
        mixer_rail::view(
            ui,
            t,
            snap,
            part,
            part_u8,
            g,
            selection,
            &mut overlays,
            out,
            p,
            pane_h,
        )
    };
    if before_rail != selection.pillar && selection.pillar == EditorPillar::Processing {
        state.sub_tab = WorkbenchTab::MixInspector;
        state.last_pillar = selection.pillar;
        state.selected_fx_slot = Some(usize::from(selection.rack_fx_slot));
        ui.request_frame();
    }
    *ui.local::<SetupLocalState>(local_id.as_str()) = local;
    let workspace = group(t, bands).flex(1.0).min_w(0).h(Len::Fill);
    let body = strip_nowrap(t, [workspace, strip.shrink(0)])
        .align(Align::Stretch)
        .h(pane_h)
        .w(Len::Fill);
    stack([body].into_iter().chain(overlays))
        .w(Len::Fill)
        .h(pane_h)
        .id(format!("ed-{part}-sf-pane"))
}

/// Only a deliberate zone selection requests peaks. A group can have thousands
/// of velocity layers, and the first one need not be the sample being edited.
fn sample_focus(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    use super::mapping_wave::{short_sample_name, zone_wave};
    let Some(grp) = resolve_group(snap, selection, state) else {
        return row([]);
    };
    let count = snap
        .groups
        .iter()
        .find(|g| g.index == grp)
        .map_or(0, |g| g.zone_count);
    let current = match selection.scope {
        EditScope::Zone { group, zone, .. } if group == grp => snap
            .zones
            .iter()
            .find(|z| z.index == zone && z.group == grp),
        _ => None,
    };
    let open = current.map(|z| z.index);
    snap.peak_wants.show(open, open);
    let id = format!("ed-{part}-sf-sample");
    let map = ui::press(
        ui,
        t,
        format!("{id}-map"),
        None,
        "Edit map",
        PressTone::Quiet,
    );
    if map.changed {
        selection.pillar = EditorPillar::Components;
        state.sub_tab = WorkbenchTab::Map;
        state.last_pillar = selection.pillar;
    }
    let mut items = Vec::new();
    for (icon, forward) in [(Icon::Left, false), (Icon::Right, true)] {
        let action = if forward {
            "Next sample"
        } else {
            "Previous sample"
        };
        let button = ui::press(
            ui,
            t,
            format!("{id}-{}", if forward { "next" } else { "prev" }),
            Some(icon),
            action,
            PressTone::Quiet,
        );
        if button.changed {
            let mut zones = snap.zones.iter().filter(|z| z.group == grp);
            let target = if forward {
                zones
                    .clone()
                    .find(|z| open.is_none_or(|i| z.index > i))
                    .or_else(|| zones.next())
            } else {
                zones
                    .clone()
                    .rev()
                    .find(|z| open.is_none_or(|i| z.index < i))
                    .or_else(|| zones.next_back())
            };
            if let Some(z) = target {
                state.select_zone_plain(part as u8, grp, z.index, selection);
                ui.request_frame();
            }
        }
        items.push(button.el.tip(action));
    }
    let name = current.map_or_else(
        || {
            if count > 4 {
                format!("Samples  1–4 of {count}")
            } else {
                "Samples".into()
            }
        },
        |z| short_sample_name(&z.sample_name, z.index),
    );
    items.push(
        ui::text(t, name, TextSize::Caption, TextTone::Primary)
            .min_w(0)
            .flex(1.0),
    );
    if let Some(z) = current {
        items.push(mono(
            t,
            &format!(
                "{}–{}  vel {}–{}",
                kontra_design::note_name(z.key_lo),
                kontra_design::note_name(z.key_hi),
                z.vel_lo,
                z.vel_hi
            ),
        ));
    }
    items.push(map.el);
    let head = strip_nowrap(t, items).align(Align::Center).h(CONTROL);
    let Some(zone) = current else {
        // Enumerate only visible choices. Do not read a sample before it is selected.
        let mut list = Vec::new();
        for z in snap.zones.iter().filter(|z| z.group == grp).take(4) {
            let key = format!("{id}-zone-{}", z.index);
            if activated(ui, &key) {
                state.select_zone_plain(part as u8, grp, z.index, selection);
                ui.request_frame();
            }
            let name = short_sample_name(&z.sample_name, z.index);
            let range = format!(
                "{}–{}   vel {}–{}",
                kontra_design::note_name(z.key_lo),
                kontra_design::note_name(z.key_hi),
                z.vel_lo,
                z.vel_hi
            );
            let line = strip_nowrap(
                t,
                [
                    ui::text(t, &name, TextSize::Body, TextTone::Primary)
                        .flex(1.)
                        .min_w(0),
                    mono(t, &range),
                ],
            )
            .align(Align::Center)
            .pad((SPACE, 0.))
            .h(CONTROL);
            list.push(
                ui::region(t, Plane::Well, line)
                    .id(&key)
                    .cursor(Cursor::Pointer)
                    .tip(z.sample_name.clone())
                    .control(A11y::new(name, "button")),
            );
        }
        if list.is_empty() {
            return row([]);
        }
        return ui::region(
            t,
            Plane::Panel,
            ui::down(t, std::iter::once(head).chain(list)),
        );
    };
    let wave = if zone.peaks.is_empty() {
        ui::text(
            t,
            "No waveform available",
            TextSize::Caption,
            TextTone::Secondary,
        )
    } else {
        zone_wave(t, &id, zone, [0., 1.], 512, Tone::Accent)
    };
    let mix = super::mapping_wave::zone_mix(ui, t, part, zone, &[zone], out);
    let detail = strip_nowrap(
        t,
        [
            ui::region(t, Plane::Well, wave).flex(1.0).min_w(0),
            group(t, mix).w(CONTROL * 7.).shrink(0),
        ],
    )
    .align(Align::Stretch);
    ui::region(t, Plane::Panel, ui::down(t, [head, detail]))
}

#[allow(clippy::too_many_arguments)]
fn path_line(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    part_u8: u8,
    active_group: Option<&EditorGroup>,
    bus: Option<usize>,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
) -> El {
    let inst_name = if snap.library_name.is_empty() {
        "Instrument"
    } else {
        snap.library_name.as_str()
    };
    let inst = ui::press(
        ui,
        t,
        format!("ed-{part}-sf-bc-inst"),
        None,
        inst_name,
        PressTone::Quiet,
    );
    if inst.changed {
        selection.scope = EditScope::Part(part_u8);
        state.explicit_root = true;
    }
    let mut crumbs: Vec<El> = vec![inst.el];
    let here = |name: &str| {
        row![ui::text(t, name, TextSize::Body, TextTone::Primary)]
            .min_w(0)
            .pad((t.space.s, 0.0))
    };
    let named = |bus: usize| {
        let bus = snap.buses.iter().find(|b| b.index == bus);
        bus.map_or("Main", |b| b.name.as_str())
    };
    if let Some(bus) = bus {
        crumbs.extend([
            ui::text(t, "\u{203a}", TextSize::Caption, TextTone::Secondary),
            here(named(bus)),
        ]);
    } else if let Some(g) = active_group {
        let bus_r = ui::press(
            ui,
            t,
            format!("ed-{part}-sf-bc-bus"),
            None,
            named(g.bus),
            PressTone::Quiet,
        );
        if bus_r.changed {
            selection.scope = EditScope::Bus {
                part: part_u8,
                bus: g.bus,
            };
            selection.active_rack = EditorRack::Bus(g.bus);
        }
        crumbs.extend([
            ui::text(t, "\u{203a}", TextSize::Caption, TextTone::Secondary),
            here(&g.name),
            mono(t, "→"),
            bus_r.el,
        ]);
    }
    let master = ui::switch(
        ui,
        t,
        format!("ed-{part}-sf-inst-toggle"),
        SwitchKind::Plain,
        "Master",
        &mut state.setup_master_open,
        true,
    );
    let tools = if active_group.is_some() && bus.is_none() {
        let graph = ui::switch(
            ui,
            t,
            format!("ed-{part}-sf-graph"),
            SwitchKind::Plain,
            "Graph",
            &mut state.setup_graph_open,
            true,
        );
        let key = format!("ed-{part}-sf-hidden");
        let mut visible =
            !*ui.local::<bool>(&key) && !*ui.local::<bool>(format!("ed-{part}-sf-max"));
        let mixer = ui::switch(
            ui,
            t,
            format!("ed-{part}-sf-mixer"),
            SwitchKind::Plain,
            "Mixer",
            &mut visible,
            true,
        );
        if graph.changed || mixer.changed || master.changed {
            ui.request_frame();
        }
        if mixer.changed {
            *ui.local::<bool>(&key) = !visible;
        }
        let max_key = format!("ed-{part}-sf-max");
        let mut full = *ui.local::<bool>(&max_key) && !mixer.changed;
        let expand = ui::press(
            ui,
            t,
            format!("ed-{part}-sf-expand"),
            Some(if full { Icon::Down } else { Icon::Up }),
            if full {
                "Restore panels"
            } else {
                "Maximize editor"
            },
            PressTone::Quiet,
        );
        if expand.changed {
            full = !full;
            ui.request_frame();
        }
        *ui.local::<bool>(&max_key) = full;
        ui::across(
            t,
            [
                graph.el.tip("Show signal paths across groups"),
                mixer.el.tip("Show or hide the channel strips"),
                master.el,
                expand.el,
            ],
        )
    } else {
        master.el
    };
    ui::head(t, Plane::Panel, strip_nowrap(t, crumbs).min_w(0), tools)
}

fn master_bars(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    out: &mut Vec<Action>,
) -> El {
    let mut vol = f64::from(snap.instrument_volume_db);
    let mut pan = f64::from(snap.instrument_pan);
    let mut tune = f64::from(snap.instrument_tune_semitones);
    let prefix = format!("ed-{part}-sf-inst");

    let vol_r = ui::param(
        ui,
        t,
        ParamKind::Level,
        &mut ScalarValue::new(format!("{prefix}-vol"), &mut vol, -60.0..=12.0)
            .label("Volume")
            .default(0.0)
            .unit(" dB")
            .format(|v| format!("{v:+.1} dB"))
            .widest_text("-60.0 dB"),
        None,
    );

    let pan_r = ui::param(
        ui,
        t,
        ParamKind::Bar,
        &mut ui::pan_value(format!("{prefix}-pan"), &mut pan),
        None,
    );

    let tune_r = ui::param(
        ui,
        t,
        ParamKind::Box,
        &mut ui::tune_value(format!("{prefix}-tune"), &mut tune),
        None,
    );

    if vol_r.changed || pan_r.changed || tune_r.changed {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 1, 0, 0),
            EditOp::SetInstrumentMix {
                volume_db: vol as f32,
                pan: pan as f32,
                tune_semitones: tune as f32,
            },
        );
    }
    ui::section(
        t,
        "Instrument Master",
        row([]),
        ui::fields(t, CONTROL * 6.0, vec![vol_r.el, pan_r.el, tune_r.el]),
    )
}

/// Share the same ranges, undo grouping and modulation targets across Sound and Graph.
fn group_mix(
    ui: &mut Ui,
    t: &Tokens,
    cx: LinkCx<'_>,
    g: &EditorGroup,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> [El; 3] {
    let part = cx.part;
    let targets = cx.groups;
    let prefix = format!("ed-{part}-sf-grp-{}", g.index);
    // Volume (`ParamKind::Level`, left-to-right fill) wrapped in `mod_link::target`
    let mut vol = f64::from(g.volume_db);
    let vol_r = ui::param(
        ui,
        t,
        ParamKind::Level,
        &mut ScalarValue::new(format!("{prefix}-vol"), &mut vol, -60.0..=12.0)
            .label("Volume")
            .default(0.0)
            .unit(" dB")
            .format(|v| format!("{v:+.1} dB"))
            .widest_text("-60.0 dB"),
        None,
    );
    let vol_el = mod_link::target(
        ui,
        t,
        cx,
        &mut state.mod_link,
        (&format!("{prefix}-vol-mod"), "Volume"),
        vol_r.el,
        out,
    );

    // Pan (`ParamKind::Bar`, bipolar) wrapped in `mod_link::target`
    let mut pan = f64::from(g.pan);
    let pan_r = ui::param(
        ui,
        t,
        ParamKind::Bar,
        &mut ui::pan_value(format!("{prefix}-pan"), &mut pan),
        None,
    );
    let pan_el = mod_link::target(
        ui,
        t,
        cx,
        &mut state.mod_link,
        (&format!("{prefix}-pan-mod"), "Pan"),
        pan_r.el,
        out,
    );

    // Tune (`ParamKind::Bar`) wrapped in `mod_link::target`
    let mut tune = f64::from(g.tune_semitones);
    let tune_r = ui::param(
        ui,
        t,
        ParamKind::Box,
        &mut ui::tune_value(format!("{prefix}-tune"), &mut tune),
        None,
    );
    let tune_el = mod_link::target(
        ui,
        t,
        cx,
        &mut state.mod_link,
        (&format!("{prefix}-tune-mod"), "Pitch"),
        tune_r.el,
        out,
    );

    if vol_r.changed || pan_r.changed || tune_r.changed {
        for &gid in targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 2, gid, 0),
                EditOp::SetGroupGainPanTune {
                    group: gid,
                    volume_db: vol as f32,
                    pan: pan as f32,
                    tune_semitones: tune as f32,
                },
            );
        }
    }

    [vol_el, pan_el, tune_el]
}

#[allow(clippy::too_many_lines)]
fn source_and_amp_stage(
    ui: &mut Ui,
    t: &Tokens,
    cx: LinkCx<'_>,
    g: &EditorGroup,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let snap = cx.snap;
    let targets = cx.groups;

    // Solo stands strictly left of Mute.
    let mut solo = g.solo;
    let solo_r = ui::switch(
        ui,
        t,
        format!("ed-{part}-sf-grp-{}-s", g.index),
        SwitchKind::Solo,
        "Solo group",
        &mut solo,
        true,
    );
    if solo_r.changed {
        for &gid in targets {
            emit_edit(out, part, 0, EditOp::SetGroupSolo { group: gid, solo });
        }
    }

    let mut muted = g.muted;
    let mute_r = ui::switch(
        ui,
        t,
        format!("ed-{part}-sf-grp-{}-m", g.index),
        SwitchKind::Mute,
        "Mute group",
        &mut muted,
        true,
    );
    if mute_r.changed {
        for &gid in targets {
            emit_edit(out, part, 0, EditOp::SetGroupMute { group: gid, muted });
        }
    }

    let mut purged = g.purged;
    let purge_r = ui::switch(
        ui,
        t,
        format!("ed-{part}-sf-grp-{}-p", g.index),
        SwitchKind::Plain,
        "P",
        &mut purged,
        true,
    );
    if purge_r.changed {
        for &gid in targets {
            emit_edit(out, part, 0, EditOp::SetGroupPurged { group: gid, purged });
        }
    }

    // Source playback mode & voice summary strip
    let mode_name = if g.source_mode.is_empty() {
        "Sampler"
    } else {
        g.source_mode.as_str()
    };
    let rule_name = if g.start_rule_summary.is_empty() {
        "Always"
    } else {
        g.start_rule_summary.as_str()
    };
    let source_meta = strip_nowrap(
        t,
        [
            ui::region(
                t,
                Plane::Well,
                row![ui::text(t, mode_name, TextSize::Caption, TextTone::Primary)]
                    .align(Align::Center)
                    .pad((SPACE, 0.0))
                    .h(CONTROL),
            )
            .shrink(0),
            ui::text(
                t,
                format!(
                    "{rule_name} \u{b7} {} {} \u{b7} {} {}",
                    g.zone_count,
                    if g.zone_count == 1 { "zone" } else { "zones" },
                    g.active_voices,
                    if g.active_voices == 1 {
                        "voice"
                    } else {
                        "voices"
                    }
                ),
                TextSize::Caption,
                TextTone::Secondary,
            ),
        ],
    )
    .pad((SPACE, TIGHT));

    let prefix = format!("ed-{part}-sf-grp-{}", g.index);

    let [vol_el, pan_el, tune_el] = group_mix(ui, t, cx, g, state, out);

    let mut keytrack = f64::from(g.keytrack);
    let kt_r = ui::param(
        ui,
        t,
        ParamKind::Bar,
        &mut ScalarValue::new(format!("{prefix}-kt"), &mut keytrack, 0.0..=2.0)
            .label("Keytrack")
            .default(1.0)
            .format(|v| format!("{:.0}%", v * 100.0))
            .parse(|s| leading_number(s).map(|n| n / 100.0))
            .widest_text("200%"),
        None,
    );

    let mut speed = f64::from(g.speed);
    let spd_r = ui::param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(format!("{prefix}-spd"), &mut speed, 0.25..=4.0)
            .label("Speed")
            .default(1.0)
            .unit("x")
            .format(|v| format!("{v:.2}x"))
            .widest_text("4.00x"),
        None,
    );

    let bus_refs: Vec<&str> = if snap.buses.is_empty() {
        vec!["Main"]
    } else {
        snap.buses.iter().map(|b| b.name.as_str()).collect()
    };
    let mut bus = g.bus.min(bus_refs.len().saturating_sub(1));
    let bus_r = ui::pick(
        ui,
        t,
        &format!("{prefix}-bus"),
        "Output bus",
        &mut bus,
        &bus_refs,
    );
    let output_cell = ui::region(
        t,
        Plane::Well,
        strip_nowrap(
            t,
            [
                ui::text(t, "Bus", TextSize::Caption, TextTone::Secondary).shrink(0),
                bus_r.el.grow(1.0).min_w(0),
            ],
        )
        .pad((0.0, 0.0, 0.0, SPACE)),
    );

    if kt_r.changed || spd_r.changed || bus_r.changed {
        for &gid in targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 3, gid, 0),
                EditOp::SetGroupSource {
                    group: gid,
                    keytrack: keytrack as f32,
                    speed: speed as f32,
                    bus,
                },
            );
        }
    }

    let param_grid = ui::fields(
        t,
        CONTROL * 5.0,
        vec![vol_el, pan_el, tune_el, kt_r.el, spd_r.el, output_cell],
    );

    let env_block = amp_envelope_block(ui, t, cx, g, state, out);

    ui::section(
        t,
        "Source & Amp",
        ui::across(
            t,
            [solo_r.el, mute_r.el, purge_r.el.tip("Purge group samples")],
        ),
        ui::down(t, [source_meta, param_grid, env_block]),
    )
}

/// Compact Amp Envelope inside Stage 1: `Plane::Well` interactive curve with a single horizontal
/// row of `A | H | D | S | R` fields directly beneath it (`S` uses `ParamKind::Level`, `A/D/R`
/// wrapped in `mod_link::target`).
#[allow(clippy::too_many_lines)]
fn amp_envelope_block(
    ui: &mut Ui,
    t: &Tokens,
    cx: LinkCx<'_>,
    g: &EditorGroup,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let targets = cx.groups;
    let env = g.envelope;
    let env_key = hash_val(&(
        g.index,
        env.attack_ms.to_bits(),
        env.hold_ms.to_bits(),
        env.decay_ms.to_bits(),
        env.sustain.to_bits(),
        env.release_ms.to_bits(),
    ));
    if state.amp_env_hash != env_key && !state.amp_env_surface.state.is_dragging() {
        state.amp_env_model = env_to_curve(env);
        state.amp_env_hash = env_key;
    }

    let curve_id = format!("ed-{part}-sf-env-curve-{}", g.index);
    let place = ui.rect(&curve_id).and_then(|rect| {
        ui.last_pointer().map(|p| {
            (
                Point::new(p.x - rect.x, p.y - rect.y),
                GeomRect::new(0.0, 0.0, rect.w, rect.h),
            )
        })
    });
    let edited = state.amp_env_surface.points(
        ui,
        &curve_id,
        &mut state.amp_env_model,
        place,
        PointSpec {
            mode: SegmentMode::Smooth,
            step: [0.02, 0.02],
            next_mode: None,
        },
    );

    let pts: Arc<[(f32, f32)]> = Arc::from(
        (0..=96)
            .map(|i| {
                let x = i as f32 / 96.0;
                let amp = state.amp_env_model.eval(x).clamp(0.0, 1.0);
                (x, 0.06 + (1.0 - amp) * 0.88)
            })
            .collect::<Vec<_>>(),
    );
    let ks = state.amp_env_model.knots();
    let note_off_x = ks
        .get(ks.len().saturating_sub(2))
        .map_or(0.72, |k| k.x.clamp(0.15, 0.92));
    let env_curve = curve_filled(t, pts, Tone::Accent, t.stroke.regular, 0.2)
        .id(&curve_id)
        .control(A11y::new("Amp Envelope", "slider"));
    let note_off = guide_line(
        Arc::from([(note_off_x, 0.0), (note_off_x, 1.0)]),
        t.tone(Tone::Dim),
        t.stroke.hairline,
        true,
    )
    .pass_through();

    let prefix = format!("ed-{part}-sf-env-{}", g.index);

    let mut a = f64::from(env.attack_ms);
    let a_r = ui::param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(format!("{prefix}-a"), &mut a, 0.0..=5000.0)
            .label("A")
            .description("Attack")
            .default(5.0)
            .taper(Taper::CubeRoot)
            .format(|v| format!("{v:.0} ms"))
            .parse(leading_number)
            .widest_text("5000 ms"),
        None,
    );
    let a_el = mod_link::target(
        ui,
        t,
        cx,
        &mut state.mod_link,
        (&format!("{prefix}-a-mod"), "Attack Time"),
        a_r.el,
        out,
    );

    let mut h = f64::from(env.hold_ms);
    let h_r = ui::param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(format!("{prefix}-h"), &mut h, 0.0..=2000.0)
            .label("H")
            .description("Hold")
            .default(0.0)
            .taper(Taper::CubeRoot)
            .format(|v| format!("{v:.0} ms"))
            .parse(leading_number)
            .widest_text("2000 ms"),
        None,
    );

    let mut d = f64::from(env.decay_ms);
    let d_r = ui::param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(format!("{prefix}-d"), &mut d, 0.0..=5000.0)
            .label("D")
            .description("Decay")
            .default(250.0)
            .taper(Taper::CubeRoot)
            .format(|v| format!("{v:.0} ms"))
            .parse(leading_number)
            .widest_text("5000 ms"),
        None,
    );
    let d_el = mod_link::target(
        ui,
        t,
        cx,
        &mut state.mod_link,
        (&format!("{prefix}-d-mod"), "Decay Time"),
        d_r.el,
        out,
    );

    let mut s_db = sustain_to_db(f64::from(env.sustain));
    let s_r = ui::param(
        ui,
        t,
        ParamKind::Level,
        &mut ScalarValue::new(format!("{prefix}-s"), &mut s_db, SUSTAIN_FLOOR_DB..=0.0)
            .label("S")
            .description("Sustain")
            .default(0.0)
            .unit(" dB")
            .format(format_sustain_db)
            .parse(leading_number)
            .widest_text("-60.0 dB"),
        None,
    );

    let mut r = f64::from(env.release_ms);
    let r_r = ui::param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(format!("{prefix}-r"), &mut r, 0.0..=8000.0)
            .label("R")
            .description("Release")
            .default(150.0)
            .taper(Taper::CubeRoot)
            .format(|v| format!("{v:.0} ms"))
            .parse(leading_number)
            .widest_text("8000 ms"),
        None,
    );
    let r_el = mod_link::target(
        ui,
        t,
        cx,
        &mut state.mod_link,
        (&format!("{prefix}-r-mod"), "Release Time"),
        r_r.el,
        out,
    );

    let next = if edited.changed {
        Some((curve_to_env(&state.amp_env_model, env), 1))
    } else if a_r.changed || h_r.changed || d_r.changed || s_r.changed || r_r.changed {
        let set = EditorEnvelope {
            attack_ms: a as f32,
            hold_ms: h as f32,
            decay_ms: d.max(1.0) as f32,
            sustain: db_to_sustain(s_db) as f32,
            release_ms: r.max(1.0) as f32,
        };
        Some((set, 0))
    } else {
        None
    };
    if let Some((next, source)) = next {
        for &gid in targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 4, gid, source),
                EditOp::SetGroupEnvelope {
                    group: gid,
                    attack_ms: next.attack_ms,
                    hold_ms: next.hold_ms,
                    decay_ms: next.decay_ms,
                    sustain: next.sustain,
                    release_ms: next.release_ms,
                },
            );
        }
    }

    let section_id = format!("{prefix}-section");
    let height = plot_height(ui, part, &section_id, &curve_id, CONTROL * 3.5);
    let canvas = ui::region(
        t,
        Plane::Well,
        stack![env_curve, note_off].h(height).w(Len::Pct(100.0)),
    );
    let fields = ui::fields(t, CONTROL * 3.5, vec![a_el, h_r.el, d_el, s_r.el, r_el]);
    ui::down(
        t,
        [
            ui::head(
                t,
                Plane::Panel,
                ui::text(t, "Amp Envelope", TextSize::Caption, TextTone::Secondary),
                row([]),
            ),
            canvas,
            fields,
        ],
    )
    .id(section_id)
}

/// The last plot can use spare space. Subtract the previous plot from the
/// measurement so resizing is stable and scrolling never changes its height.
fn plot_height(ui: &mut Ui, part: usize, section: &str, plot: &str, default: f32) -> f32 {
    let Some((viewport, (end, curve))) = ui
        .rect(format!("ed-{part}-main-scroll"))
        .zip(ui.rect(section).zip(ui.rect(plot)))
    else {
        ui.request_frame();
        return default;
    };
    let scrolled = ui.scroll_offset(format!("ed-{part}-main-scroll")).y;
    let fixed = end.y - viewport.y + scrolled + end.h - curve.h;
    let height = (viewport.h - fixed - TIGHT).clamp(CONTROL * 2., CONTROL * 12.);
    if (height - curve.h).abs() > 0.5 {
        ui.request_frame();
    }
    height
}

fn fx_signal_glyph(kind: &str) -> SignalGlyph {
    let lower = kind.to_ascii_lowercase();
    if lower.contains("filter") || lower.contains("eq") || lower.contains("shelf") {
        SignalGlyph::Spectrum
    } else if lower.contains("comp") || lower.contains("limit") || lower.contains("transient") {
        SignalGlyph::Amp
    } else if lower.contains("tape") || lower.contains("sat") {
        SignalGlyph::Sat
    } else if lower.contains("tube") || lower.contains("drive") || lower.contains("dist") {
        SignalGlyph::Drive
    } else if lower.contains("stereo") || lower.contains("image") || lower.contains("width") {
        SignalGlyph::Stereo
    } else if lower.contains("chorus") || lower.contains("flang") || lower.contains("phas") {
        SignalGlyph::Wave
    } else if lower.contains("reverb") || lower.contains("delay") || lower.contains("echo") {
        SignalGlyph::NoiseAmp
    } else {
        SignalGlyph::Pitch
    }
}

fn is_filter_or_eq(kind: &str) -> bool {
    let lower = kind.to_ascii_lowercase();
    lower.contains("filter")
        || lower.contains("eq")
        || lower.contains("lp")
        || lower.contains("hp")
        || lower.contains("bp")
        || lower.contains("shelf")
        || lower.contains("ladder")
}

/// Computes a smooth normalized `(x, y)` response curve (`y = 0.0` top, `1.0` bottom) for
/// inline Filter / EQ previews inside Stage 2 (`Group FX`).
fn filter_eq_response_curve(fx: &EditorEffectSlot) -> Vec<(f64, f64)> {
    let lower = fx.kind.to_ascii_lowercase();
    let find_param = |keys: &[&str], fallback: f64| -> f64 {
        fx.params
            .iter()
            .find(|p| {
                let n = p.name.to_ascii_lowercase();
                keys.iter().any(|k| n.contains(k))
            })
            .map_or(fallback, |p| f64::from(p.norm).clamp(0.0, 1.0))
    };

    let n_pts = 96usize;
    let mut pts = Vec::with_capacity(n_pts + 1);

    if lower.contains("eq") {
        let low = (find_param(&["low", "bass"], 0.58) - 0.5) * 1.4;
        let mid = (find_param(&["mid", "gain", "freq"], 0.38) - 0.5) * 1.4;
        let high = (find_param(&["high", "air", "treb"], 0.62) - 0.5) * 1.4;
        for i in 0..=n_pts {
            let x = i as f64 / n_pts as f64;
            let b_low = low * (-(x - 0.16).powi(2) / 0.018).exp();
            let b_mid = mid * (-(x - 0.52).powi(2) / 0.025).exp();
            let b_high = high * (-(x - 0.84).powi(2) / 0.022).exp();
            let db = (b_low + b_mid + b_high).clamp(-1.0, 1.0);
            let y = (0.52 - db * 0.36).clamp(0.08, 0.92);
            pts.push((x, y));
        }
    } else if lower.contains("hp") || lower.contains("highpass") {
        let cutoff = find_param(&["cut", "freq"], 0.32).clamp(0.08, 0.92);
        let reso = find_param(&["res", "q"], 0.25);
        for i in 0..=n_pts {
            let x = i as f64 / n_pts as f64;
            let dist = (cutoff - x) * 10.0;
            let slope = 1.0 / (1.0 + dist.exp());
            let peak = reso * 0.42 * (-((x - cutoff) / 0.055).powi(2)).exp();
            let mag = (slope + peak).clamp(0.0, 1.25);
            let y = (0.90 - mag * 0.62).clamp(0.08, 0.92);
            pts.push((x, y));
        }
    } else if lower.contains("bp") || lower.contains("band") {
        let cutoff = find_param(&["cut", "freq"], 0.50).clamp(0.10, 0.90);
        let bw = 0.06 + (1.0 - find_param(&["res", "q"], 0.40)) * 0.16;
        for i in 0..=n_pts {
            let x = i as f64 / n_pts as f64;
            let mag = (-((x - cutoff) / bw).powi(2)).exp();
            let y = (0.90 - mag * 0.72).clamp(0.08, 0.92);
            pts.push((x, y));
        }
    } else {
        let cutoff = find_param(&["cut", "freq"], 0.64).clamp(0.08, 0.92);
        let reso = find_param(&["res", "q"], 0.32);
        for i in 0..=n_pts {
            let x = i as f64 / n_pts as f64;
            let dist = (x - cutoff) * 11.0;
            let slope = 1.0 / (1.0 + dist.exp());
            let peak = reso * 0.44 * (-((x - cutoff) / 0.055).powi(2)).exp();
            let mag = (slope + peak).clamp(0.0, 1.25);
            let y = (0.90 - mag * 0.62).clamp(0.08, 0.92);
            pts.push((x, y));
        }
    }

    pts
}

/// Stage 2: `GROUP FX` — Phase Plant / Falcon vertical lane of active Group FX modules (ZERO empty
/// placeholder slots) plus ONE searchable `+ Add effect` trigger backed by `ui::effect_picker`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn group_fx_stage(
    ui: &mut Ui,
    t: &Tokens,
    cx: LinkCx<'_>,
    part_u8: u8,
    g: &EditorGroup,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    local: &mut SetupLocalState,
    out: &mut Vec<Action>,
) -> (El, El) {
    let part = cx.part;
    let snap = cx.snap;
    let rack_kind = EditorRack::Group(g.index);
    let scope = EditScope::Rack {
        part: part_u8,
        rack: rack_kind,
    };
    let mut existing: Vec<&EditorEffectSlot> = snap
        .effects
        .iter()
        .filter(|e| e.rack == rack_kind && !e.empty && !e.kind.is_empty())
        .collect();
    existing.sort_by_key(|e| e.slot);

    let occupied: BTreeSet<u8> = existing.iter().map(|e| e.slot).collect();
    let next_free_slot: Option<u8> = (0..MAX_GROUP_FX_SLOTS).find(|s| !occupied.contains(s));

    let rack = ui::press(
        ui,
        t,
        format!("ed-{part}-sf-fx-open-rack"),
        None,
        "Edit chain",
        PressTone::Quiet,
    );
    if rack.changed {
        selection.active_rack = rack_kind;
        selection.scope = scope;
        selection.pillar = EditorPillar::Processing;
        state.sub_tab = WorkbenchTab::MixInspector;
        state.last_pillar = EditorPillar::Processing;
    }

    let add_id = format!("ed-{part}-sf-fx-add");
    let add_el = if let Some(slot) = next_free_slot {
        let btn = ui::press(
            ui,
            t,
            &add_id,
            Some(Icon::Plus),
            "Add effect",
            PressTone::Primary,
        );
        if btn.changed {
            state.fx_picker_target = Some((scope, slot));
            local.picker_anchor = add_id.clone();
            state.fx_picker.show();
            state.fx_picker_open = true;
        }
        btn.el
    } else {
        let mut dummy = false;
        ui::switch(ui, t, &add_id, SwitchKind::Plain, "+", &mut dummy, false)
            .el
            .opacity(DISABLED_OPACITY)
            .tip(format!(
                "All {MAX_GROUP_FX_SLOTS} group FX slots are full — remove an effect to add another"
            ))
    };

    let head_end = ui::across(t, [rack.el, add_el]);

    let id_prefix = format!("ed-{part}-sf-grpfx-{}", g.index);
    let mut modules: Vec<El> = Vec::with_capacity(existing.len());
    for fx in &existing {
        let slot = fx.slot;
        let slot_id = format!("{id_prefix}-slot-{slot}");
        let byp_id = format!("{slot_id}-byp");
        if activated(ui, &byp_id) {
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
        let level = fx.params.first().map_or(0.62, |p| p.norm.clamp(0.15, 0.95));
        let power = row![dot(
            t,
            if fx.bypassed {
                Tone::Hairline
            } else {
                Tone::Success
            }
        )]
        .center()
        .size(CONTROL, CONTROL)
        .shrink(0)
        .cursor(Cursor::Pointer)
        .tip(if fx.bypassed {
            "Enable effect"
        } else {
            "Bypass effect"
        })
        .control(A11y::new(format!("Bypass {}", fx.kind), "switch"))
        .id(&byp_id);

        let replace_id = format!("{slot_id}-replace");
        let replace = ui::press(ui, t, &replace_id, None, "Swap", PressTone::Quiet);
        if replace.changed {
            state.fx_picker_target = Some((scope, slot));
            local.picker_anchor = replace_id;
            state.fx_picker.show();
            state.fx_picker_open = true;
        }
        let remove = ui::press(
            ui,
            t,
            format!("{slot_id}-remove"),
            Some(Icon::Close),
            "Remove effect",
            PressTone::Danger,
        );
        if remove.changed {
            emit_edit(out, part, 0, EditOp::RemoveEffect { scope, slot });
        }

        let title = super::widgets::effect_title(snap, fx);
        let mod_lead = strip_nowrap(
            t,
            [
                power,
                signal_glyph(t, fx_signal_glyph(&fx.kind), level, !fx.bypassed)
                    .size(t.size.icon, t.size.icon)
                    .shrink(0),
                ui::text(
                    t,
                    title,
                    TextSize::Caption,
                    if fx.bypassed {
                        TextTone::Secondary
                    } else {
                        TextTone::Primary
                    },
                ),
            ],
        );
        let mod_head = ui::head(
            t,
            Plane::Panel,
            mod_lead,
            ui::across(t, [replace.el, remove.el]),
        );

        let filter = is_filter_or_eq(&fx.kind);
        let param_cells = build_effect_fields(ui, t, cx, &id_prefix, scope, fx, state, out);

        let mut mod_rows = vec![mod_head];
        if filter {
            let pts = filter_eq_response_curve(fx);
            let ink = t.tone(if fx.bypassed { Tone::Dim } else { Tone::Accent });
            let spec = ResponsePlotCanvas::from_tokens(t)
                .plot_ink(ink)
                .edge_color(ink)
                .reduction(vec![pts.clone()])
                .curve(pts)
                .grid(vec![0.25, 0.5, 0.75], vec![0.2, 0.4, 0.6, 0.8])
                .zero(0.5);
            let plot_id = format!("{id_prefix}-s-{slot}-plot");
            let height = if existing.len() == 1 {
                plot_height(ui, part, &slot_id, &plot_id, CONTROL * 5.)
            } else {
                CONTROL * 2.5
            };
            let canvas = response_plot_canvas(spec)
                .h(height)
                .w(Len::Pct(100.0))
                .id(plot_id);
            mod_rows.push(ui::region(t, Plane::Well, canvas));
        }
        if !param_cells.is_empty() {
            mod_rows.push(ui::fields(t, CONTROL * 4.0, param_cells));
        }

        modules.push(
            ui::region(t, Plane::Panel, ui::down(t, mod_rows))
                .id(&slot_id)
                .shrink(0),
        );
    }

    let body = if modules.is_empty() {
        row![ui::text(
            t,
            "No group effects \u{2014} click + to insert",
            TextSize::Caption,
            TextTone::Secondary,
        )]
        .pad(SPACE)
    } else {
        ui::down(t, modules)
    };

    // Searchable `ui::effect_picker` floating over the stage
    if state.fx_picker_open && !state.fx_picker.open {
        state.fx_picker.show();
    }
    let target = state
        .fx_picker_target
        .filter(|(s, _)| state.fx_picker.open && *s == scope);
    let anchor = if local.picker_anchor.is_empty() {
        add_id
    } else {
        local.picker_anchor.clone()
    };
    let catalog = effect_catalog(snap);
    let (picker_el, picked_idx) = if target.is_some() {
        ui::effect_picker(ui, t, &anchor, &mut state.fx_picker, &catalog)
    } else {
        (row([]).overlay(), None)
    };
    if let (Some(idx), Some((scope, slot))) = (picked_idx, target)
        && let Some(kind) = catalog.get(idx)
    {
        emit_edit(
            out,
            part,
            0,
            EditOp::InsertEffect {
                scope,
                slot,
                effect_kind: kind.name.to_owned(),
            },
        );
        selection.group_fx_slot = slot;
        state.fx_picker_target = None;
    }
    state.fx_picker_open = state.fx_picker.open;

    (ui::section(t, "Group FX", head_end, body), picker_el)
}

/// Builds an effect's controls as breathable `ui::fields` `ui::param` cells (`Level`, `Box`, or
/// `Bar`), wrapped in `mod_link::target` whenever routable so depth badges sit snug at the right
/// edge of each parameter well.
#[allow(clippy::too_many_arguments)]
fn build_effect_fields(
    ui: &mut Ui,
    t: &Tokens,
    cx: LinkCx<'_>,
    id_prefix: &str,
    scope: EditScope,
    fx: &EditorEffectSlot,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> Vec<El> {
    let part = cx.part;
    let mut params = Vec::with_capacity(fx.params.len());

    for pm in &fx.params {
        let readout = if pm.display.is_empty() {
            format!("{:.0}%", pm.norm * 100.0)
        } else {
            pm.display.clone()
        };
        let id_str = format!("{id_prefix}-s-{}-p-{}", fx.slot, pm.id);
        let mut val = f64::from(pm.norm);
        let default = f64::from(pm.default_norm);
        let scale = shown_scale(&readout, val);
        let shown_text = readout.clone();
        let mod_target = mod_link::effect_target(fx.slot, &pm.name);

        let r = {
            let mut sv = ScalarValue::new(Id::from(id_str.clone()), &mut val, 0.0..=1.0)
                .label(pm.name.clone())
                .default(default)
                .format_with(move |_| shown_text.clone());
            sv = if let Some(s) = scale {
                sv.parse_with(move |text| leading_number(text).map(|n| n / s))
            } else {
                sv.no_parse()
            };
            let kind = if is_level_param(&pm.name, &readout) {
                ParamKind::Level
            } else if is_spoken(&pm.name, &readout) {
                ParamKind::Box
            } else {
                ParamKind::Bar
            };
            // `mod_link::target` owns modulation badges; keep `mod_reach` cleanly referenced with `None`.
            let no_reach = mod_reach(sv.norm(), None);
            ui::param(ui, t, kind, &mut sv, no_reach)
        };
        if r.changed {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 20, usize::from(fx.slot), usize::from(pm.id)),
                EditOp::SetEffectParam {
                    scope,
                    slot: fx.slot,
                    param: pm.id,
                    value: val as f32,
                },
            );
        }
        let el = if let Some(tgt) = mod_target.as_deref() {
            let linked = mod_link::target(
                ui,
                t,
                cx,
                &mut state.mod_link,
                (&format!("{id_str}-mod"), tgt),
                r.el,
                out,
            );
            if let Some(tip) = mod_target_tooltip(t, cx, tgt) {
                linked.tip(tip)
            } else {
                linked
            }
        } else {
            r.el
        };
        params.push(el);
    }

    params
}

/// Descriptive hover summary for a modulated parameter, built from `strongest_mod_route` and
/// `mod_ring_for_target` so the user sees which source leads and the summed depth.
fn mod_target_tooltip(t: &Tokens, cx: LinkCx<'_>, target_key: &str) -> Option<String> {
    let lead = strongest_mod_route(cx.snap, cx.group, target_key)?;
    let total =
        mod_ring_for_target(t, cx.snap, cx.group, target_key).map_or(lead.depth, |(sum, _)| sum);
    Some(format!(
        "Modulated by {} ({:+.0}%)",
        lead.source,
        total * 100.0
    ))
}

pub(super) mod mixer_rail;

use super::super::Part;

fn env_to_curve(env: EditorEnvelope) -> CurveModel {
    let a = (env.attack_ms / 5000.0).clamp(0.02, 0.25);
    let h = (env.hold_ms / 2000.0).clamp(0.0, 0.16);
    let d = (env.decay_ms / 5000.0).clamp(0.04, 0.25);
    let r = (env.release_ms / 8000.0).clamp(0.08, 0.30);
    let x1 = a;
    let x2 = (x1 + h).min(0.45);
    let x3 = (x2 + d).min(0.68);
    let x4 = (1.0 - r).max(x3 + 0.08);
    CurveModel::new(
        vec![
            Knot::new(0.0, 0.0, SegmentMode::Smooth),
            Knot::new(x1, 1.0, SegmentMode::Smooth),
            Knot::new(x2, 1.0, SegmentMode::Smooth),
            Knot::new(x3, env.sustain.clamp(0.0, 1.0), SegmentMode::Smooth),
            Knot::new(x4, env.sustain.clamp(0.0, 1.0), SegmentMode::Smooth),
            Knot::new(1.0, 0.0, SegmentMode::Smooth),
        ],
        CurveConstraints::envelope(),
    )
}

fn curve_to_env(model: &CurveModel, fallback: EditorEnvelope) -> EditorEnvelope {
    let ks = model.knots();
    if ks.len() < 4 {
        return fallback;
    }
    let x1 = ks.get(1).map_or(0.05, |k| k.x);
    let x2 = ks.get(2).map_or(x1, |k| k.x);
    let k3 = ks.get(3);
    let x3 = k3.map_or(x2 + 0.1, |k| k.x);
    let sustain = k3.map_or(fallback.sustain, |k| k.y.clamp(0.0, 1.0));
    let x4 = ks.get(ks.len().saturating_sub(2)).map_or(0.85, |k| k.x);
    EditorEnvelope {
        attack_ms: (x1 * 5000.0).clamp(0.0, 5000.0),
        hold_ms: ((x2 - x1).max(0.0) * 2000.0).clamp(0.0, 2000.0),
        decay_ms: ((x3 - x2).max(0.001) * 5000.0).clamp(1.0, 5000.0),
        sustain,
        release_ms: ((1.0 - x4).max(0.001) * 8000.0).clamp(1.0, 8000.0),
    }
}
