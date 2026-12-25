//! The `Setup` tab: one flush panel split by hairlines.
//!
//! Path and master line, then `Amplifier | Insert FX` side by side, the selected effect's own
//! band, the envelope with its stages in a rail left of its curve, then `LFO | Modulation`.
//! Every value shows once, inside the control that sets it.

use std::sync::Arc;

use kontra_design::{hhair, htight, tally};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorEnvelope, EditorGroup, EditorPillar, EditorRack,
    EditorSelection, EditorSnapshot,
};
use morf::geometry::{Point, Rect as GeomRect};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Role, Tokens, Tone, Type, activated, dot, label, rule};
use morf_kit_controls::{SignalGlyph, ToggleStyle, signal_glyph};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, PointSpec, SegmentMode};
use morf_kit_data::{ResponsePlotCanvas, curve_filled, guide_line, response_plot_canvas};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, separator};

use super::super::Action;
use super::fx_chain;
use super::mapping_wave::mono;
use super::modulation::{LFO_SHAPES, is_shapeless, lfo_curve_value, lfo_value, random_sample};
use super::widgets::{
    WorkbenchTab, WorkbenchUiState, band, beside_rail, cell_grid, columns, drag_tx_id,
    effect_controls, emit_edit, format_pan, hash_val, kit_bar, kit_btn_add, kit_btn_danger,
    kit_btn_ghost, kit_toggle, line, mod_ring_for_target, param_rail, picked, plane, scalar_box,
    scalar_box_tapered, selected_group, source_color, stacked, target_groups, title,
};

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
        return ruled(t, bands);
    }
    let Some(g) = active_group else {
        bands.push(line(t, [title(t, "No groups")], []));
        return ruled(t, bands);
    };
    let targets = target_groups(snap, selection.edit_all_groups, g.index);

    let amp = amplifier(ui, t, snap, part, g, &targets, out);
    let (fx, detail, picker) = insert_fx(ui, t, snap, part, part_u8, g, selection, state, out);
    bands.push(columns([amp, fx]));
    bands.extend(detail);
    bands.push(envelope(ui, t, snap, part, g, &targets, state, out));
    let lfo = lfos(ui, t, part, g, &targets, out);
    let routes = mod_routes(ui, t, snap, part, g.index, out);
    bands.push(columns([lfo, routes]));
    bands.push(spacer());

    stack![ruled(t, bands).w(Len::Pct(100.0)), picker]
}

