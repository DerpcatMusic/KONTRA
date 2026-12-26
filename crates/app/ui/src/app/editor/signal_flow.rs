//! The `Setup` tab: unmistakable left-to-right signal flow on `Plane::Stage`
//! (`SOURCE & AMP → GROUP FX → OUTPUT`) with the `Modulators` dock cleanly below.
//!
//! Every parameter grid uses `ui::section` + `ui::fields` (`4 px` gutters, `8 px` padding — zero
//! touching black brick walls), `ParamKind::Level` for dB levels, `mod_link::target` for
//! KURV-style right-edge depth badges and drag-to-modulate highlights, `ui::effect_picker` for
//! searchable effect insertion, and KONTRA's real reusable `mixer::strip::render_channel_strip`
//! for the Output channel.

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
use morf_kit::container::{block_of, group, strip, strip_nowrap};
use morf_kit::{Face, ScalarValue, Taper, Tokens, Tone, Type, Value, dot, label};
use morf_kit_controls::{SignalGlyph, signal_glyph};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, PointSpec, SegmentMode};
use morf_kit_data::{ResponsePlotCanvas, curve_filled, guide_line, response_plot_canvas};

use super::super::Action;
use super::super::mixer::strip::{
    PanSlot, SmSlot, StripSpec, fx_summary, output_label, render_channel_strip,
};
use super::fx_chain;
use super::mod_dock;
use super::mod_link::{self, LinkCx, SourceFace};
use super::mod_reach;
use super::modulation::{LFO_SHAPES, is_shapeless, lfo_curve_value, lfo_value, random_sample};
use super::widgets::{
    WorkbenchTab, WorkbenchUiState, bus_color, drag_tx_id, emit_edit, format_pan, hash_val,
    is_spoken, leading_number, mod_ring_for_target, selected_group, shown_scale, source_color,
    strongest_mod_route, target_groups,
};

/// Maximum group FX slots before `+ Add effect` disables cleanly.
const MAX_GROUP_FX_SLOTS: u8 = 8;
/// Floor in dB for Sustain level readout / drag.
const SUSTAIN_FLOOR_DB: f64 = -60.0;
/// Opacity of a disabled `+` trigger when all 8 slots are occupied.
const DISABLED_OPACITY: f32 = 0.42;

const PLAYED_MOD_SOURCES: [&str; 7] = [
    "Amp Env",
    "Velocity",
    "Mod Wheel (CC1)",
    "Aftertouch",
    "Key Position",
    "Pitch Bend",
    "Random",
];

