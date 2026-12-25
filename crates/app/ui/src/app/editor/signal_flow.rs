//! The `Setup` tab: `Plane::Panel` (`#262626`) modules separated by crisp 1 px seams over
//! `Plane::Stage` (`#111111`).
//!
//! Path and master line, then `Amplifier | Insert FX` side by side, the selected effect's own
//! band (with machined hero `ui::dial` only on Filter `Cutoff / Resonance / Mix` and a recessed
//! `Plane::Well` response curve), the envelope with its `A H D S R` vertical rail left of its
//! `Plane::Well` curve, then `LFO | Modulation`.

use std::sync::Arc;

use kontra_design::ui::{self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, HAIR, Icon, KnobSize, SPACE, activated};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorEnvelope, EditorGroup, EditorPillar, EditorRack,
    EditorSelection, EditorSnapshot,
};
use morf::geometry::{Point, Rect as GeomRect};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Face, ScalarValue, Taper, Tokens, Tone, Type, Value, dot, label};
use morf_kit_controls::{SignalGlyph, signal_glyph};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, PointSpec, SegmentMode};
use morf_kit_data::{ResponsePlotCanvas, curve_filled, guide_line, response_plot_canvas};
use morf_kit_mod::{
    ModBadgeAction, ModDepthBadge, ModPolarity, format_depth_percent, mod_depth_badge,
};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, separator};

use super::super::Action;
use super::fx_chain;
use super::modulation::{LFO_SHAPES, is_shapeless, lfo_curve_value, lfo_value, random_sample};
use super::widgets::{
    WorkbenchTab, WorkbenchUiState, drag_tx_id, emit_edit, format_pan, hash_val, is_q,
    mod_ring_for_target, selected_group, source_color, source_slot, strongest_mod_route,
    target_groups,
};
use super::{columns, frame_menu, grid, mod_reach};

const QUICK_EFFECTS: [&str; 12] = [
    "LP Filter",
    "HP Filter",
    "BP Filter",
    "Solid EQ",
    "Compressor",
    "Limiter",
    "Tape Saturator",
    "Tube Amp",
    "Chorus",
    "Delay",
    "Convolution Reverb",
    "Stereo Modeler",
];

#[derive(Debug, Clone)]
enum QuickFxChoice {
    Insert(String),
    Clear,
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

/// Parses a number with optional unit scaling (`s` / `k` / `kHz` => ×1000).
fn leading_number(text: &str) -> Option<f64> {
    let text = text.trim();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(end);
    let scale = match unit.trim() {
        "s" | "k" | "kHz" => 1000.0,
        _ => 1.0,
    };
    number.parse::<f64>().ok().map(|n| n * scale)
}

fn shown_scale(readout: &str, val: f64) -> Option<f64> {
    let scale = if readout.ends_with('%') {
        100.0
    } else if readout.ends_with('\u{b0}') {
        360.0
    } else {
        1.0
    };
    leading_number(readout)
        .is_some_and(|n| (n - val * scale).abs() < 0.6_f64.min(0.06 * scale))
        .then_some(scale)
}

fn is_spoken(name: &str, readout: &str) -> bool {
    if is_q(name) {
        return true;
    }
    let unit = readout.trim_start_matches(|c: char| !c.is_alphabetic() && c != '\u{b0}');
    matches!(
        unit,
        "ms" | "s" | "Hz" | "kHz" | "st" | "ct" | "x" | "\u{b0}"
    )
}

/// Machined hero dial only on Filter `Cutoff / Resonance / Mix`.
fn is_filter_hero(name: &str) -> bool {
    ["cutoff", "resonance", "mix"]
        .iter()
        .any(|hero| name.eq_ignore_ascii_case(hero))
}

fn dial_row(t: &Tokens, dials: impl IntoIterator<Item = El>) -> El {
    let shares = dials
        .into_iter()
        .map(|d| row![d].justify(Justify::Center).flex(1.0).min_w(0));
    row(shares)
        .align(Align::Center)
        .pad((t.space.s, t.space.s))
        .shrink(0)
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
    // A bus is selected: its own controls, and no group's.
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
        return ui::down(t, bands);
    }
    let Some(g) = active_group else {
        bands.push(ui::head(
            t,
            Plane::Panel,
            ui::text(t, "No groups", TextSize::Caption, TextTone::Secondary),
            row([]),
        ));
        return ui::down(t, bands);
    };
    let targets = target_groups(snap, selection.edit_all_groups, g.index);