/// `bands` one under the other, a hairline between each two.
fn ruled(t: &Tokens, bands: Vec<El>) -> El {
    let mut out = Vec::with_capacity(bands.len() * 2);
    for band in bands {
        if !out.is_empty() {
            out.push(rule(t));
        }
        out.push(band);
    }
    stacked(out)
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
    let (inst_btn, inst_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-sf-bc-inst"), inst_name);
    if inst_hit {
        selection.scope = EditScope::Part(part_u8);
    }
    let mut crumbs: Vec<El> = vec![inst_btn];
    let here = |name: &str| {
        let name = label(t, name).ty(Type::Label).tone(Tone::Ink).el();
        row![name.lines(1).min_w(0)].min_w(0).pad((t.space.s, 0.0))
    };
    let named = |bus: usize| {
        let bus = snap.buses.iter().find(|b| b.index == bus);
        bus.map_or("Main", |b| b.name.as_str())
    };
    if let Some(bus) = bus {
        crumbs.extend([title(t, "›"), here(named(bus))]);
    } else if let Some(g) = active_group {
        let (bus_btn, bus_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-sf-bc-bus"), named(g.bus));
        if bus_hit {
            selection.scope = EditScope::Bus {
                part: part_u8,
                bus: g.bus,
            };
            selection.active_rack = EditorRack::Bus(g.bus);
        }
        // A group plays into its bus; it is not inside it.
        crumbs.extend([
            title(t, "›"),
            here(&g.name),
            mono(t, "→", Tone::Dim),
            bus_btn,
        ]);
    }
    let (master_btn, master_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-sf-inst-toggle"),
        "Master",
        state.setup_master_open,
        ToggleStyle::neutral(),
    );
    if master_hit {
        state.setup_master_open = !state.setup_master_open;
    }
    band(t, [hhair(crumbs)], [master_btn])
}

fn master_bars(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    out: &mut Vec<Action>,
) -> El {
    let (vol, pan, tune) = (
        f64::from(snap.instrument_volume_db),
        f64::from(snap.instrument_pan),
        f64::from(snap.instrument_tune_semitones),
    );
    let prefix = format!("ed-{part}-sf-inst");
    let (vol_el, vol, c0) = kit_bar(
        ui,
        t,
        format!("{prefix}-vol"),
        "Volume",
        vol,
        (-60.0, 12.0, 0.0),
        &format!("{vol:+.1} dB"),
        None,
    );
    let (pan_el, pan, c1) = kit_bar(
        ui,
        t,
        format!("{prefix}-pan"),
        "Pan",
        pan,
        (-1.0, 1.0, 0.0),
        &format_pan(pan),
        None,
    );
    let (tune_el, tune, c2) = scalar_box(
        ui,
        t,
        format!("{prefix}-tune"),
        ("Tune", "Tune"),
        tune,
        (-24.0, 24.0, 0.0),
        &format!("{tune:+.1} st"),
        None,
    );
    if c0 || c1 || c2 {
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
    columns([vol_el, pan_el, tune_el])
}

fn amplifier(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    g: &EditorGroup,
    targets: &[usize],
    out: &mut Vec<Action>,
) -> El {
    let (mute_el, mute_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-sf-grp-{}-m", g.index),
        "M",
        g.muted,
        ToggleStyle::latch(Tone::Warning),
    );
    if mute_hit {
        for &gid in targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupMute {
                    group: gid,
                    muted: !g.muted,
                },
            );
        }
    }
    let (solo_el, solo_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-sf-grp-{}-s", g.index),
        "S",
        g.solo,
        ToggleStyle::latch(Tone::Accent),
    );
    if solo_hit {
        for &gid in targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupSolo {
                    group: gid,
                    solo: !g.solo,
                },
            );
        }
    }
    let (purge_el, purge_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-sf-grp-{}-p", g.index),
        "P",
        g.purged,
        ToggleStyle::neutral(),
    );
    if purge_hit {
        for &gid in targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupPurged {
                    group: gid,
                    purged: !g.purged,
                },
            );
        }
    }

    let prefix = format!("ed-{part}-sf-grp-{}", g.index);
    let ring = |key: &str| mod_ring_for_target(t, snap, g.index, key);
    let (vol_el, vol, vol_chg) = kit_bar(
        ui,
        t,
        format!("{prefix}-vol"),
        "Volume",
        f64::from(g.volume_db),
        (-60.0, 12.0, 0.0),
        &format!("{:+.1} dB", g.volume_db),
        ring("vol"),
    );
    let (pan_el, pan, pan_chg) = kit_bar(
        ui,
        t,
        format!("{prefix}-pan"),
        "Pan",
        f64::from(g.pan),
        (-1.0, 1.0, 0.0),
        &format_pan(f64::from(g.pan)),
        ring("pan"),
    );
    let (tune_el, tune, tune_chg) = scalar_box(
        ui,
        t,
        format!("{prefix}-tune"),
        ("Tune", "Tune"),
        f64::from(g.tune_semitones),
        (-24.0, 24.0, 0.0),
        &format!("{:+.1} st", g.tune_semitones),
        ring("pitch").or_else(|| ring("tune")),
    );
    if vol_chg || pan_chg || tune_chg {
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

    let (kt_el, keytrack, kt_chg) = kit_bar(
        ui,
        t,
        format!("{prefix}-kt"),
        "Keytrack",
        f64::from(g.keytrack),
        (0.0, 2.0, 1.0),
        &format!("{:.0}%", g.keytrack * 100.0),
        None,
    );
    let (spd_el, speed, spd_chg) = scalar_box(
        ui,
        t,
        format!("{prefix}-spd"),
        ("Speed", "Speed"),
        f64::from(g.speed),
        (0.25, 4.0, 1.0),
        &format!("{:.2}x", g.speed),
        ring("speed"),
    );
    let bus_refs: Vec<&str> = if snap.buses.is_empty() {
        vec!["Main"]
    } else {
        snap.buses.iter().map(|b| b.name.as_str()).collect()
    };
    let mut bus = g.bus.min(bus_refs.len().saturating_sub(1));
    let bus_r = morf_kit_overlay::select(ui, t, &format!("{prefix}-bus"), &mut bus, &bus_refs);
    let output = plane(
        t,
        Role::Inset,
        strip_nowrap(t, [title(t, "Output"), bus_r.el.grow(1.0).min_w(0)])
            .pad((0.0, 0.0, 0.0, t.space.s)),
    );
    if kt_chg || spd_chg || bus_r.changed {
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

    stacked([
        band(
            t,
            [title(t, "Amplifier")],
            [hhair([mute_el, solo_el, purge_el])],
        ),
        rule(t),
        cell_grid(t, vec![vol_el, pan_el, tune_el, kt_el, spd_el, output], 2),
    ])
}

#[allow(clippy::too_many_arguments)]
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
    let mut time = |slug: &str, name: &str, ms: f32, hi: f64, default: f64, key: &str| {
        scalar_box_tapered(
            ui,
            t,
            format!("{prefix}-{slug}"),
            (&name[..1], name),
            f64::from(ms),
            (hi, default),
            &format!("{ms:.0} ms"),
            ring(key),
        )
    };
    let (a_el, a, a_chg) = time("a", "Attack", env.attack_ms, 5000.0, 5.0, "attack");
    let (h_el, h, h_chg) = time("h", "Hold", env.hold_ms, 2000.0, 0.0, "hold");
    let (d_el, d, d_chg) = time("d", "Decay", env.decay_ms, 5000.0, 250.0, "decay");
    let (r_el, r, r_chg) = time("r", "Release", env.release_ms, 8000.0, 150.0, "release");
    let (s_el, s, s_chg) = scalar_box(
        ui,
        t,
        format!("{prefix}-s"),
        ("S", "Sustain"),
        f64::from(env.sustain),
        (0.0, 1.0, 1.0),
        &format!("{:.0}%", env.sustain * 100.0),
        ring("sustain"),
    );

    let next = if edited.changed {
        Some((curve_to_env(&state.amp_env_model, env), 1))
    } else if a_chg || h_chg || d_chg || s_chg || r_chg {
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

    let plot = plane(
        t,
        Role::Inset,
        stack![env_curve, note_off]
            .h((t.size.control + t.stroke.hairline) * 5.0)
            .w(Len::Pct(100.0)),
    );
    stacked([
        band(t, [title(t, "Envelope")], []),
        rule(t),
        beside_rail(param_rail(t, false, [a_el, h_el, d_el, s_el, r_el]), plot),
    ])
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
/// inline Filter / EQ slot previews inside the KODA Setup view.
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

    let (reorder_btn, reorder_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-sf-fx-reorder"),
        "Move",
        state.setup_fx_reorder_mode,
        ToggleStyle::neutral(),
    );
    if reorder_hit {
        state.setup_fx_reorder_mode = !state.setup_fx_reorder_mode;
    }
    let (rack_btn, rack_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-sf-fx-open-rack"), "Rack");
    if rack_hit {
        selection.active_rack = rack_kind;
        selection.pillar = EditorPillar::Processing;
        state.sub_tab = WorkbenchTab::FxBuses;
        state.last_pillar = EditorPillar::Processing;
    }
    let head = band(t, [title(t, "Insert FX")], [hhair([reorder_btn, rack_btn])]);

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
        return (stacked([head, rule(t)]), Some(strip), spacer());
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
        let number = tally(format!("{}", idx + 1), "0", Tone::Dim);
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
            let ink = if fx.bypassed { Tone::Dim } else { Tone::Ink };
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
            .size(t.size.control, t.size.control)
            .shrink(0)
            .tip("Power")
            .control(A11y::new(format!("Power, slot {}", idx + 1), "switch"))
            .id(&power_id);
            let lead = htight([
                number,
                signal_glyph(t, fx_signal_glyph(&fx.kind), level, !fx.bypassed)
                    .size(t.size.icon, t.size.icon)
                    .shrink(0),
                label(t, &fx.kind)
                    .ty(Type::Caption)
                    .tone(ink)
                    .el()
                    .lines(1)
                    .min_w(0),
            ])
            .grow(1.0)
            .min_w(0);
            (row![lead, led], format!("Slot {}: {}", idx + 1, fx.kind))
        } else {
            (
                strip_nowrap(t, [number, title(t, "+")]),
                format!("Add to slot {}", idx + 1),
            )
        };
        let body = body
            .align(Align::Center)
            // Two rows of slots stand as tall as the amplifier's three of bars.
            .min_h(t.size.control * 1.5)
            .pad((0.0, 0.0, 0.0, t.space.m))
            .control(A11y::new(name, "button"))
            .id(&slot_id);
        let selected = entry.is_some() && selection.group_fx_slot == slot;
        cells.push(if selected { picked(body) } else { body });
    }
    let bay = stacked([head, rule(t), cell_grid(t, cells, 4)]);

    // The picker opens at the slot it fills.
    let target = state
        .fx_picker_target
        .filter(|(s, _)| state.fx_picker_open && *s == scope);
    let mut open = target.is_some();
    let anchor = format!("{id_prefix}-slot-{}", target.map_or(0, |(_, slot)| slot));
    let (picker, picked) = action_menu_at(
        ui,
        t,
        &anchor,
        MenuPlace::default().columns(3),
        &mut open,
        build_quick_fx_menu(snap),
    );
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

/// The selected effect: its response, where it has one, beside its parameters.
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
    let (swap_btn, swap_hit) = kit_btn_ghost(ui, t, format!("{id_prefix}-sel-replace"), "Replace");
    if swap_hit {
        state.fx_picker_target = Some((scope, fx.slot));
        state.fx_picker_open = true;
    }
    let (remove_btn, remove_hit) =
        kit_btn_danger(ui, t, format!("{id_prefix}-sel-remove"), "Remove");
    if remove_hit {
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

    let (knobs, bars) = effect_controls(ui, t, snap, part, id_prefix, scope, fx, out);
    let has_controls = knobs.is_some() || !bars.is_empty();
    let controls = |across: usize| {
        let bars = (!bars.is_empty()).then(|| cell_grid(t, bars, across));
        ruled(t, knobs.into_iter().chain(bars).collect())
    };

    let mut parts = vec![
        band(t, [title(t, &fx.kind)], [hhair([swap_btn, remove_btn])]),
        rule(t),
    ];
    if is_filter_or_eq(&fx.kind) {
        let pts = filter_eq_response_curve(fx);
        let ink = t.tone(if fx.bypassed { Tone::Dim } else { Tone::Accent });
        let spec = ResponsePlotCanvas::from_tokens(t)
            .plot_ink(ink)
            .edge_color(ink)
            .reduction(vec![pts.clone()])
            .curve(pts)
            .grid(vec![0.25, 0.5, 0.75], vec![0.2, 0.4, 0.6, 0.8])
            .zero(0.5);
        let plot = plane(
            t,
            Role::Inset,
            stacked([response_plot_canvas(spec).h(t.size.control * 3.0).grow(1.0)]),
        );
        parts.push(if has_controls {
            columns([plot, controls(1)])
        } else {
            plot
        });
    } else if has_controls {
        parts.push(controls(4));
    }
    stacked(parts)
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

fn lfos(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    g: &EditorGroup,
    targets: &[usize],
    out: &mut Vec<Action>,
) -> El {
    let (add_el, add_hit) = kit_btn_add(ui, t, format!("ed-{part}-sf-lfo-add-{}", g.index), "LFO");
    if add_hit {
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
    let mut rows = vec![band(t, [title(t, "LFO")], [add_el])];
    for lfo in &g.lfos {
        let prefix = format!("ed-{part}-sf-lfo-{}-{}", g.index, lfo.index);
        // A drawn curve or an imported shape stands last, under its own name, and stays what it is
        // until another shape is picked.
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
        let pick = morf_kit_overlay::select(ui, t, &format!("{prefix}-wave"), &mut at, &names);
        let wave_changed = pick.changed;
        let wave = LFO_SHAPES.get(at).map_or(lfo.wave, |&(_, code)| code);
        let (rate_el, rate, rate_chg) = scalar_box(
            ui,
            t,
            format!("{prefix}-rate"),
            ("Rate", "Rate"),
            f64::from(lfo.rate_hz),
            (0.05, 20.0, 2.0),
            &format!("{:.2} Hz", lfo.rate_hz),
            None,
        );
        let (fade_el, fade, fade_chg) = scalar_box_tapered(
            ui,
            t,
            format!("{prefix}-fade"),
            ("Fade", "Fade"),
            f64::from(lfo.fade_ms),
            (3000.0, 0.0),
            &format!("{:.0} ms", lfo.fade_ms),
            None,
        );
        let (phase_el, phase, phase_chg) = scalar_box(
            ui,
            t,
            format!("{prefix}-phase"),
            ("Phase", "Phase"),
            f64::from(lfo.phase),
            (0.0, 1.0, 0.0),
            &format!("{:.0}°", lfo.phase * 360.0),
            None,
        );
        let (free_el, free_hit) = kit_toggle(
            ui,
            t,
            format!("{prefix}-free"),
            if lfo.free_clock { "Free" } else { "Sync" },
            lfo.free_clock,
            ToggleStyle::neutral(),
        );
        let (del_el, del_hit) = kit_btn_danger(ui, t, format!("{prefix}-del"), "×");
        for &gid in targets {
            if del_hit {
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
            if wave_changed || rate_chg || fade_chg || phase_chg || free_hit {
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
                        free_clock: lfo.free_clock != free_hit,
                    },
                );
            }
        }
        let shape = plane(
            t,
            Role::Inset,
            stacked([guide_line(
                lfo_preview_points(lfo),
                source_color(t, "LFO"),
                t.stroke.regular,
                false,
            )
            .h((t.size.control + t.stroke.hairline) * 3.0)
            .grow(1.0)]),
        );
        rows.extend([
            rule(t),
            line(
                t,
                [tally(format!("{}", lfo.index + 1), "0", Tone::Dim), pick.el],
                [hhair([free_el, del_el])],
            ),
            rule(t),
            beside_rail(param_rail(t, true, [rate_el, fade_el, phase_el]), shape),
        ]);
    }
    stacked(rows)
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
        let (el, depth, changed) = kit_bar(
            ui,
            t,
            format!("ed-{part}-sf-mtx-{grp}-r-{}-depth", r.index),
            &format!("{} to {}", r.source, r.target),
            f64::from(r.depth),
            (-1.0, 1.0, 0.0),
            &format!("{:+.0}%", r.depth * 100.0),
            None,
        );
        if changed {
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
        bars.push(el);
    }
    let count = tally(format!("{}", bars.len()), "00", Tone::Dim);
    stacked([
        band(t, [title(t, "Modulation")], [count]),
        rule(t),
        cell_grid(t, bars, 1),
    ])
}