const DEFAULT_SETUP_EFFECTS: [EffectKind<'static>; 24] = [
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

/// Local view toggles for Setup kept in `ui.local`.
#[derive(Default)]
struct SetupLocalState {
    /// Expands the full `mod_dock::view` inside a bounded scroll viewport.
    full_mod_dock_open: bool,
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

fn effect_family(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.contains("filter")
        || lower.contains("formant")
        || lower.contains("wah")
        || lower.contains("comb")
        || lower.contains("ladder")
        || lower.contains("spectral")
        || lower.starts_with("lp ")
        || lower.starts_with("hp ")
        || lower.starts_with("bp ")
    {
        "Filter"
    } else if lower.contains("eq") || lower.contains("shelf") || lower.contains("channel strip") {
        "EQ"
    } else if lower.contains("comp")
        || lower.contains("limit")
        || lower.contains("gate")
        || lower.contains("transient")
    {
        "Dynamics"
    } else if lower.contains("sat")
        || lower.contains("tube")
        || lower.contains("amp")
        || lower.contains("overdrive")
        || lower.contains("drive")
        || lower.contains("fuzz")
        || lower.contains("clip")
        || lower.contains("shaper")
        || lower.contains("lo-fi")
        || lower.contains("crush")
        || lower.contains("cabinet")
        || lower.contains("preamp")
        || lower.contains("chainsaw")
    {
        "Saturation"
    } else if lower.contains("chorus")
        || lower.contains("flang")
        || lower.contains("phas")
        || lower.contains("vibrato")
        || lower.contains("tremolo")
        || lower.contains("rotary")
        || lower.contains("ring mod")
        || lower.contains("detune")
        || lower.contains("beat")
        || lower.contains("reverse")
        || lower.contains("pitch stretch")
    {
        "Modulation"
    } else if lower.contains("reverb")
        || lower.contains("delay")
        || lower.contains("convolution")
        || lower.contains("echo")
    {
        "Space"
    } else {
        "Utility"
    }
}

fn effect_catalog(snap: &EditorSnapshot) -> Vec<EffectKind<'_>> {
    if !snap.available_effects.is_empty() {
        return snap
            .available_effects
            .iter()
            .map(|name| EffectKind {
                name: name.as_str(),
                family: effect_family(name),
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
    // A bus is selected: show its own controls, never a group's.
    let bus = match selection.scope {
        EditScope::Bus { bus, .. }
        | EditScope::Rack {
            rack: EditorRack::Bus(bus),
            ..
        } => Some(bus),
        _ => None,
    };
    let active_group = selected_group(selection).and_then(|grp| {
        let here = snap.groups.iter().find(|g| g.index == grp);
        here.or_else(|| snap.groups.first())
    });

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
        bands.push(fx_chain::bus_right_inspector(
            ui, t, snap, part, bus, selection, state, out,
        ));
        return ui::region(t, Plane::Stage, group(t, bands).pad(SPACE)).w(Len::Pct(100.0));
    }
    let Some(g) = active_group else {
        bands.push(ui::section(
            t,
            "Signal Flow",
            row([]),
            row![ui::text(
                t,
                "No groups in this instrument",
                TextSize::Caption,
                TextTone::Secondary,
            )]
            .pad(SPACE),
        ));
        return ui::region(t, Plane::Stage, group(t, bands).pad(SPACE)).w(Len::Pct(100.0));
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

    // Stage 1: SOURCE & AMP (source mode, mix, and compact Amp Envelope with horizontal A H D S R)
    let stage_source = source_and_amp_stage(ui, t, link_cx, g, state, out);
    // Stage 2: GROUP FX (Phase Plant / Falcon vertical stack of active effects + searchable picker)
    let (stage_fx, fx_picker_el) = group_fx_stage(
        ui, t, link_cx, part_u8, g, selection, state, &mut local, out,
    );
    overlays.push(fx_picker_el);
    // Stage 3: OUTPUT (reusable KONTRA mixer channel strip for the active group's destination bus)
    let stage_output =
        output_strip_stage(ui, t, snap, part, part_u8, g, selection, &mut overlays, out);

    let flow_arrow = || row![mono(t, "→")].center().shrink(0);
    let top_flow = strip_nowrap(
        t,
        [
            stage_source.flex(1.35).min_w(0),
            flow_arrow(),
            stage_fx.flex(1.0).min_w(0),
            flow_arrow(),
            stage_output.shrink(0),
        ],
    )
    .align(Align::Stretch)
    .shrink(0);
    bands.push(top_flow);

    // Bottom Band: MODULATORS (draggable source handles, LFO cards, routes, and expandable mod_dock)
    bands.push(modulators_band(
        ui, t, link_cx, g, selection, state, &mut local, out,
    ));

    *ui.local::<SetupLocalState>(local_id.as_str()) = local;

    let body = ui::region(t, Plane::Stage, group(t, bands).pad(SPACE)).w(Len::Pct(100.0));
    stack([body].into_iter().chain(overlays)).w(Len::Pct(100.0))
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
    ui::head(t, Plane::Panel, strip_nowrap(t, crumbs), master.el)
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
        &mut ScalarValue::new(format!("{prefix}-pan"), &mut pan, -1.0..=1.0)
            .label("Pan")
            .default(0.0)
            .bipolar(true)
            .format(format_pan)
            .no_parse()
            .widest_text("L100"),
        None,
    );

    let tune_r = ui::param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(format!("{prefix}-tune"), &mut tune, -24.0..=24.0)
            .label("Tune")
            .default(0.0)
            .unit(" st")
            .format(|v| format!("{v:+.1} st"))
            .widest_text("-24.0 st"),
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

/// Stage 1: `SOURCE & AMP` — playback source metadata, breathable `ui::fields` (`Volume` as
/// `Level`, `Pan` as `Bar`, `Tune` as `Box`, `Keytrack`, `Speed`, `Bus`) wrapped in
/// `mod_link::target`, and the compact Amp Envelope (`Plane::Well` + horizontal `A H D S R`).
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
        &mut ScalarValue::new(format!("{prefix}-pan"), &mut pan, -1.0..=1.0)
            .label("Pan")
            .default(0.0)
            .bipolar(true)
            .format(format_pan)
            .no_parse()
            .widest_text("L100"),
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

    // Tune (`ParamKind::Box`) wrapped in `mod_link::target`
    let mut tune = f64::from(g.tune_semitones);
    let tune_r = ui::param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(format!("{prefix}-tune"), &mut tune, -24.0..=24.0)
            .label("Tune")
            .default(0.0)
            .unit(" st")
            .format(|v| format!("{v:+.1} st"))
            .widest_text("-24.0 st"),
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

    let canvas = ui::region(
        t,
        Plane::Well,
        stack![env_curve, note_off]
            .h(CONTROL * 3.5)
            .w(Len::Pct(100.0)),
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

    let reorder = ui::switch(
        ui,
        t,
        format!("ed-{part}-sf-fx-reorder"),
        SwitchKind::Plain,
        "Move",
        &mut state.setup_fx_reorder_mode,
        true,
    );
    let rack = ui::press(
        ui,
        t,
        format!("ed-{part}-sf-fx-open-rack"),
        None,
        "Rack",
        PressTone::Quiet,
    );
    if rack.changed {
        selection.active_rack = rack_kind;
        selection.pillar = EditorPillar::Processing;
        state.sub_tab = WorkbenchTab::FxBuses;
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

    let head_end = ui::across(t, [reorder.el, rack.el, add_el]);

    // Optional slot-reorder mode reuses `fx_chain::group_fx_strip`.
    if state.setup_fx_reorder_mode {
        let strip = fx_chain::group_fx_strip(
            ui,
            t,
            snap,
            part,
            g.index,
            &mut selection.group_fx_slot,
            state,
            out,
        );
        return (
            ui::section(t, "Group FX", head_end, strip),
            row([]).overlay(),
        );
    }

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

        let mod_lead = strip_nowrap(
            t,
            [
                power,
                signal_glyph(t, fx_signal_glyph(&fx.kind), level, !fx.bypassed)
                    .size(t.size.icon, t.size.icon)
                    .shrink(0),
                ui::text(
                    t,
                    &fx.kind,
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
            let canvas = response_plot_canvas(spec)
                .h(CONTROL * 2.5)
                .w(Len::Pct(100.0))
                .id(format!("{id_prefix}-s-{slot}-plot"));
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

/// Stage 3: `OUTPUT` — reuses KONTRA's real channel strip (`render_channel_strip` +
/// `StripSpec::channel`) for the selected group's destination bus (real fader, resting unmetered
/// peaks — NEVER invented meters, real S/M, real routing label).
#[allow(clippy::too_many_arguments)]
fn output_strip_stage(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    part_u8: u8,
    g: &EditorGroup,
    selection: &mut EditorSelection,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let strip_h = CONTROL * 12.5;
    if let Some(bus) = snap.buses.iter().find(|b| b.index == g.bus) {
        let prefix = format!("ed-{part}-sf-out-bus-{}", bus.index);
        let kind = if bus.index == 0 { "Main" } else { "Bus" };
        let bus_fx: Vec<(&str, bool)> = snap
            .effects
            .iter()
            .filter(|fx| fx.rack == EditorRack::Bus(bus.index) && !fx.empty && !fx.kind.is_empty())
            .map(|fx| (fx.kind.as_str(), fx.bypassed))
            .collect();
        let route_name = if bus.output == 0 {
            "Master".to_owned()
        } else {
            format!("st.{}", bus.output)
        };
        let mut spec = StripSpec::channel(&prefix, &bus.name, kind, strip_h);
        spec.color = Some(bus_color(bus.index));
        spec.selected = Some(false);
        spec.volume_db = f64::from(bus.volume_db);
        // EditorSnapshot does not carry live audio-thread bus peak meters: keep resting (`None`).
        spec.levels = None;
        spec.fx_bay = fx_summary(t, &bus_fx);
        spec.pan = PanSlot::Editable {
            id: format!("{prefix}-pan"),
            value: f64::from(bus.pan),
        };
        spec.sm = SmSlot::Toggles {
            solo_id: format!("{prefix}-solo"),
            mute_id: format!("{prefix}-mute"),
            solo_tip: "Solo bus",
            mute_tip: "Mute bus",
            solo: bus.solo,
            mute: bus.muted,
            enabled: true,
        };
        spec.route_el = output_label(t, &route_name);

        let (strip_el, ev) = render_channel_strip(ui, t, spec, overlays);
        if ev.head_hit {
            selection.scope = EditScope::Bus {
                part: part_u8,
                bus: bus.index,
            };
            selection.active_rack = EditorRack::Bus(bus.index);
        }
        if ev.volume.is_some() || ev.pan.is_some() {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 10, bus.index, 0),
                EditOp::SetBusMix {
                    bus: bus.index,
                    volume_db: ev.volume.unwrap_or_else(|| f64::from(bus.volume_db)) as f32,
                    pan: ev.pan.unwrap_or_else(|| f64::from(bus.pan)) as f32,
                },
            );
        }
        if ev.solo_hit {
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
        if ev.mute_hit {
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
        strip_el
    } else {
        let prefix = format!("ed-{part}-sf-out-main");
        let mut spec = StripSpec::channel(&prefix, "Main", "Master", strip_h);
        spec.volume_db = f64::from(snap.instrument_volume_db);
        spec.levels = None;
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
        spec.route_el = output_label(t, "1\u{2013}2");
        let (strip_el, ev) = render_channel_strip(ui, t, spec, overlays);
        if ev.volume.is_some() || ev.pan.is_some() {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 1, 0, 0),
                EditOp::SetInstrumentMix {
                    volume_db: ev
                        .volume
                        .unwrap_or_else(|| f64::from(snap.instrument_volume_db))
                        as f32,
                    pan: ev.pan.unwrap_or_else(|| f64::from(snap.instrument_pan)) as f32,
                    tune_semitones: snap.instrument_tune_semitones,
                },
            );
        }
        strip_el
    }
}

/// Bottom Band: `MODULATORS` — draggable `mod_link::source` pills (LFOs + Amp Env + Played),
/// compact LFO cards with live `Plane::Well` curves and breathable `ui::fields`, active routes,
/// plus a bounded `mod_dock::view` expansion toggle.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn modulators_band(
    ui: &mut Ui,
    t: &Tokens,
    cx: LinkCx<'_>,
    g: &EditorGroup,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    local: &mut SetupLocalState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let snap = cx.snap;
    let targets = cx.groups;

    let add_lfo = ui::press(
        ui,
        t,
        format!("ed-{part}-sf-lfo-add-{}", g.index),
        Some(Icon::Plus),
        "Add LFO",
        PressTone::Quiet,
    );
    if add_lfo.changed {
        for &gid in targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::AddLfo {
                    group: gid,
                    wave: 0,
                    rate_hz: 2.0,
                },
            );
        }
    }

    let dock_toggle = ui::switch(
        ui,
        t,
        format!("ed-{part}-sf-mod-dock-toggle"),
        SwitchKind::Plain,
        "Full Dock",
        &mut local.full_mod_dock_open,
        true,
    );

    let route_count = snap
        .mod_routes
        .iter()
        .filter(|r| r.group == g.index)
        .count();
    let header_end = strip_nowrap(
        t,
        [
            ui::text(
                t,
                format!(
                    "{} {} \u{b7} {} {}",
                    g.lfos.len(),
                    if g.lfos.len() == 1 { "LFO" } else { "LFOs" },
                    route_count,
                    if route_count == 1 { "route" } else { "routes" }
                ),
                TextSize::Caption,
                TextTone::Secondary,
            ),
            ui::across(t, [add_lfo.el, dock_toggle.el]),
        ],
    );

    // Draggable source pills row (`mod_link::source`) for immediate drag-to-modulate into Stage 1/2
    let mut source_pills: Vec<El> = Vec::with_capacity(PLAYED_MOD_SOURCES.len());
    for (idx, name) in PLAYED_MOD_SOURCES.into_iter().enumerate() {
        let id = format!("ed-{part}-sf-modsrc-{}-{idx}", g.index);
        source_pills.push(mod_link::source(ui, t, cx, (&id, name), SourceFace::Named));
    }
    let sources_row = strip(t, source_pills)
        .justify(Justify::Start)
        .pad((SPACE, TIGHT));

    let mut sections: Vec<El> = vec![sources_row];

    // Compact LFO cards with draggable `+` handles, live `Plane::Well` curves, and horizontal `ui::fields`
    if !g.lfos.is_empty() {
        let mut lfo_cards: Vec<El> = Vec::with_capacity(g.lfos.len());
        for lfo in &g.lfos {
            let prefix = format!("ed-{part}-sf-lfo-{}-{}", g.index, lfo.index);
            let lfo_name = format!("LFO {}", lfo.index + 1);
            let handle_id = format!("{prefix}-drag");
            let handle = mod_link::source(ui, t, cx, (&handle_id, &lfo_name), SourceFace::Plus);

            let mut names: Vec<&str> = LFO_SHAPES.iter().map(|&(name, _)| name).collect();
            let known = LFO_SHAPES.iter().position(|&(_, code)| code == lfo.wave);
            let mut at = known.unwrap_or(names.len());
            if known.is_none() {
                names.push(if lfo.wave_name.is_empty() {
                    "Curve"
                } else {
                    &lfo.wave_name
                });
            }
            let pick = ui::pick(
                ui,
                t,
                &format!("{prefix}-wave"),
                "LFO wave",
                &mut at,
                &names,
            );
            let wave_changed = pick.changed;
            let wave = LFO_SHAPES.get(at).map_or(lfo.wave, |&(_, code)| code);

            let mut rate = f64::from(lfo.rate_hz);
            let rate_r = ui::param(
                ui,
                t,
                ParamKind::Box,
                &mut ScalarValue::new(format!("{prefix}-rate"), &mut rate, 0.05..=20.0)
                    .label("Rate")
                    .default(2.0)
                    .unit(" Hz")
                    .format(|v| format!("{v:.2} Hz"))
                    .widest_text("20.00 Hz"),
                None,
            );

            let mut fade = f64::from(lfo.fade_ms);
            let fade_r = ui::param(
                ui,
                t,
                ParamKind::Box,
                &mut ScalarValue::new(format!("{prefix}-fade"), &mut fade, 0.0..=3000.0)
                    .label("Fade")
                    .default(0.0)
                    .taper(Taper::CubeRoot)
                    .format(|v| format!("{v:.0} ms"))
                    .parse(leading_number)
                    .widest_text("3000 ms"),
                None,
            );

            let mut phase = f64::from(lfo.phase);
            let phase_r = ui::param(
                ui,
                t,
                ParamKind::Box,
                &mut ScalarValue::new(format!("{prefix}-phase"), &mut phase, 0.0..=1.0)
                    .label("Phase")
                    .default(0.0)
                    .format(|v| format!("{:.0}\u{b0}", v * 360.0))
                    .parse(|s| leading_number(s).map(|n| n / 360.0))
                    .widest_text("360\u{b0}"),
                None,
            );

            let mut free_clock = lfo.free_clock;
            let free_r = ui::switch(
                ui,
                t,
                format!("{prefix}-free"),
                SwitchKind::Plain,
                if lfo.free_clock { "Free" } else { "Sync" },
                &mut free_clock,
                true,
            );
            let del_r = ui::press(
                ui,
                t,
                format!("{prefix}-del"),
                Some(Icon::Close),
                "Remove LFO",
                PressTone::Danger,
            );

            for &gid in targets {
                if del_r.changed {
                    emit_edit(
                        out,
                        part,
                        0,
                        EditOp::RemoveLfo {
                            group: gid,
                            lfo: lfo.index,
                        },
                    );
                }
                if wave_changed
                    || rate_r.changed
                    || fade_r.changed
                    || phase_r.changed
                    || free_r.changed
                {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 5, gid, lfo.index),
                        EditOp::SetGroupLfo {
                            group: gid,
                            lfo: lfo.index,
                            wave,
                            rate_hz: rate as f32,
                            fade_ms: fade as f32,
                            phase: phase as f32,
                            free_clock,
                        },
                    );
                }
            }

            let shape = ui::region(
                t,
                Plane::Well,
                guide_line(
                    lfo_preview_points(lfo),
                    source_color(t, "LFO"),
                    t.stroke.regular,
                    false,
                )
                .h(CONTROL * 2.5)
                .w(Len::Pct(100.0))
                .id(format!("{prefix}-curve")),
            );
            let lfo_head = ui::head(
                t,
                Plane::Panel,
                strip_nowrap(
                    t,
                    [
                        handle,
                        ui::text(t, lfo_name, TextSize::Caption, TextTone::Primary),
                        pick.el,
                    ],
                ),
                ui::across(t, [free_r.el, del_r.el]),
            );
            let lfo_fields = ui::fields(t, CONTROL * 4.0, vec![rate_r.el, fade_r.el, phase_r.el]);
            lfo_cards.push(
                ui::region(t, Plane::Panel, ui::down(t, [lfo_head, shape, lfo_fields]))
                    .grow(1.0)
                    .shrink(1.0)
                    .basis(CONTROL * 13.0)
                    .min_w(0),
            );
        }
        sections.push(strip(t, lfo_cards).align(Align::Stretch).pad(SPACE));
    }

    // Active Modulation Routes (breathable `ui::fields`, ZERO truncation)
    let mut route_bars: Vec<El> = Vec::new();
    for r in snap.mod_routes.iter().filter(|r| r.group == g.index) {
        let mut depth = f64::from(r.depth);
        let resp = ui::param(
            ui,
            t,
            ParamKind::Bar,
            &mut ScalarValue::new(
                format!("ed-{part}-sf-mtx-{}-r-{}-depth", g.index, r.index),
                &mut depth,
                -1.0..=1.0,
            )
            .label(format!("{} to {}", r.source, r.target))
            .default(0.0)
            .bipolar(true)
            .format(|v| format!("{:+.0}%", v * 100.0))
            .parse(|s| leading_number(s).map(|n| n / 100.0))
            .widest_text("+100%"),
            None,
        );
        if resp.changed {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 30, g.index, r.index),
                EditOp::SetModRouteDepth {
                    group: g.index,
                    route: r.index,
                    depth: depth as f32,
                },
            );
        }
        route_bars.push(resp.el);
    }
    if !route_bars.is_empty() {
        sections.push(ui::fields(t, CONTROL * 9.0, route_bars));
    }

    // Expandable full `mod_dock::view` inside a bounded scroll viewport (auto-adopts W12-3!)
    if local.full_mod_dock_open {
        let dock_el = mod_dock::view(ui, t, snap, part, selection, state, out)
            .max_h(CONTROL * 14.0)
            .scroll_y()
            .id(format!("ed-{part}-sf-mod-dock-scroll"));
        sections.push(block_of(t, [dock_el]).align(Align::Stretch));
    }

    ui::section(t, "Modulators", header_end, ui::down(t, sections))
}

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

/// One cycle as the engine plays it. Uses live MSEG knots when present; a random wave has no cycle,
/// so it draws a sample of its kind.
fn lfo_preview_points(lfo: &kontra_protocol::edit::EditorLfo) -> Arc<[(f32, f32)]> {
    const STEPS: u32 = 96;
    let use_curve = !is_shapeless(lfo.wave) && lfo.curve.len() >= 2;
    (0..=STEPS)
        .map(|i| {
            let x = i as f32 / STEPS as f32;
            let at = x.min(1.0 - f32::EPSILON);
            let value = if use_curve {
                lfo_curve_value(&lfo.curve, lfo.phase, at)
            } else {
                lfo_value(lfo.wave, lfo.phase, at)
            }
            .unwrap_or_else(|| random_sample(lfo.wave, x));
            (x, 0.5 - value * 0.44)
        })
        .collect()
}