    let amp = amplifier(ui, t, snap, part, g, &targets, out);
    let (fx, detail, picker) = insert_fx(ui, t, snap, part, part_u8, g, selection, state, out);
    bands.push(columns(t, [amp, fx]));
    bands.extend(detail);
    bands.push(envelope(ui, t, snap, part, g, &targets, state, out));
    let lfo = lfos(ui, t, part, g, &targets, out);
    let routes = mod_routes(ui, t, snap, part, g.index, out);
    bands.push(columns(t, [lfo, routes]));
    bands.push(spacer());

    stack![ui::down(t, bands).w(Len::Pct(100.0)), picker]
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
            ui::text(t, "›", TextSize::Caption, TextTone::Secondary),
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
        // A group plays into its bus; it is not inside it.
        crumbs.extend([
            ui::text(t, "›", TextSize::Caption, TextTone::Secondary),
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
        ParamKind::Bar,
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
    ui::region(t, Plane::Panel, columns(t, [vol_r.el, pan_r.el, tune_r.el]))
}

#[allow(clippy::too_many_lines)]
fn amplifier(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    g: &EditorGroup,
    targets: &[usize],
    out: &mut Vec<Action>,
) -> El {
    // S stands left of M, always.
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

    let prefix = format!("ed-{part}-sf-grp-{}", g.index);
    let ring = |key: &str| mod_ring_for_target(t, snap, g.index, key);

    let mut vol = f64::from(g.volume_db);
    let vol_r = {
        let mut vol_v = ScalarValue::new(format!("{prefix}-vol"), &mut vol, -60.0..=12.0)
            .label("Volume")
            .default(0.0)
            .unit(" dB")
            .format(|v| format!("{v:+.1} dB"))
            .widest_text("-60.0 dB");
        let reach = mod_reach(vol_v.norm(), ring("vol"));
        ui::param(ui, t, ParamKind::Bar, &mut vol_v, reach)
    };

    let mut pan = f64::from(g.pan);
    let pan_r = {
        let mut pan_v = ScalarValue::new(format!("{prefix}-pan"), &mut pan, -1.0..=1.0)
            .label("Pan")
            .default(0.0)
            .bipolar(true)
            .format(format_pan)
            .no_parse()
            .widest_text("L100");
        let reach = mod_reach(pan_v.norm(), ring("pan"));
        ui::param(ui, t, ParamKind::Bar, &mut pan_v, reach)
    };

    let mut tune = f64::from(g.tune_semitones);
    let tune_r = {
        let mut tune_v = ScalarValue::new(format!("{prefix}-tune"), &mut tune, -24.0..=24.0)
            .label("Tune")
            .default(0.0)
            .unit(" st")
            .format(|v| format!("{v:+.1} st"))
            .widest_text("-24.0 st");
        let reach = mod_reach(tune_v.norm(), ring("pitch").or_else(|| ring("tune")));
        ui::param(ui, t, ParamKind::Box, &mut tune_v, reach)
    };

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
    let spd_r = {
        let mut spd_v = ScalarValue::new(format!("{prefix}-spd"), &mut speed, 0.25..=4.0)
            .label("Speed")
            .default(1.0)
            .unit("x")
            .format(|v| format!("{v:.2}x"))
            .widest_text("4.00x");
        let reach = mod_reach(spd_v.norm(), ring("speed"));
        ui::param(ui, t, ParamKind::Box, &mut spd_v, reach)
    };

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
    let output = ui::region(
        t,
        Plane::Well,
        strip_nowrap(
            t,
            [
                ui::text(t, "Output", TextSize::Caption, TextTone::Secondary),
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

    let head = ui::head(
        t,
        Plane::Panel,
        ui::text(t, "Amplifier", TextSize::Caption, TextTone::Secondary),
        ui::across(
            t,
            [solo_r.el, mute_r.el, purge_r.el.tip("Purge group samples")],
        ),
    );
    let body = grid(
        t,
        vec![vol_r.el, pan_r.el, tune_r.el, kt_r.el, spd_r.el, output],
        2,
    );
    ui::region(t, Plane::Panel, ui::down(t, [head, body]))
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn envelope(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    g: &EditorGroup,
    targets: &[usize],
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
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

    // `curve_filled` has y = 0.0 at TOP and y = 1.0 at BOTTOM; invert model amplitude `0..=1`
    // with vertical headroom (`0.06..=0.94`) so peaks and floor stay crisp and right-side-up.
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
        .control(A11y::new("Envelope", "slider"));
    let note_off = guide_line(
        Arc::from([(note_off_x, 0.0), (note_off_x, 1.0)]),
        t.tone(Tone::Dim),
        t.stroke.hairline,
        true,
    )
    .pass_through();

    let prefix = format!("ed-{part}-sf-env-{}", g.index);
    let ring = |key: &str| mod_ring_for_target(t, snap, g.index, key);

    let mut a = f64::from(env.attack_ms);
    let a_r = {
        let mut a_v = ScalarValue::new(format!("{prefix}-a"), &mut a, 0.0..=5000.0)
            .label("A")
            .description("Attack")
            .default(5.0)
            .taper(Taper::CubeRoot)
            .format(|v| format!("{v:.0} ms"))
            .parse(leading_number)
            .widest_text("5000 ms");
        let reach = mod_reach(a_v.norm(), ring("attack"));
        ui::param(ui, t, ParamKind::Box, &mut a_v, reach)
    };

    let mut h = f64::from(env.hold_ms);
    let h_r = {
        let mut h_v = ScalarValue::new(format!("{prefix}-h"), &mut h, 0.0..=2000.0)
            .label("H")
            .description("Hold")
            .default(0.0)
            .taper(Taper::CubeRoot)
            .format(|v| format!("{v:.0} ms"))
            .parse(leading_number)
            .widest_text("2000 ms");
        let reach = mod_reach(h_v.norm(), ring("hold"));
        ui::param(ui, t, ParamKind::Box, &mut h_v, reach)
    };

    let mut d = f64::from(env.decay_ms);
    let d_r = {
        let mut d_v = ScalarValue::new(format!("{prefix}-d"), &mut d, 0.0..=5000.0)
            .label("D")
            .description("Decay")
            .default(250.0)
            .taper(Taper::CubeRoot)
            .format(|v| format!("{v:.0} ms"))
            .parse(leading_number)
            .widest_text("5000 ms");
        let reach = mod_reach(d_v.norm(), ring("decay"));
        ui::param(ui, t, ParamKind::Box, &mut d_v, reach)
    };

    let mut s = f64::from(env.sustain);
    let s_r = {
        let mut s_v = ScalarValue::new(format!("{prefix}-s"), &mut s, 0.0..=1.0)
            .label("S")
            .description("Sustain")
            .default(1.0)
            .format(|v| format!("{:.0}%", v * 100.0))
            .parse(|text| leading_number(text).map(|n| n / 100.0))
            .widest_text("100%");
        let reach = mod_reach(s_v.norm(), ring("sustain"));
        ui::param(ui, t, ParamKind::Box, &mut s_v, reach)
    };

    let mut r = f64::from(env.release_ms);
    let r_r = {
        let mut r_v = ScalarValue::new(format!("{prefix}-r"), &mut r, 0.0..=8000.0)
            .label("R")
            .description("Release")
            .default(150.0)
            .taper(Taper::CubeRoot)
            .format(|v| format!("{v:.0} ms"))
            .parse(leading_number)
            .widest_text("8000 ms");
        let reach = mod_reach(r_v.norm(), ring("release"));
        ui::param(ui, t, ParamKind::Box, &mut r_v, reach)
    };

    let next = if edited.changed {
        Some((curve_to_env(&state.amp_env_model, env), 1))
    } else if a_r.changed || h_r.changed || d_r.changed || s_r.changed || r_r.changed {
        let set = EditorEnvelope {
            attack_ms: a as f32,
            hold_ms: h as f32,
            decay_ms: d.max(1.0) as f32,
            sustain: s as f32,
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

    let head = ui::head(
        t,
        Plane::Panel,
        ui::text(t, "Envelope", TextSize::Caption, TextTone::Secondary),
        row([]),
    );
    let rail_boxes = ui::down(t, [a_r.el, h_r.el, d_r.el, s_r.el, r_r.el]);
    let canvas = stack![env_curve, note_off]
        .h((CONTROL + HAIR) * 5.0)
        .w(Len::Pct(100.0));
    let body = ui::rail(t, CONTROL * 4.5, rail_boxes, canvas);
    ui::region(t, Plane::Panel, ui::down(t, [head, body]))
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
/// inline Filter / EQ slot previews inside the Setup view.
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
        // Default: resonant lowpass filter curve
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

/// The slot bay beside the amplifier, the selected effect's band, and the open picker.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn insert_fx(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    part_u8: u8,
    g: &EditorGroup,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> (El, Option<El>, El) {
    let rack_kind = EditorRack::Group(g.index);
    let scope = EditScope::Rack {
        part: part_u8,
        rack: rack_kind,
    };
    let existing: Vec<&EditorEffectSlot> = snap
        .effects
        .iter()
        .filter(|e| e.rack == rack_kind && !e.empty && !e.kind.is_empty())
        .collect();
    let slots = existing
        .iter()
        .map(|e| usize::from(e.slot) + 1)
        .max()
        .unwrap_or(0)
        .max(8);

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
    let head = ui::head(
        t,
        Plane::Panel,
        ui::text(t, "Insert FX", TextSize::Caption, TextTone::Secondary),
        ui::across(t, [reorder.el, rack.el]),
    );

    // Dragging slots about is the FX tab's own strip, shown in place of the bay.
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
        return (ui::region(t, Plane::Panel, head), Some(strip), spacer());
    }

    let id_prefix = format!("ed-{part}-sf-grpfx-{}", g.index);
    let mut cells: Vec<El> = Vec::with_capacity(slots);
    for idx in 0..slots {
        let slot = u8::try_from(idx).unwrap_or(u8::MAX);
        let slot_id = format!("{id_prefix}-slot-{idx}");
        let entry = existing.iter().copied().find(|e| e.slot == slot);
        if activated(ui, &slot_id) {
            selection.group_fx_slot = slot;
            if entry.is_none() {
                state.fx_picker_target = Some((scope, slot));
                state.fx_picker_open = true;
            }
        }
        let number = ui::num(t, format!("{}", idx + 1), "0");
        let (body, name) = if let Some(fx) = entry {
            let power_id = format!("{slot_id}-byp");
            if activated(ui, &power_id) {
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
            let led = row![dot(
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
            .tip("Power")
            .control(A11y::new(format!("Power, slot {}", idx + 1), "switch"))
            .id(&power_id);
            let lead = strip_nowrap(
                t,
                [
                    number,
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
            )
            .grow(1.0)
            .min_w(0);
            (row![lead, led], format!("Slot {}: {}", idx + 1, fx.kind))
        } else {
            (
                strip_nowrap(
                    t,
                    [
                        number,
                        ui::text(t, "+", TextSize::Caption, TextTone::Secondary),
                    ],
                ),
                format!("Add to slot {}", idx + 1),
            )
        };
        let body = body
            .align(Align::Center)
            // Two rows of slots stand as tall as the amplifier's three of bars.
            .min_h(CONTROL * 1.5)
            .pad((0.0, 0.0, 0.0, SPACE))
            .control(A11y::new(name, "button"))
            .id(&slot_id);
        let selected = entry.is_some() && selection.group_fx_slot == slot;
        cells.push(if selected {
            ui::framed(t, ui::region(t, Plane::Control, body))
        } else {
            body
        });
    }
    let bay = ui::region(t, Plane::Panel, ui::down(t, [head, grid(t, cells, 4)]));

    // The picker opens at the slot it fills, framed on `Plane::Popup`.
    let target = state
        .fx_picker_target
        .filter(|(s, _)| state.fx_picker_open && *s == scope);
    let mut open = target.is_some();
    let anchor = format!("{id_prefix}-slot-{}", target.map_or(0, |(_, slot)| slot));
    let (picker, picked) = action_menu_at(
        ui,
        &ui::menu(t),
        &anchor,
        MenuPlace::default().columns(3),
        &mut open,
        build_quick_fx_menu(snap),
    );
    let picker = frame_menu(t, picker);
    if target.is_some() && !open {
        state.fx_picker_open = false;
    }
    if let (Some(choice), Some((scope, slot))) = (picked, target) {
        let op = match choice {
            QuickFxChoice::Insert(effect_kind) => EditOp::InsertEffect {
                scope,
                slot,
                effect_kind,
            },
            QuickFxChoice::Clear => EditOp::RemoveEffect { scope, slot },
        };
        emit_edit(out, part, 0, op);
        state.fx_picker_open = false;
        state.fx_picker_target = None;
    }

    let detail = existing
        .iter()
        .copied()
        .find(|e| e.slot == selection.group_fx_slot)
        .map(|fx| effect_band(ui, t, snap, part, scope, &id_prefix, fx, state, out));
    (bay, detail, picker)
}

/// Builds an effect's controls using `kontra_design::ui`: machined hero `ui::dial` only on Filter
/// `Cutoff / Resonance / Mix`, and `ui::param` (`Box` or `Bar`) for all remaining parameters.
#[allow(clippy::too_many_arguments)]
fn build_effect_controls(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    id_prefix: &str,
    scope: EditScope,
    fx: &EditorEffectSlot,
    filter_hero_allowed: bool,
    out: &mut Vec<Action>,
) -> (Vec<El>, Vec<El>) {
    let group = match fx.rack {
        EditorRack::Group(group) => Some(group),
        _ => None,
    };
    let (mut dials, mut params) = (Vec::new(), Vec::new());
    for pm in &fx.params {
        let readout = if pm.display.is_empty() {
            format!("{:.0}%", pm.norm * 100.0)
        } else {
            pm.display.clone()
        };
        let hero = filter_hero_allowed && dials.len() < 3 && is_filter_hero(&pm.name);
        let id = Id::from(format!("{id_prefix}-s-{}-p-{}", fx.slot, pm.id));
        let mut val = f64::from(pm.norm);
        let default = f64::from(pm.default_norm);
        let scale = shown_scale(&readout, val);
        let shown_text = readout.clone();
        let r = {
            let mut sv = ScalarValue::new(id, &mut val, 0.0..=1.0)
                .label(pm.name.clone())
                .default(default)
                .format_with(move |_| shown_text.clone());
            sv = if let Some(s) = scale {
                sv.parse_with(move |text| leading_number(text).map(|n| n / s))
            } else {
                sv.no_parse()
            };
            let reach = group
                .and_then(|g| mod_ring_for_target(t, snap, g, &pm.name))
                .and_then(|m| mod_reach(sv.norm(), Some(m)));

            if hero {
                ui::dial(ui, t, KnobSize::Hero, &mut sv, reach)
            } else if is_spoken(&pm.name, &readout) {
                ui::param(ui, t, ParamKind::Box, &mut sv, reach)
            } else {
                ui::param(ui, t, ParamKind::Bar, &mut sv, reach)
            }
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
        let mut el = r.el;
        if hero
            && let Some(g) = group
            && let Some(route) = strongest_mod_route(snap, g, &pm.name)
        {
            let badge_id = format!("{id_prefix}-s-{}-p-{}-modbadge", fx.slot, pm.id);
            let tip = format!(
                "{} to {}: {} (drag depth, right-click remove)",
                route.source,
                route.target,
                format_depth_percent(route.depth, ModPolarity::Bipolar)
            );
            let spec = ModDepthBadge::new(&badge_id, route.depth)
                .polarity(ModPolarity::Bipolar)
                .tone_slot(source_slot(&route.source))
                .tooltip(Some(&tip))
                .a11y_label(&route.source);
            let (badge, action) = mod_depth_badge(ui, t, &spec);
            match action {
                ModBadgeAction::SetDepth(depth) | ModBadgeAction::CommitDepth(depth) => {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 31, g, route.index),
                        EditOp::SetModRouteDepth {
                            group: g,
                            route: route.index,
                            depth,
                        },
                    );
                }
                ModBadgeAction::Remove => {
                    emit_edit(
                        out,
                        part,
                        0,
                        EditOp::RemoveModRoute {
                            group: g,
                            route: route.index,
                        },
                    );
                }
                ModBadgeAction::None | ModBadgeAction::Inspect => {}
            }
            el = strip_nowrap(t, [el, badge]).align(Align::Start).shrink(0);
        }
        if hero { &mut dials } else { &mut params }.push(el);
    }
    (dials, params)
}

/// The selected effect: its response, where it has one, with vertical param rail left of its
/// recessed `Plane::Well` plot and hero dials on Filter `Cutoff / Resonance / Mix`.
#[allow(clippy::too_many_arguments)]
fn effect_band(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    scope: EditScope,
    id_prefix: &str,
    fx: &EditorEffectSlot,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let swap = ui::press(
        ui,
        t,
        format!("{id_prefix}-sel-replace"),
        None,
        "Replace",
        PressTone::Quiet,
    );
    if swap.changed {
        state.fx_picker_target = Some((scope, fx.slot));
        state.fx_picker_open = true;
    }
    let remove = ui::press(
        ui,
        t,
        format!("{id_prefix}-sel-remove"),
        None,
        "Remove",
        PressTone::Danger,
    );
    if remove.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::RemoveEffect {
                scope,
                slot: fx.slot,
            },
        );
    }

    let filter = is_filter_or_eq(&fx.kind);
    let (dials, params) =
        build_effect_controls(ui, t, snap, part, id_prefix, scope, fx, filter, out);

    let mut sections = vec![ui::head(
        t,
        Plane::Panel,
        ui::text(t, &fx.kind, TextSize::Caption, TextTone::Secondary),
        ui::across(t, [swap.el, remove.el]),
    )];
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
        let canvas = response_plot_canvas(spec).h(CONTROL * 3.5).grow(1.0);
        let plot_row = if params.is_empty() {
            ui::region(t, Plane::Well, canvas)
        } else {
            ui::rail(t, CONTROL * 6.0, ui::down(t, params), canvas)
        };
        if dials.is_empty() {
            sections.push(plot_row);
        } else {
            sections.push(columns(t, [plot_row, dial_row(t, dials)]));
        }
    } else if !params.is_empty() {
        sections.push(grid(t, params, 4));
    }
    ui::region(t, Plane::Panel, ui::down(t, sections))
}

fn build_quick_fx_menu(snap: &EditorSnapshot) -> Vec<MenuItem<QuickFxChoice>> {
    let mut rows = vec![heading("Insert")];
    if snap.available_effects.is_empty() {
        for fx in QUICK_EFFECTS {
            rows.push(item(fx, QuickFxChoice::Insert(fx.to_owned())));
        }
    } else {
        for fx in &snap.available_effects {
            rows.push(item(fx.clone(), QuickFxChoice::Insert(fx.clone())));
        }
    }
    rows.push(separator());
    rows.push(item("Clear", QuickFxChoice::Clear));
    rows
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

#[allow(clippy::too_many_lines)]
fn lfos(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    g: &EditorGroup,
    targets: &[usize],
    out: &mut Vec<Action>,
) -> El {
    let add = ui::press(
        ui,
        t,
        format!("ed-{part}-sf-lfo-add-{}", g.index),
        Some(Icon::Plus),
        "Add LFO",
        PressTone::Quiet,
    );
    if add.changed {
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
    let mut rows = vec![ui::head(
        t,
        Plane::Panel,
        ui::text(t, "LFO", TextSize::Caption, TextTone::Secondary),
        add.el,
    )];
    for lfo in &g.lfos {
        let prefix = format!("ed-{part}-sf-lfo-{}-{}", g.index, lfo.index);
        // A drawn curve (`wave = 8`) or `Smooth Rnd` (`wave = 9`) stands last under its own name
        // and stays what it is until another shape is picked.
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
            if wave_changed || rate_r.changed || fade_r.changed || phase_r.changed || free_r.changed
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
        let shape = guide_line(
            lfo_preview_points(lfo),
            source_color(t, "LFO"),
            t.stroke.regular,
            false,
        )
        .h((CONTROL + HAIR) * 3.0);
        rows.push(ui::head(
            t,
            Plane::Panel,
            strip_nowrap(t, [ui::num(t, format!("{}", lfo.index + 1), "0"), pick.el]),
            ui::across(t, [free_r.el, del_r.el]),
        ));
        rows.push(ui::rail(
            t,
            CONTROL * 6.0,
            ui::down(t, [rate_r.el, fade_r.el, phase_r.el]),
            shape,
        ));
    }
    ui::region(t, Plane::Panel, ui::down(t, rows))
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

fn mod_routes(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    grp: usize,
    out: &mut Vec<Action>,
) -> El {
    let mut bars: Vec<El> = Vec::new();
    for r in snap.mod_routes.iter().filter(|r| r.group == grp) {
        let mut depth = f64::from(r.depth);
        let resp = ui::param(
            ui,
            t,
            ParamKind::Bar,
            &mut ScalarValue::new(
                format!("ed-{part}-sf-mtx-{grp}-r-{}-depth", r.index),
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
                drag_tx_id(part, 30, grp, r.index),
                EditOp::SetModRouteDepth {
                    group: grp,
                    route: r.index,
                    depth: depth as f32,
                },
            );
        }
        bars.push(resp.el);
    }
    let head = ui::head(
        t,
        Plane::Panel,
        ui::text(t, "Modulation", TextSize::Caption, TextTone::Secondary),
        ui::num(t, format!("{}", bars.len()), "00"),
    );
    let mut sections = vec![head];
    if !bars.is_empty() {
        sections.push(ui::down(t, bars));
    }
    ui::region(t, Plane::Panel, ui::down(t, sections))
}
