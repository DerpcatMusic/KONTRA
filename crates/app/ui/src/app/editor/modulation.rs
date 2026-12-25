//! Modulation: the routes on top, what drives them below.
//!
//! The matrix has one line per route, read left to right: source, amount, destination. Beside it is
//! the response curve of the picked route. Under both, the destinations stand in a row above the
//! dock of modulators, so a route is one short pull from a modulator up onto its destination.
//!
//! Colour says what kind of modulator it is and nothing else: LFOs, envelopes, and ink for what is
//! played.

use std::sync::Arc;

use kontra_design::{ScalarVal as EditorVal, a11y_button, rule, seam, vhair};
use kontra_protocol::edit::{
    EditOp, EditorCurveKnot, EditorEnvelope, EditorLfo, EditorModRoute, EditorSelection,
    EditorSnapshot,
};
use morf::geometry::{Point, Rect as GeomRect};
use morf::prelude::*;
use morf_kit::container::{strip_nowrap, well};
use morf_kit::{
    Emphasis, ModReach, Role, Skin, Space, Tokens, Tone, Type, activated, label, plate,
};
use morf_kit_controls::{ControlSize, bar_slider, segmented};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, PointSpec, SegmentMode};
use morf_kit_data::{ResponsePlotCanvas, guide_line, nodes};
use morf_kit_mod::{
    CablePreview, ModBadgeAction, ModDepthBadge, ModPolarity, cable_overlay, format_depth_percent,
    mod_depth_badge,
};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, separator};

use super::super::Action;
use super::mapping_wave::mono;
use super::widgets::{
    LfoCurveState, WorkbenchUiState, beside_rail, drag_tx_id, emit_edit, hash_val, kit_btn_danger,
    kit_btn_ghost, kit_btn_soft, no_group, param_rail, plane, scalar_box, scalar_box_tapered,
    selected_group, source_color, source_slot, target_groups,
};
use crate::kit::{self, Icon};
use crate::theme::{HAIR, MICRO, TIGHT, secondary};

const MOD_SOURCES: [&str; 9] = [
    "LFO 1",
    "LFO 2",
    "Amp Env",
    "Velocity",
    "Mod Wheel (CC1)",
    "Aftertouch",
    "Key Position",
    "MPE Slide (CC74)",
    "Random",
];
/// The first of [`MOD_SOURCES`] without an editor of its own.
const FIRST_PLAYED: usize = 3;
const MAX_LFOS: usize = 4;

const MOD_TARGETS: [&str; 8] = [
    "Volume",
    "Pan",
    "Pitch",
    "Filter Cutoff",
    "Filter Resonance",
    "Sample Start",
    "Attack Time",
    "LFO Rate",
];

/// The fewest and the most lines the matrix takes before it scrolls.
const MATRIX_LINES: (usize, usize) = (9, 14);
/// The lines around a dock card's curve: destinations, headers and values.
const DOCK_LINES: f32 = 6.5;
/// The lines of values under an LFO's curve. The envelope has its values beside it, and is that much
/// taller.
const VALUE_LINES: f32 = 2.0;
/// What a new route starts at.
const NEW_DEPTH: f32 = 0.5;

const LFO_MODE_LABELS: [&str; 2] = ["Free", "Retrig"];
const SHAPER_PRESETS: [(&str, &str, [f32; 5]); 3] = [
    ("lin", "Linear", [0.0, 0.25, 0.5, 0.75, 1.0]),
    ("exp", "Soft Exp", [0.0, 0.12, 0.34, 0.68, 1.0]),
    ("s", "S-Curve", [0.0, 0.14, 0.5, 0.86, 1.0]),
];

/// The engine's wave codes for its two random walks: held steps, and a smooth line through them.
const RANDOM: u8 = 5;
const SMOOTH_RANDOM: u8 = 9;

/// The LFO shapes one can pick by name, and the engine's wave code for each.
pub(super) const LFO_SHAPES: [(&str, u8); 7] = [
    ("Sine", 0),
    ("Triangle", 1),
    ("Saw", 2),
    ("Ramp", 3),
    ("Square", 4),
    ("Random", RANDOM),
    ("Smooth Rnd", SMOOTH_RANDOM),
];

/// Whether the engine makes this wave up as it goes, so that no curve describes it.
pub(super) const fn is_shapeless(wave: u8) -> bool {
    matches!(wave, RANDOM..=7 | SMOOTH_RANDOM)
}

/// A stretch of a random `wave` in `[-1, 1]`, to show its kind: steps, or a smooth line.
pub(super) fn random_sample(wave: u8, x: f32) -> f32 {
    let held = |step: u32| (step.wrapping_mul(2_654_435_761) >> 24) as f32 / 127.5 - 1.0;
    let at = x.clamp(0.0, 1.0) * 8.0;
    let step = at.floor() as u32;
    if wave != SMOOTH_RANDOM {
        return held(step.min(7));
    }
    let u = at.fract();
    let ease = u * u * u * (u * (u * 6.0 - 15.0) + 10.0);
    held(step) + (held(step + 1) - held(step)) * ease
}

/// Maximum knots per MSEG LFO curve (matching `ir::MAX_MSEG_KNOTS`).
const MAX_LFO_KNOTS: usize = 32;

/// One curated MSEG LFO curve preset `(name, knots)` matching `ir::MsegCurve::presets()` 1:1.
/// Each tuple is `(x, unipolar_y, tension, mode_code)` with `0=Linear, 1=Smooth, 2=SCurve, 3=Hold, 4=Step`.
type RawKnot = (f32, f32, f32, u8);

pub(super) struct LfoCurvePreset {
    pub(super) name: &'static str,
    knots: &'static [RawKnot],
}

impl LfoCurvePreset {
    #[must_use]
    pub(super) fn knots(&self) -> Vec<EditorCurveKnot> {
        self.knots
            .iter()
            .map(|&(x, y, tension, mode)| EditorCurveKnot {
                x,
                y,
                tension,
                mode,
            })
            .collect()
    }
}

/// Curated 16-preset MSEG bank (`Classic`, `Envelopes`, `Steps / Gates`) aligned 1:1 with
/// `kontra_ir::MsegCurve::presets()`.
pub(super) const LFO_CURVE_PRESETS: [LfoCurvePreset; 16] = [
    // Classic
    LfoCurvePreset {
        name: "Sine",
        knots: &[
            (0.0, 0.5, 0.0, 2),
            (0.25, 1.0, 0.0, 2),
            (0.75, 0.0, 0.0, 2),
            (1.0, 0.5, 0.0, 2),
        ],
    },
    LfoCurvePreset {
        name: "Triangle",
        knots: &[
            (0.0, 0.5, 0.0, 0),
            (0.25, 1.0, 0.0, 0),
            (0.75, 0.0, 0.0, 0),
            (1.0, 0.5, 0.0, 0),
        ],
    },
    LfoCurvePreset {
        name: "Saw Down",
        knots: &[(0.0, 1.0, 0.0, 0), (1.0, 0.0, 0.0, 0)],
    },
    LfoCurvePreset {
        name: "Saw Up",
        knots: &[(0.0, 0.0, 0.0, 0), (1.0, 1.0, 0.0, 0)],
    },
    LfoCurvePreset {
        name: "Square",
        knots: &[(0.0, 1.0, 0.0, 3), (0.5, 0.0, 0.0, 3), (1.0, 0.0, 0.0, 3)],
    },
    LfoCurvePreset {
        name: "Pulse 25%",
        knots: &[(0.0, 1.0, 0.0, 3), (0.25, 0.0, 0.0, 3), (1.0, 0.0, 0.0, 3)],
    },
    LfoCurvePreset {
        name: "Half Sine",
        knots: &[(0.0, 0.0, 0.0, 2), (0.5, 1.0, 0.0, 2), (1.0, 0.0, 0.0, 0)],
    },
    LfoCurvePreset {
        name: "Trapezoid",
        knots: &[
            (0.0, 0.0, 0.0, 0),
            (0.2, 1.0, 0.0, 3),
            (0.5, 1.0, 0.0, 0),
            (0.7, 0.0, 0.0, 3),
            (1.0, 0.0, 0.0, 0),
        ],
    },
    LfoCurvePreset {
        name: "Shark Fin",
        knots: &[
            (0.0, 0.0, -0.45, 1),
            (0.75, 1.0, 0.0, 0),
            (1.0, 0.0, 0.0, 0),
        ],
    },
    // Envelopes
    LfoCurvePreset {
        name: "Rise Curve",
        knots: &[(0.0, 0.0, 0.35, 1), (1.0, 1.0, 0.0, 0)],
    },
    LfoCurvePreset {
        name: "Fall Curve",
        knots: &[(0.0, 1.0, -0.35, 1), (1.0, 0.0, 0.0, 0)],
    },
    LfoCurvePreset {
        name: "Pluck",
        knots: &[
            (0.0, 0.0, 0.0, 0),
            (0.02, 1.0, -0.35, 1),
            (1.0, 0.0, 0.0, 0),
        ],
    },
    LfoCurvePreset {
        name: "Ducking Pump",
        knots: &[
            (0.0, 0.0, -0.25, 1),
            (0.75, 1.0, 0.0, 1),
            (1.0, 0.0, 0.0, 0),
        ],
    },
    // Steps / Gates
    LfoCurvePreset {
        name: "Stairs 4",
        knots: &[
            (0.0, 1.0, 0.0, 3),
            (0.25, 0.625, 0.0, 3),
            (0.5, 0.375, 0.0, 3),
            (0.75, 0.0, 0.0, 3),
            (1.0, 0.0, 0.0, 3),
        ],
    },
    LfoCurvePreset {
        name: "Stairs 8",
        knots: &[
            (0.0, 1.0, 0.0, 3),
            (0.125, 0.75, 0.0, 3),
            (0.25, 0.25, 0.0, 3),
            (0.375, 0.875, 0.0, 3),
            (0.5, 0.0, 0.0, 3),
            (0.625, 0.625, 0.0, 3),
            (0.75, 0.375, 0.0, 3),
            (0.875, 0.125, 0.0, 3),
            (1.0, 0.125, 0.0, 3),
        ],
    },
    LfoCurvePreset {
        name: "Trance Gate 8",
        knots: &[
            (0.0, 1.0, 0.0, 3),
            (0.125, 0.0, 0.0, 3),
            (0.25, 1.0, 0.0, 3),
            (0.375, 1.0, 0.0, 3),
            (0.5, 0.0, 0.0, 3),
            (0.625, 1.0, 0.0, 3),
            (0.75, 0.0, 0.0, 3),
            (0.875, 1.0, 0.0, 3),
            (1.0, 0.0, 0.0, 3),
        ],
    },
];

const fn lfo_curve_constraints() -> CurveConstraints {
    CurveConstraints {
        max_knots: MAX_LFO_KNOTS,
        ..CurveConstraints::envelope()
    }
}

const fn code_to_segment_mode(code: u8) -> SegmentMode {
    match code {
        0 => SegmentMode::Linear,
        2 => SegmentMode::SCurve,
        3 => SegmentMode::Hold,
        4 => SegmentMode::Step,
        _ => SegmentMode::Smooth,
    }
}

const fn segment_mode_to_code(mode: SegmentMode) -> u8 {
    match mode {
        SegmentMode::Linear => 0,
        SegmentMode::SCurve => 2,
        SegmentMode::Hold => 3,
        SegmentMode::Step => 4,
        _ => 1,
    }
}

const fn next_lfo_segment_mode(mode: SegmentMode) -> SegmentMode {
    match mode {
        SegmentMode::Linear => SegmentMode::Smooth,
        SegmentMode::Smooth => SegmentMode::SCurve,
        SegmentMode::SCurve => SegmentMode::Hold,
        SegmentMode::Hold => SegmentMode::Step,
        _ => SegmentMode::Linear,
    }
}

pub(super) fn editor_knots_to_model(knots: &[EditorCurveKnot]) -> CurveModel {
    let converted: Vec<Knot> = knots
        .iter()
        .take(MAX_LFO_KNOTS)
        .map(|k| {
            let mut knot = Knot::new(
                k.x.clamp(0.0, 1.0),
                k.y.clamp(0.0, 1.0),
                code_to_segment_mode(k.mode),
            );
            knot.tension = k.tension.clamp(-1.0, 1.0);
            knot
        })
        .collect();
    let knots = if converted.len() >= 2 {
        converted
    } else {
        kontra_protocol::edit::default_sine_curve_knots()
            .into_iter()
            .map(|k| Knot::new(k.x, k.y, code_to_segment_mode(k.mode)))
            .collect()
    };
    CurveModel::new(knots, lfo_curve_constraints())
}

fn model_to_editor_knots(model: &CurveModel) -> Vec<EditorCurveKnot> {
    model
        .knots()
        .iter()
        .take(MAX_LFO_KNOTS)
        .map(|k| EditorCurveKnot {
            x: k.x.clamp(0.0, 1.0),
            y: k.y.clamp(0.0, 1.0),
            tension: k.tension.clamp(-1.0, 1.0),
            mode: segment_mode_to_code(k.mode),
        })
        .collect()
}

fn lfo_fallback_knots(wave: u8) -> Vec<EditorCurveKnot> {
    let idx = match wave {
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 4,
        _ => 0,
    };
    LFO_CURVE_PRESETS.get(idx).map_or_else(
        kontra_protocol::edit::default_sine_curve_knots,
        LfoCurvePreset::knots,
    )
}

fn hash_lfo_curve(lfo: &EditorLfo) -> u64 {
    let bits: Vec<(u32, u32, u32, u8)> = lfo
        .curve
        .iter()
        .map(|k| (k.x.to_bits(), k.y.to_bits(), k.tension.to_bits(), k.mode))
        .collect();
    hash_val(&(lfo.wave, bits))
}

fn match_lfo_preset(model: &CurveModel) -> Option<usize> {
    let ks = model.knots();
    LFO_CURVE_PRESETS.iter().position(|preset| {
        if preset.knots.len() != ks.len() {
            return false;
        }
        preset
            .knots
            .iter()
            .zip(ks.iter())
            .all(|(&(x, y, t, m), k)| {
                (k.x - x).abs() < 2e-3
                    && (k.y - y).abs() < 2e-3
                    && (k.tension - t).abs() < 2e-3
                    && segment_mode_to_code(k.mode) == m
            })
    })
}

/// Evaluates an editable MSEG knot list in bipolar `[-1, 1]` for previewing in Setup.
#[must_use]
pub(super) fn lfo_curve_value(knots: &[EditorCurveKnot], phase: f32, x: f32) -> Option<f32> {
    if knots.len() < 2 {
        return None;
    }
    let model = editor_knots_to_model(knots);
    let at = (x + phase).rem_euclid(1.0);
    Some((model.eval(at).clamp(0.0, 1.0) * 2.0 - 1.0).clamp(-1.0, 1.0))
}

/// The points of a shape in [`LFO_SHAPES`]; `None` for one that no fixed curve describes.
fn lfo_points(wave: u8) -> Option<CurveModel> {
    use SegmentMode::{Hold, Linear, SCurve};
    let knots: &[(f32, f32, SegmentMode)] = match wave {
        // Half-cosines between the turning points, from a quarter cycle early.
        0 => &[(0.0, -1.0, SCurve), (0.5, 1.0, SCurve), (1.0, -1.0, SCurve)],
        1 => &[(0.0, -1.0, Linear), (0.5, 1.0, Linear), (1.0, -1.0, Linear)],
        2 => &[(0.0, 1.0, Linear), (1.0, -1.0, Linear)],
        3 => &[(0.0, -1.0, Linear), (1.0, 1.0, Linear)],
        4 => &[(0.0, 1.0, Hold), (0.5, -1.0, Hold), (1.0, -1.0, Hold)],
        _ => return None,
    };
    let knots = knots.iter().map(|&(x, y, m)| Knot::new(x, y, m)).collect();
    Some(CurveModel::new(knots, CurveConstraints::bipolar()))
}

/// Where on [`lfo_points`]' curve the engine's cycle starts.
const fn lfo_origin(wave: u8) -> f32 {
    if wave < 2 { 0.25 } else { 0.0 }
}

/// The LFO's value over one cycle from its start phase.
pub(super) fn lfo_value(wave: u8, phase: f32, x: f32) -> Option<f32> {
    let at = (x + phase + lfo_origin(wave)).rem_euclid(1.0);
    lfo_points(wave).map(|m| m.eval_raw(at))
}

/// Lane-local transient state stored per part in `ui.local`.
#[derive(Default)]
struct ModStudioState {
    /// A press that began on a modulator and has not been let go: releasing it over a destination
    /// adds the route.
    pulling: bool,
    /// The press landed on the modulator that was already armed, so a plain click disarms it.
    disarm: bool,
    /// LFO card index whose categorized 16-preset bank menu is currently open.
    lfo_preset_menu: Option<usize>,
}

/// The studio's tokens: KONTRA's kit on a dense row and a tight grid.
fn dense(t: &Tokens) -> Tokens {
    let mut d = t.clone();
    d.size.control = t.size.control * 0.875;
    d.size.line = d.size.control;
    d.space = Space::on(TIGHT * 1.5);
    d
}

/// What every part of the view works on.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    part: usize,
    grp: usize,
    /// The groups an edit goes to.
    targets: &'a [usize],
    routes: &'a [&'a EditorModRoute],
    lfos: &'a [EditorLfo],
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
    let t = &dense(t);
    let Some(grp) = selected_group(selection) else {
        return no_group(t);
    };
    let targets = target_groups(snap, selection.edit_all_groups, grp);
    let routes: Vec<&EditorModRoute> = snap.mod_routes.iter().filter(|r| r.group == grp).collect();
    let group = snap.groups.iter().find(|g| g.index == grp);
    let cx = Ctx {
        part,
        grp,
        targets: &targets,
        routes: &routes,
        lfos: group.map_or(&[], |g| g.lfos.as_slice()),
    };

    let studio_id = format!("kontra-mod-studio-{part}");
    let mut studio = std::mem::take(ui.local::<ModStudioState>(&studio_id));
    if ui.key_down(Key::Escape) {
        state.mod_drag_source = None;
        studio.pulling = false;
    }
    let env = group.map(|g| g.envelope).unwrap_or_default();
    // The matrix gets the lines it needs, within reason; the curves in the dock get the rest.
    let line = t.size.control + HAIR;
    let pane = ui
        .rect(format!("ed-{part}-main-scroll"))
        .map_or(0.0, |r| r.h);
    let top = line * (routes.len() + 3).clamp(MATRIX_LINES.0, MATRIX_LINES.1) as f32;
    let rest = pane - top - line * DOCK_LINES - t.rhythm().pair * 2.0;
    let screen = rest.max(t.size.control * 4.0);
    let mut popups: Vec<El> = Vec::new();
    let dock = dock(
        ui,
        t,
        cx,
        &env,
        screen,
        state,
        &mut studio,
        &mut popups,
        out,
    );
    let drops = destinations(ui, t, cx, state, &mut studio, out);

    let table = matrix(ui, t, cx, top, state, out);
    let remap = remap(ui, t, cx, snap, top, state, out);
    *ui.local::<ModStudioState>(&studio_id) = studio;

    let upper = row![
        table.basis(0).grow(2).min_w(0),
        seam(),
        remap.basis(0).grow(1).min_w(0)
    ]
    .align(Align::Stretch)
    .h(top);
    let lower = col![drops, rule(), dock]
        .align(Align::Stretch)
        .id(format!("ed-{part}-mod-dock"));
    let mut layers = vec![
        col![upper, rule(), lower]
            .align(Align::Stretch)
            .w(Len::Fill),
        pull_cable(ui, t, part, state),
    ];
    layers.extend(popups);
    let body = stack(layers)
        .shrink(0)
        .id(format!("ed-{part}-mod-patchbay"));
    // The editor names the returned element and scrolls it, so ids go inside.
    col![body].align(Align::Stretch)
}

/// The modulators that only pass on what is played, and any other that a route already uses.
fn played_sources(cx: Ctx) -> Vec<String> {
    let mut names: Vec<String> = MOD_SOURCES
        .iter()
        .skip(FIRST_PLAYED)
        .map(|&s| s.to_owned())
        .collect();
    for r in cx.routes {
        let known = |n: &str| r.source.eq_ignore_ascii_case(n);
        if lfo_index(&r.source).is_none()
            && !MOD_SOURCES.iter().any(|&n| known(n))
            && !names.iter().any(|n| known(n))
        {
            names.push(r.source.clone());
        }
    }
    names
}

/// The element id of a modulator's handle: [`MOD_SOURCES`] by their place, the others by name.
fn handle_id(part: usize, source: &str) -> String {
    let at = MOD_SOURCES
        .iter()
        .position(|&s| s.eq_ignore_ascii_case(source));
    at.map_or_else(
        || format!("ed-{part}-mod-src-pill-{source}"),
        |i| format!("ed-{part}-mod-src-pill-{i}"),
    )
}

fn lfo_index(source: &str) -> Option<usize> {
    let n: usize = source.strip_prefix("LFO ")?.parse().ok()?;
    n.checked_sub(1)
}

fn mark(t: &Tokens, color: Color) -> El {
    plate(color, [])
        .w(t.stroke.bold)
        .h(t.size.control * 0.5)
        .shrink(0)
}

/// A pane's header line: what it is at the left, its actions at the right.
fn header(
    t: &Tokens,
    start: impl IntoIterator<Item = El>,
    end: impl IntoIterator<Item = El>,
) -> El {
    let line = strip_nowrap(t, start.into_iter().chain([spacer()]).chain(end))
        .pad((t.space.m, 0.0))
        .h(t.size.control + t.space.xs);
    plane(t, Role::Group, line).shrink(0)
}

fn title(t: &Tokens, text: impl Into<String>) -> El {
    label(t, text)
        .ty(Type::Label)
        .tone(Tone::Ink)
        .el()
        .lines(1)
        .min_w(0)
}

fn caption(t: &Tokens, text: impl Into<String>, tone: Tone) -> El {
    label(t, text)
        .ty(Type::Caption)
        .tone(tone)
        .el()
        .lines(1)
        .min_w(0)
}

/// Equal cells across a row of one control's height, a hairline apart.
fn split(t: &Tokens, items: impl IntoIterator<Item = El>) -> El {
    kontra_design::hhair(items.into_iter().map(|el| {
        row![el.grow(1).min_w(0)]
            .align(Align::Stretch)
            .basis(0)
            .grow(1)
            .min_w(0)
    }))
    .align(Align::Stretch)
    .h(t.size.control)
    .shrink(0)
}

/// The one look of every curve on the page.
fn plot(t: &Tokens, ink: Color, curve: Vec<(f64, f64)>, zero: f32, height: f32) -> El {
    ResponsePlotCanvas::from_tokens(t)
        .curve(curve)
        .grid(vec![0.25, 0.5, 0.75], vec![0.25, 0.5, 0.75])
        .zero(zero)
        .diverging(ink, ink)
        .plot_ink(ink)
        .el()
        .h(height)
}

fn add_route(cx: Ctx, source: &str, target: &str, out: &mut Vec<Action>) {
    for &group in cx.targets {
        emit_edit(
            out,
            cx.part,
            0,
            EditOp::AddModRoute {
                group,
                source: source.to_owned(),
                target: target.to_owned(),
                depth: NEW_DEPTH,
            },
        );
    }
}

/// A line of the matrix: every one shares these columns.
fn columns(t: &Tokens, cells: [El; 5]) -> El {
    let [source, amount, target, on, del] = cells;
    let wide = |el: El, share: f32| {
        row![el.grow(1).min_w(0)]
            .align(Align::Stretch)
            .basis(0)
            .grow(share)
            .min_w(0)
    };
    strip_nowrap(
        t,
        [
            wide(source, 3.0),
            wide(amount, 4.0),
            wide(target, 3.0),
            on.w(t.size.control * 1.75).shrink(0),
            del.w(t.size.control).shrink(0),
        ],
    )
    .h(t.size.control)
}

/// The route table, with a line at its foot that adds one.
fn matrix(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    height: f32,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let head = |text: &str| strip_nowrap(t, [caption(t, text, Tone::Dim)]).pad((t.space.m, 0.0));
    let heads = columns(
        t,
        [
            head("Source"),
            head("Amount"),
            head("Destination"),
            block(0.0, 0.0),
            block(0.0, 0.0),
        ],
    );
    let picked = picked_route(cx, state).map(|r| r.index);
    let mut rows: Vec<El> = Vec::with_capacity(cx.routes.len() + 1);
    for r in cx.routes {
        rows.push(route_row(ui, t, cx, r, picked == Some(r.index), state, out));
    }

    let id = |what: &str| format!("ed-{part}-mod-add-{what}");
    let sources = &mut state.mod_add_src_idx;
    let source = morf_kit_overlay::select(ui, t, &id("src"), sources, &MOD_SOURCES);
    let targets = &mut state.mod_add_tgt_idx;
    let target = morf_kit_overlay::select(ui, t, &id("tgt"), targets, &MOD_TARGETS);
    let (add, add_hit) = kit_btn_soft(ui, t, id("commit"), "+ Route");
    if add_hit
        && let (Some(source), Some(target)) = (
            MOD_SOURCES.get(state.mod_add_src_idx),
            MOD_TARGETS.get(state.mod_add_tgt_idx),
        )
    {
        add_route(cx, source, target, out);
    }
    rows.push(
        strip_nowrap(t, [add, source.el, caption(t, "to", Tone::Dim), target.el])
            .h(t.size.control + t.space.xs),
    );

    col![
        plane(t, Role::Group, heads),
        rule(),
        vhair(rows)
            .max_h(height - t.size.control - HAIR)
            .scroll_y()
            .id(format!("ed-{part}-mod-routes-scroll"))
    ]
    .align(Align::Stretch)
}

/// The route the response curve is about: the picked one, or the first.
fn picked_route<'a>(cx: Ctx<'a>, state: &WorkbenchUiState) -> Option<&'a EditorModRoute> {
    let picked = |r: &&&EditorModRoute| Some(r.index) == state.mod_selected_route;
    cx.routes
        .iter()
        .find(picked)
        .or_else(|| cx.routes.first())
        .copied()
}

fn route_row(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    r: &EditorModRoute,
    picked: bool,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let (part, group, route) = (cx.part, cx.grp, r.index);
    let id = |what: &str| format!("ed-{part}-mod-r-{route}{what}");
    if activated(ui, id("")) || activated(ui, id("-tgt")) {
        state.mod_selected_route = Some(route);
    }
    let color = source_color(t, &r.source);
    let mut depth = EditorVal::new(
        id("-depth"),
        "",
        f64::from(r.depth),
        -1.0,
        1.0,
        0.0,
        format_depth_percent(r.depth, ModPolarity::Bipolar),
    );
    let mut bar = bar_slider(&mut depth)
        .spread()
        .reserve("-100%")
        .size(ControlSize::Compact)
        .bipolar(true)
        .parse_with(|s| typed_norm(s, 100.0, -1.0, 1.0));
    if !r.bypassed {
        let at = r.depth.mul_add(0.5, 0.5);
        bar = bar.modulated(ModReach::new(at.min(0.5), at.max(0.5)).with_color(color));
    }
    let bar = bar.el(ui, t);
    if depth.changed {
        state.mod_selected_route = Some(route);
        emit_edit(
            out,
            part,
            drag_tx_id(part, 31, group, route),
            EditOp::SetModRouteDepth {
                group,
                route,
                depth: depth.value as f32,
            },
        );
    }
    let (on, on_hit) = if r.bypassed {
        kit_btn_ghost(ui, t, id("-byp"), "Off")
    } else {
        kit_btn_soft(ui, t, id("-byp"), "On")
    };
    if on_hit {
        let bypassed = !r.bypassed;
        let op = EditOp::SetModRouteBypass {
            group,
            route,
            bypassed,
        };
        emit_edit(out, part, 0, op);
    }
    let (del, del_hit) = kit_btn_danger(ui, t, id("-del"), "\u{d7}");
    if del_hit {
        emit_edit(out, part, 0, EditOp::RemoveModRoute { group, route });
    }

    let ink = if r.bypassed { Tone::Dim } else { Tone::Ink };
    let cell = |els: Vec<El>, id: String, says: String| {
        strip_nowrap(t, els)
            .pad((t.space.m, 0.0))
            .id(id)
            .control(a11y_button(says))
    };
    let source = cell(
        vec![mark(t, color), caption(t, &r.source, ink)],
        id(""),
        format!("Route {} to {}", r.source, r.target),
    );
    let target = cell(
        vec![caption(t, &r.target, ink)],
        id("-tgt"),
        format!("Destination {}", r.target),
    );
    let line = columns(t, [source, bar, target, on, del]);
    if picked {
        Skin::control(Emphasis::Tonal).apply(t, line)
    } else {
        line
    }
}

/// Whether the engine runs this source through the expression curve.
fn is_expression(source: &str) -> bool {
    source == MOD_SOURCES[5] || source == MOD_SOURCES[7] || source.starts_with("Mod Shaper ")
}

/// How the picked route's source reaches its destination. Aftertouch and slide share one curve that
/// can be drawn; every other source passes through straight.
fn remap(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    snap: &EditorSnapshot,
    height: f32,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let picked = picked_route(cx, state);
    let mut names = vec![caption(t, "Response", Tone::Dim)];
    let mut header_end = Vec::new();
    match picked {
        Some(r) => {
            names.extend([
                title(t, &r.source),
                mono(t, "→", Tone::Dim),
                title(t, &r.target),
            ]);
            let badge_id = format!("ed-{}-mod-resp-depth-{}", cx.part, r.index);
            let tip = format!(
                "{} to {}: {} (drag depth, right-click remove)",
                r.source,
                r.target,
                format_depth_percent(r.depth, ModPolarity::Bipolar)
            );
            let spec = ModDepthBadge::new(&badge_id, r.depth)
                .polarity(ModPolarity::Bipolar)
                .tone_slot(source_slot(&r.source))
                .tooltip(Some(&tip))
                .a11y_label(&r.source)
                .selected(true)
                .audible(!r.bypassed);
            let (badge, action) = mod_depth_badge(ui, t, &spec);
            match action {
                ModBadgeAction::SetDepth(depth) | ModBadgeAction::CommitDepth(depth) => {
                    emit_edit(
                        out,
                        cx.part,
                        drag_tx_id(cx.part, 31, cx.grp, r.index),
                        EditOp::SetModRouteDepth {
                            group: cx.grp,
                            route: r.index,
                            depth,
                        },
                    );
                }
                ModBadgeAction::Remove => {
                    emit_edit(
                        out,
                        cx.part,
                        0,
                        EditOp::RemoveModRoute {
                            group: cx.grp,
                            route: r.index,
                        },
                    );
                }
                ModBadgeAction::None | ModBadgeAction::Inspect => {}
            }
            header_end.push(badge);
        }
        None => names.push(title(t, "Aftertouch, Slide")),
    }
    let head = header(t, names, header_end);
    let drawn = picked.is_none_or(|r| is_expression(&r.source));
    let room = height
        - t.size.control * 2.0
        - t.space.xs
        - t.stroke.hairline * 2.0
        - t.rhythm().pair * 2.0;
    let ink = picked.map_or_else(|| t.tone(Tone::Dim), |r| source_color(t, &r.source));
    let (screen, foot) = if drawn {
        response_editor(ui, t, cx.part, snap, ink, room, state, out)
    } else {
        (
            plot(t, ink, vec![(0.0, 1.0), (1.0, 0.0)], 1.0, room),
            strip_nowrap(t, [caption(t, "Straight", Tone::Dim)])
                .justify(Justify::Center)
                .h(t.size.control),
        )
    };
    col![head, rule(), well(t, [screen]), rule(), foot].align(Align::Stretch)
}

#[allow(clippy::too_many_arguments)]
fn response_editor(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    snap: &EditorSnapshot,
    ink: Color,
    height: f32,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> (El, El) {
    if !state.mod_shaper_init && !state.mod_shaper_surface.state.is_dragging() {
        state.mod_shaper_model = mpe_to_curve(snap.mpe_curve);
        state.mod_shaper_init = true;
    }

    let curve_id = format!("ed-{part}-mod-shaper-curve");
    let curve_rect = ui.rect(&curve_id);
    let place = curve_rect.and_then(|rect| {
        ui.last_pointer().map(|p| {
            (
                Point::new(p.x - rect.x, p.y - rect.y),
                GeomRect::new(0.0, 0.0, rect.w, rect.h),
            )
        })
    });
    let edited = state.mod_shaper_surface.points(
        ui,
        &curve_id,
        &mut state.mod_shaper_model,
        place,
        PointSpec {
            mode: SegmentMode::Smooth,
            step: [0.02, 0.02],
            next_mode: None,
        },
    );
    if edited.changed {
        let points = sample_mpe_5(&state.mod_shaper_model);
        emit_edit(
            out,
            part,
            drag_tx_id(part, 32, 0, 0),
            EditOp::SetMpeCurve { points },
        );
    }

    // A preset is lit while the curve still is that preset.
    let now = sample_mpe_5(&state.mod_shaper_model);
    let presets = SHAPER_PRESETS.map(|(key, name, points)| {
        let lit = now.iter().zip(points).all(|(a, b)| (a - b).abs() < 5e-3);
        let id = format!("ed-{part}-mod-curve-{key}");
        let (el, hit) = if lit {
            kit_btn_soft(ui, t, id, name)
        } else {
            kit_btn_ghost(ui, t, id, name)
        };
        if hit {
            state.mod_shaper_model = mpe_to_curve(points);
            emit_edit(out, part, 0, EditOp::SetMpeCurve { points });
        }
        el
    });

    // Bottom-up Y mapping (y=0 bottom, y=1 top) aligned 1:1 with `CurveSurface` hit testing.
    let pts: Vec<(f64, f64)> = (0..=64)
        .map(|i| {
            let x = i as f32 / 64.0;
            let y = state.mod_shaper_model.eval(x).clamp(0.0, 1.0);
            (f64::from(x), f64::from(1.0 - y))
        })
        .collect();

    let shaper_plot = plot(t, ink, pts, 1.0, height)
        .id(&curve_id)
        .control(A11y::new("Modulation transfer shaper curve", "slider"));

    let knot_pts: Vec<(f32, f32)> = state
        .mod_shaper_model
        .knots()
        .iter()
        .map(|k| (k.x.clamp(0.0, 1.0), (1.0 - k.y).clamp(0.0, 1.0)))
        .collect();
    let lit_knot = state.mod_shaper_surface.state.selected.first().copied();
    let knot_handles = nodes(t, knot_pts, Tone::Ink, lit_knot);

    (
        stack![shaper_plot, knot_handles].w(Len::Fill),
        split(t, presets),
    )
}

/// The destinations in a row: drop a modulator on one, or arm it with a click and click here.
fn destinations(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let let_go = ui.last_buttons().is_empty();
    let armed = state.mod_drag_source.clone();
    let mut cells = Vec::with_capacity(MOD_TARGETS.len());
    for (i, &target) in MOD_TARGETS.iter().enumerate() {
        let id = format!("ed-{part}-mod-tgt-pill-{i}");
        // The pressed modulator holds the pointer during a pull, so aim by place, not by hover.
        let over = ui.rect(&id).zip(ui.last_pointer()).is_some_and(|(r, p)| {
            (r.x..r.x + r.w).contains(&p.x) && (r.y..r.y + r.h).contains(&p.y)
        });
        let clicked = activated(ui, &id);
        if let Some(source) = &armed {
            if clicked || (over && studio.pulling && let_go) {
                add_route(cx, source, target, out);
                state.mod_drag_source = None;
            }
        } else if clicked {
            // Nothing armed: the line that adds a route takes this destination.
            state.mod_add_tgt_idx = i;
        }
        let emphasis = match (&armed, over) {
            (Some(_), true) => Some(Emphasis::Ink),
            (Some(_), false) => Some(Emphasis::Tonal),
            (None, _) => None,
        };
        let ink = match emphasis {
            Some(Emphasis::Ink) => Tone::OnAccent,
            Some(_) => Tone::Ink,
            None => Tone::Dim,
        };
        let cell = strip_nowrap(t, [caption(t, target, ink)]).justify(Justify::Center);
        let cell = match emphasis {
            Some(e) => Skin::control(e).apply(t, cell),
            None => cell,
        };
        cells.push(
            cell.id(&id)
                .control(a11y_button(format!("Modulation target {target}"))),
        );
    }
    if let_go {
        studio.pulling = false;
    }
    // One row where the names fit, two where they do not.
    let wide = ui
        .rect(format!("ed-{part}-mod-dock"))
        .is_some_and(|r| r.w > t.size.control * 4.5 * MOD_TARGETS.len() as f32);
    let rest = if wide {
        Vec::new()
    } else {
        cells.split_off(MOD_TARGETS.len() / 2)
    };
    let mut rows = vec![split(t, cells)];
    if !rest.is_empty() {
        rows.push(split(t, rest));
    }
    vhair(rows)
}

/// A modulator's handle: pull it onto a destination, or click it and then the destination.
fn handle(
    ui: &Ui,
    t: &Tokens,
    cx: Ctx,
    source: &str,
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
) -> El {
    let id = handle_id(cx.part, source);
    let armed = state.mod_drag_source.as_deref() == Some(source);
    if ui.active(&id) && !studio.pulling {
        studio.pulling = true;
        studio.disarm = armed;
        state.mod_drag_source = Some(source.to_owned());
    }
    if activated(ui, &id) {
        let disarm = if studio.pulling { studio.disarm } else { armed };
        state.mod_drag_source = (!disarm).then(|| source.to_owned());
    }
    let armed = state.mod_drag_source.as_deref() == Some(source);
    let ink = if armed { Tone::OnAccent } else { Tone::Ink };
    let el = strip_nowrap(
        t,
        [
            mark(t, source_color(t, source)),
            caption(t, source, ink),
            spacer(),
            caption(t, "+", if armed { Tone::OnAccent } else { Tone::Dim }),
        ],
    )
    .pad((t.space.m, 0.0))
    .h(t.size.control)
    .min_w(0);
    let el = if armed {
        Skin::control(Emphasis::Ink).apply(t, el)
    } else {
        el
    };
    el.id(&id)
        .control(a11y_button(format!("Modulation source {source}")))
}

/// Every modulator side by side: those with a shape as cards, the played ones as a list.
#[allow(clippy::too_many_arguments)]
fn dock(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    env: &EditorEnvelope,
    screen: f32,
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    popups: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    // Equal cards across the dock; past their least width the dock scrolls.
    let lfos = cx.lfos.len().clamp(1, MAX_LFOS);
    let list = t.size.control * 7.0;
    let across = ui
        .rect(format!("ed-{part}-mod-dock-scroll"))
        .map_or(0.0, |r| r.w);
    let seams = HAIR * (lfos + 1) as f32;
    let wide = ((across - list - seams) / (lfos + 1) as f32).max(t.size.control * 8.0);
    let look = Card { wide, screen };
    let card = |el: El| el.w(wide).shrink(0);
    let mut cards: Vec<El> = Vec::new();
    for i in 0..lfos {
        cards.push(card(lfo_card(
            ui, t, cx, i, look, state, studio, popups, out,
        )));
        cards.push(seam());
    }
    cards.push(card(env_card(ui, t, cx, env, look, state, studio, out)));
    cards.push(seam());

    let mut played: Vec<El> = Vec::new();
    for name in played_sources(cx) {
        played.push(handle(ui, t, cx, &name, state, studio));
    }
    cards.push(
        plane(t, Role::Group, vhair(played))
            .max_h(screen + t.rhythm().pair * 2.0 + (t.size.control + HAIR) * 3.0)
            .scroll_y()
            .id(format!("ed-{part}-mod-played-scroll"))
            .grow(1)
            .min_w(list),
    );

    let mut end = Vec::new();
    if (1..MAX_LFOS).contains(&cx.lfos.len()) {
        let (el, hit) = kit_btn_ghost(ui, t, format!("ed-{part}-mod-lfo-add"), "+ LFO");
        if hit {
            add_lfo(cx, 0, out);
        }
        end.push(el);
    }
    let hint = state.mod_drag_source.as_ref().map_or_else(
        || caption(t, "Pull one onto a destination", Tone::Dim),
        |s| caption(t, format!("{s}: pick a destination"), Tone::Ink),
    );
    col![
        header(t, [title(t, "Modulators"), hint], end),
        rule(),
        row(cards)
            .align(Align::Stretch)
            .scroll_x()
            .id(format!("ed-{part}-mod-dock-scroll"))
    ]
    .align(Align::Stretch)
}

/// The room of one card, and of the curve in it.
#[derive(Clone, Copy)]
struct Card {
    wide: f32,
    screen: f32,
}

/// A card's first line: the handle, then what the modulator has to pick.
fn card_head(t: &Tokens, handle: El, end: Vec<El>) -> El {
    let head = strip_nowrap(t, [handle.grow(1).min_w(0)].into_iter().chain(end));
    plane(t, Role::Group, head.h(t.size.control))
}

fn add_lfo(cx: Ctx, wave: u8, out: &mut Vec<Action>) {
    for &group in cx.targets {
        emit_edit(
            out,
            cx.part,
            0,
            EditOp::AddLfo {
                group,
                wave,
                rate_hz: 1.2,
            },
        );
    }
}

/// Categorized 2-column preset bank menu items (`Classic`, `Envelopes`, `Steps / Gates`, then the two
/// random walks).
fn lfo_preset_menu_items(selected: usize) -> Vec<MenuItem<usize>> {
    let mut rows: Vec<MenuItem<usize>> = Vec::with_capacity(LFO_CURVE_PRESETS.len() + 6);
    for (title, range) in [
        ("Classic", 0..9),
        ("Envelopes", 9..13),
        ("Steps / Gates", 13..16),
    ] {
        rows.push(heading(title));
        for idx in range {
            if let Some(preset) = LFO_CURVE_PRESETS.get(idx) {
                rows.push(item(preset.name, idx).selected(selected == idx));
            }
        }
    }
    rows.push(separator());
    let random_idx = LFO_CURVE_PRESETS.len();
    for (i, name) in ["Random", "Smooth Rnd"].into_iter().enumerate() {
        let idx = random_idx + i;
        rows.push(item(name, idx).selected(selected == idx));
    }
    rows
}

/// KURV-style `< Preset ▾ >` picker: arrows step through the 16-preset bank + Random, while the
/// center button opens a hoisted 2-column categorized preset menu so all 16 shapes are reachable
/// in one click without scrolling or dock clipping.
#[allow(clippy::too_many_arguments)]
fn shape_picker(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    at: usize,
    shape: &mut usize,
    shown: &str,
    step_count: usize,
    arrows: bool,
    studio: &mut ModStudioState,
    popups: &mut Vec<El>,
) -> (El, bool) {
    let before = *shape;
    let n = step_count.max(1);
    let prev_idx = if before >= n {
        n - 1
    } else {
        (before + n - 1) % n
    };
    let next_idx = if before >= n { 0 } else { (before + 1) % n };
    let mut arrow = |icon: Icon, name: &str, to: usize| {
        let key = format!("{id}-{name}");
        if activated(ui, &key) {
            *shape = to;
            studio.lfo_preset_menu = None;
        }
        row![kit::glyph(icon, MICRO, secondary(), false)]
            .center()
            .w(t.size.control * 0.75)
            .h(t.size.control)
            .shrink(0)
            .id(&key)
            .control(a11y_button(format!("{name} shape")))
    };
    let prev = arrow(Icon::Left, "previous", prev_idx);
    let next = arrow(Icon::Right, "next", next_idx);

    let hit = activated(ui, id);
    let trigger = Skin::control(Emphasis::Tonal)
        .apply(
            t,
            strip_nowrap(
                t,
                [
                    caption(t, shown, Tone::Ink),
                    kit::glyph(Icon::Down, MICRO, secondary(), false),
                ],
            )
            .pad((t.space.s, 0.0))
            .h(t.size.control),
        )
        .shrink(0)
        .id(id)
        .cursor(Cursor::Pointer)
        .control(a11y_button(format!("LFO preset {shown}")));
    if hit {
        studio.lfo_preset_menu = if studio.lfo_preset_menu == Some(at) {
            None
        } else {
            Some(at)
        };
    }

    let mut open = studio.lfo_preset_menu == Some(at);
    let (menu_el, picked) = action_menu_at(
        ui,
        t,
        id,
        MenuPlace::default().columns(2),
        &mut open,
        lfo_preset_menu_items(*shape),
    );
    if studio.lfo_preset_menu == Some(at) && !open {
        studio.lfo_preset_menu = None;
    }
    if let Some(choice) = picked {
        *shape = choice;
        studio.lfo_preset_menu = None;
    }
    if open {
        popups.push(menu_el);
    }

    (
        if arrows {
            strip_nowrap(t, [prev, trigger, next]).shrink(0)
        } else {
            trigger
        },
        *shape != before,
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn lfo_card(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    at: usize,
    look: Card,
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    popups: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let name = format!("LFO {}", at + 1);
    let grip = handle(ui, t, cx, &name, state, studio);
    let Some(lfo) = cx.lfos.get(at) else {
        let (el, hit) = kit_btn_soft(ui, t, format!("ed-{part}-mod-lfo-{at}-new"), "Add");
        if hit {
            add_lfo(cx, 0, out);
        }
        return col![card_head(t, grip, vec![el]), rule()].align(Align::Stretch);
    };
    let id = |what: &str| format!("ed-{part}-mod-lfo-{at}-{what}");
    let lfo_key = (cx.grp, lfo.index);
    let non_curve = is_shapeless(lfo.wave);

    // Sync local CurveSurface model from snapshot whenever the snapshot's LFO curve changes
    // (never overwriting while the user is actively dragging a knot or tension bow).
    let snap_hash = hash_lfo_curve(lfo);
    let entry = state.lfo_curves.entry(lfo_key).or_insert_with(|| {
        let knots = if lfo.curve.len() >= 2 {
            lfo.curve.clone()
        } else {
            lfo_fallback_knots(lfo.wave)
        };
        LfoCurveState::new(editor_knots_to_model(&knots), snap_hash)
    });
    if entry.snap_hash != snap_hash && !entry.surface.state.is_dragging() {
        let knots = if lfo.curve.len() >= 2 {
            lfo.curve.clone()
        } else {
            lfo_fallback_knots(lfo.wave)
        };
        entry.model = editor_knots_to_model(&knots);
        entry.snap_hash = snap_hash;
    }

    // Drive live CurveSurface interaction (knot drag, segment tension drag, double-click add/del,
    // right-click knot delete or segment mode cycle) before reading preset match so the picker
    // reflects edits on the same frame.
    let curve_id = id("curve");
    let mut curve_edited = false;
    if !non_curve {
        let place = ui.rect(&curve_id).and_then(|rect| {
            ui.last_pointer().map(|p| {
                (
                    Point::new(p.x - rect.x, p.y - rect.y),
                    GeomRect::new(0.0, 0.0, rect.w, rect.h),
                )
            })
        });
        let edited = entry.surface.points(
            ui,
            &curve_id,
            &mut entry.model,
            place,
            PointSpec {
                mode: SegmentMode::Smooth,
                step: [0.02, 0.02],
                next_mode: Some(next_lfo_segment_mode),
            },
        );
        if edited.changed {
            curve_edited = true;
            let knots = model_to_editor_knots(&entry.model);
            for &group in cx.targets {
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 35, group, lfo.index),
                    EditOp::SetGroupLfoCurve {
                        group,
                        lfo: lfo.index,
                        knots: knots.clone(),
                    },
                );
            }
        }
    }

    // Build honest KURV-style `< Preset ▾ >` picker: 16 MSEG presets + Random (+ Custom / imported).
    let preset_count = LFO_CURVE_PRESETS.len();
    let random_idx = preset_count;
    let mut shapes: Vec<&str> = LFO_CURVE_PRESETS.iter().map(|p| p.name).collect();
    shapes.extend(["Random", "Smooth Rnd"]);
    let mut shape = if lfo.wave == RANDOM {
        random_idx
    } else if lfo.wave == SMOOTH_RANDOM {
        random_idx + 1
    } else if matches!(lfo.wave, 6 | 7) {
        let label = if lfo.wave_name.is_empty() {
            if lfo.wave == 6 { "Multi" } else { "Chaos" }
        } else {
            lfo.wave_name.as_str()
        };
        shapes.push(label);
        shapes.len() - 1
    } else if let Some(matched) = match_lfo_preset(&entry.model) {
        matched
    } else {
        shapes.push("Custom");
        shapes.len() - 1
    };

    let shown = shapes.get(shape).copied().unwrap_or("Custom");
    let (picker, picker_changed) = shape_picker(
        ui,
        t,
        &id("wave"),
        at,
        &mut shape,
        shown,
        preset_count + 2,
        look.wide > t.size.control * 11.0,
        studio,
        popups,
    );
    let mut mode = usize::from(!lfo.free_clock);
    let mode_seg = segmented(ui, t, &id("mode"), &mut mode, &LFO_MODE_LABELS)
        .neutral()
        .fill();
    let mode_changed = mode_seg.changed();

    let mut end = vec![picker];
    if cx.lfos.len() > 1 {
        let (el, hit) = kit_btn_danger(ui, t, id("del"), "\u{d7}");
        if hit {
            for &group in cx.targets {
                let op = EditOp::RemoveLfo {
                    group,
                    lfo: lfo.index,
                };
                emit_edit(out, part, 0, op);
            }
        }
        end.push(el);
    }

    let (rate, rate_val, rate_changed) = scalar_box(
        ui,
        t,
        id("freq"),
        ("Rate", "Rate"),
        f64::from(lfo.rate_hz),
        (0.05, 20.0, 2.0),
        &format!("{:.2} Hz", lfo.rate_hz),
        None,
    );
    let (phase, phase_val, phase_changed) = scalar_box(
        ui,
        t,
        id("phase"),
        ("Phase", "Phase"),
        f64::from(lfo.phase),
        (0.0, 1.0, 0.0),
        &format!("{:.0}\u{b0}", lfo.phase.rem_euclid(1.0) * 360.0),
        None,
    );
    let (fade, fade_val, fade_changed) = scalar_box_tapered(
        ui,
        t,
        id("fade"),
        ("Fade", "Fade"),
        f64::from(lfo.fade_ms),
        (5000.0, 0.0),
        &format!("{:.0} ms", lfo.fade_ms),
        None,
    );

    let mut picked_curve_preset = false;
    if picker_changed && let Some(preset) = LFO_CURVE_PRESETS.get(shape) {
        let knots = preset.knots();
        entry.model = editor_knots_to_model(&knots);
        entry.surface.state.selected.clear();
        picked_curve_preset = true;
        for &group in cx.targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupLfoCurve {
                    group,
                    lfo: lfo.index,
                    knots: knots.clone(),
                },
            );
        }
    }

    let picked_random = match shape.checked_sub(random_idx) {
        Some(0) if picker_changed => Some(RANDOM),
        Some(1) if picker_changed => Some(SMOOTH_RANDOM),
        _ => None,
    };
    if picked_random.is_some() || mode_changed || rate_changed || phase_changed || fade_changed {
        let wave = picked_random.unwrap_or(lfo.wave);
        for &group in cx.targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 34, group, lfo.index),
                EditOp::SetGroupLfo {
                    group,
                    lfo: lfo.index,
                    wave,
                    rate_hz: rate_val as f32,
                    fade_ms: fade_val as f32,
                    phase: phase_val as f32,
                    free_clock: mode == 0,
                },
            );
        }
    }

    let room = look.screen;
    let screen = if non_curve && !picked_curve_preset && !curve_edited {
        if matches!(lfo.wave, 6 | 7) {
            let msg = format!("{} — pick a preset to draw", lfo.wave_name);
            col![caption(t, msg, Tone::Dim)].center().h(room)
        } else {
            let sample = (0..=PLOT_STEPS)
                .map(|i| {
                    let x = i as f32 / PLOT_STEPS as f32;
                    let y = random_sample(lfo.wave, x).mul_add(-0.44, 0.5);
                    (f64::from(x), f64::from(y))
                })
                .collect();
            plot(t, source_color(t, &name), sample, 0.5, room)
                .tip("Random: never the same twice. Pick a preset to draw a shape")
        }
    } else {
        // Bottom-up Y mapping (y=0 bottom, y=1 top) aligned 1:1 with `CurveSurface` hit testing.
        let curve: Vec<(f64, f64)> = (0..=PLOT_STEPS)
            .map(|i| {
                let x = i as f32 / PLOT_STEPS as f32;
                let y = entry.model.eval(x).clamp(0.0, 1.0);
                (f64::from(x), f64::from(1.0 - y))
            })
            .collect();
        let cursor = if entry.surface.state.is_dragging() {
            Cursor::Grabbing
        } else if entry.surface.state.hot_knot.is_some()
            || entry.surface.state.hot_segment.is_some()
        {
            Cursor::Pointer
        } else {
            Cursor::Crosshair
        };
        let lfo_plot = plot(t, source_color(t, &name), curve, 0.5, room)
            .id(&curve_id)
            .cursor(cursor)
            .tip("Drag knots or segments; double-click to add/delete; right-click segment to cycle mode")
            .control(A11y::new(format!("{name} MSEG curve"), "slider"));

        let knot_pts: Vec<(f32, f32)> = entry
            .model
            .knots()
            .iter()
            .map(|k| (k.x.clamp(0.0, 1.0), (1.0 - k.y).clamp(0.0, 1.0)))
            .collect();
        let lit_knot = entry
            .surface
            .state
            .selected
            .first()
            .copied()
            .or(entry.surface.state.hot_knot);
        let knot_handles = nodes(t, knot_pts, Tone::Ink, lit_knot);

        let mut layers = vec![lfo_plot];
        let phase_x = lfo.phase.rem_euclid(1.0);
        if phase_x > 1e-3 {
            layers.push(
                guide_line(
                    Arc::from([(phase_x, 0.0), (phase_x, 1.0)]),
                    t.tone(Tone::Dim),
                    t.stroke.hairline,
                    true,
                )
                .pass_through(),
            );
        }
        layers.push(knot_handles);
        stack(layers).w(Len::Fill)
    };
    col![
        card_head(t, grip, end),
        rule(),
        well(t, [screen]).grow(1.0),
        rule(),
        split(t, [rate, phase]),
        rule(),
        split(t, [fade, mode_seg.el()])
    ]
    .align(Align::Stretch)
}

const PLOT_STEPS: usize = 256;

/// The amp envelope's outline: attack, hold, decay, a sustain of fixed width, release.
fn env_outline(env: &EditorEnvelope) -> Vec<(f64, f64)> {
    let total = env.attack_ms + env.hold_ms + env.decay_ms + env.release_ms;
    let held = (total * 0.25).max(1.0);
    let span = f64::from(total + held);
    let floor = 0.96;
    let y = |level: f32| floor - f64::from(level.clamp(0.0, 1.0)) * 0.92;
    let mut x = 0.0;
    let mut points = vec![(0.0, floor)];
    for (ms, level) in [
        (env.attack_ms, 1.0),
        (env.hold_ms, 1.0),
        (env.decay_ms, env.sustain),
        (held, env.sustain),
        (env.release_ms, 0.0),
    ] {
        x += f64::from(ms) / span;
        points.push((x.min(1.0), y(level)));
    }
    points
}

#[allow(clippy::too_many_arguments)]
fn env_card(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    env: &EditorEnvelope,
    look: Card,
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let mut next = *env;
    let mut changed = false;
    let mut boxes = Vec::with_capacity(5);
    for (key, name, value, max, default) in [
        ("a", "Attack", &mut next.attack_ms, 5000.0, 0.0),
        ("h", "Hold", &mut next.hold_ms, 5000.0, 0.0),
        ("d", "Decay", &mut next.decay_ms, 8000.0, 250.0),
        ("s", "Sustain", &mut next.sustain, 1.0, 1.0),
        ("r", "Release", &mut next.release_ms, 8000.0, 150.0),
    ] {
        let id = format!("ed-{part}-mod-env-{key}");
        let (names, now) = ((&name[..1], name), f64::from(*value));
        let (el, val, hit) = if key == "s" {
            let text = format!("{:.0}%", now * 100.0);
            scalar_box(ui, t, id, names, now, (0.0, max, default), &text, None)
        } else {
            scalar_box_tapered(
                ui,
                t,
                id,
                names,
                now,
                (max, default),
                &format!("{now:.0} ms"),
                None,
            )
        };
        if hit {
            *value = val as f32;
            changed = true;
        }
        boxes.push(el);
    }
    if changed {
        for &group in cx.targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 4, group, 0),
                EditOp::SetGroupEnvelope {
                    group,
                    attack_ms: next.attack_ms,
                    hold_ms: next.hold_ms,
                    decay_ms: next.decay_ms,
                    sustain: next.sustain,
                    release_ms: next.release_ms,
                },
            );
        }
    }
    let grip = handle(ui, t, cx, MOD_SOURCES[2], state, studio);
    let ink = source_color(t, MOD_SOURCES[2]);
    let tall = look.screen + (t.size.control + HAIR) * VALUE_LINES;
    col![
        card_head(t, grip, Vec::new()),
        rule(),
        beside_rail(
            param_rail(t, false, boxes),
            well(t, [plot(t, ink, env_outline(env), 0.96, tall)])
        )
    ]
    .align(Align::Stretch)
}

/// The cable in the hand, from the pulled modulator to the pointer.
fn pull_cable(ui: &Ui, t: &Tokens, part: usize, state: &WorkbenchUiState) -> El {
    let preview = || {
        let source = state.mod_drag_source.as_ref()?;
        let origin = ui.rect(format!("ed-{part}-mod-patchbay"))?;
        let from = ui.rect(handle_id(part, source))?;
        let p = ui.last_pointer()?;
        // Only once it has left its handle: a plain click draws nothing.
        (p.y < from.y).then(|| CablePreview {
            from: Point::new(from.x + from.w * 0.5 - origin.x, from.y - origin.y),
            to: Point::new(p.x - origin.x, p.y - origin.y),
            compatible: true,
            snapped: false,
            accent_slot: source_slot(source),
        })
    };
    cable_overlay(t, &[], preview())
}

/// Reads a typed number in display units (`scale` of them to one plain unit) as a normalized value.
fn typed_norm(text: &str, scale: f64, lo: f64, hi: f64) -> Option<f64> {
    let number = text
        .trim()
        .trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.');
    let plain = number.parse::<f64>().ok()? / scale;
    Some(((plain - lo) / (hi - lo)).clamp(0.0, 1.0))
}

fn mpe_to_curve(points: [f32; 5]) -> CurveModel {
    let knots = points
        .into_iter()
        .enumerate()
        .map(|(i, y)| Knot::new(i as f32 * 0.25, y.clamp(0.0, 1.0), SegmentMode::Smooth))
        .collect();
    CurveModel::new(knots, CurveConstraints::envelope())
}

fn sample_mpe_5(model: &CurveModel) -> [f32; 5] {
    [
        model.eval(0.0).clamp(0.0, 1.0),
        model.eval(0.25).clamp(0.0, 1.0),
        model.eval(0.5).clamp(0.0, 1.0),
        model.eval(0.75).clamp(0.0, 1.0),
        model.eval(1.0).clamp(0.0, 1.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use morf_kit::testing::Bench;

    struct Rig {
        bench: Bench,
        snap: EditorSnapshot,
        state: WorkbenchUiState,
        down: bool,
    }

    impl Rig {
        fn new(routes: &[(&str, &str, f32)]) -> Self {
            let mut rig = Self {
                bench: Bench::new((900.0, 700.0)),
                snap: EditorSnapshot {
                    mod_routes: routes
                        .iter()
                        .enumerate()
                        .map(|(index, &(source, target, depth))| EditorModRoute {
                            index,
                            source: source.into(),
                            target: target.into(),
                            depth,
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                },
                state: WorkbenchUiState::default(),
                down: false,
            };
            rig.point(None, false);
            rig.point(None, false);
            rig
        }

        /// One frame with the pointer at the middle of `at`; returns the edits it made.
        fn point(&mut self, at: Option<&str>, down: bool) -> Vec<EditOp> {
            let pos = at.map(|id| {
                let r = self.bench.rect(id);
                morf::Vec2::new(r.x + r.w * 0.5, r.y + r.h * 0.5)
            });
            let input = Input {
                pointer: PointerInput {
                    pos,
                    down: if down {
                        Buttons::PRIMARY
                    } else {
                        Buttons::default()
                    },
                    pressed: (down && !self.down).then_some(Button::Primary),
                    released: (!down && self.down).then_some(Button::Primary),
                    ..Default::default()
                },
                ..Default::default()
            };
            self.down = down;
            let (snap, state) = (&self.snap, &mut self.state);
            let mut out = Vec::new();
            self.bench.frame(input, &mut |ui| {
                let t = kontra_design::kit();
                view(
                    ui,
                    &t,
                    snap,
                    0,
                    &mut EditorSelection::default(),
                    state,
                    &mut out,
                )
            });
            out.into_iter()
                .filter_map(|a| match a {
                    Action::Edit { op, .. } => Some(op),
                    _ => None,
                })
                .collect()
        }
    }

    const SOURCE: &str = "ed-0-mod-src-pill-3";
    const TARGET: &str = "ed-0-mod-tgt-pill-3";

    fn is_patch(ops: &[EditOp]) -> bool {
        matches!(ops, [EditOp::AddModRoute { source, target, .. }]
            if source == MOD_SOURCES[3] && target == MOD_TARGETS[3])
    }

    fn click(rig: &mut Rig, id: &str) -> Vec<EditOp> {
        let mut ops = rig.point(Some(id), false);
        ops.extend(rig.point(Some(id), true));
        ops.extend(rig.point(Some(id), false));
        rig.point(None, false);
        ops
    }

    #[test]
    fn pulling_a_source_onto_a_target_patches_once() {
        let mut rig = Rig::new(&[]);
        rig.point(Some(SOURCE), false);
        rig.point(Some(SOURCE), true);
        assert!(rig.point(Some(TARGET), true).is_empty());
        let ops = rig.point(Some(TARGET), false);
        assert!(is_patch(&ops), "{ops:?}");
        assert!(rig.point(Some(TARGET), false).is_empty());
        assert_eq!(rig.state.mod_drag_source, None);
    }

    #[test]
    fn an_armed_source_waits_for_a_click_and_a_second_click_disarms_it() {
        let mut rig = Rig::new(&[]);
        assert!(click(&mut rig, SOURCE).is_empty());
        assert_eq!(rig.state.mod_drag_source.as_deref(), Some(MOD_SOURCES[3]));
        for ti in 0..MOD_TARGETS.len() {
            let id = format!("ed-0-mod-tgt-pill-{ti}");
            assert!(rig.point(Some(&id), false).is_empty(), "hover patched {id}");
        }
        let ops = click(&mut rig, TARGET);
        assert!(is_patch(&ops), "{ops:?}");
        click(&mut rig, SOURCE);
        click(&mut rig, SOURCE);
        assert_eq!(rig.state.mod_drag_source, None);
    }

    #[test]
    fn the_foot_of_the_matrix_adds_the_route_it_names() {
        let mut rig = Rig::new(&[]);
        rig.state.mod_add_src_idx = 3;
        click(&mut rig, TARGET);
        let ops = click(&mut rig, "ed-0-mod-add-commit");
        assert!(is_patch(&ops), "{ops:?}");
    }

    #[test]
    fn matrix_columns_line_up_above_the_dock() {
        let rig = Rig::new(&[
            ("LFO 1", "Pitch", 0.24),
            ("Breath (CC2)", "Reverb Mix", 1.0),
            ("Mod Wheel (CC1)", "Filter Resonance", -0.32),
        ]);
        for col in ["", "-depth", "-tgt", "-byp", "-del"] {
            let first = rig.bench.rect(&format!("ed-0-mod-r-0{col}"));
            assert!(first.w > 0.0, "{col}: {first:?}");
            for i in 1..3 {
                let r = rig.bench.rect(&format!("ed-0-mod-r-{i}{col}"));
                assert!(
                    (r.x - first.x).abs() < 0.5 && (r.w - first.w).abs() < 0.5,
                    "column {col} row {i}: {r:?} vs {first:?}"
                );
            }
        }
        let (last, target, source) = (
            rig.bench.rect("ed-0-mod-r-2"),
            rig.bench.rect(TARGET),
            rig.bench.rect(SOURCE),
        );
        assert!(last.y + last.h <= target.y && target.y + target.h <= source.y);
        // A modulator only the import knows still has a handle to pull.
        assert!(rig.bench.rect("ed-0-mod-src-pill-Breath (CC2)").w > 0.0);
    }

    #[test]
    fn only_expression_routes_offer_a_curve_to_draw() {
        let mut rig = Rig::new(&[
            (MOD_SOURCES[0], MOD_TARGETS[0], 0.5),
            (MOD_SOURCES[7], MOD_TARGETS[1], 0.5),
        ]);
        let editable = |rig: &Rig| rig.bench.ui.rect("ed-0-mod-shaper-curve").is_some();
        click(&mut rig, "ed-0-mod-r-0");
        assert!(!editable(&rig));
        click(&mut rig, "ed-0-mod-r-1");
        assert!(editable(&rig));
    }

    /// The engine's LFO at the codes of `code_to_wave`, one cycle from `p = 0`.
    fn engine_wave(code: u8, p: f32) -> f32 {
        match code {
            0 => (p * std::f32::consts::TAU).sin(),
            1 => 1.0 - 4.0 * ((p + 0.25).fract() - 0.5).abs(),
            2 => 1.0 - 2.0 * p,
            3 => 2.0 * p - 1.0,
            _ => {
                if p < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
        }
    }

    #[test]
    fn every_shapes_points_draw_what_the_engine_plays() {
        for code in 0..5u8 {
            for i in 0..64 {
                // Off the grid, so no sample sits on a jump.
                let p = (i as f32 + 0.5) / 64.0;
                let drawn = lfo_value(code, 0.0, p).expect("a preset has points");
                let played = engine_wave(code, p);
                assert!(
                    (drawn - played).abs() < 1e-3,
                    "{} at {p}: {drawn} vs {played}",
                    LFO_SHAPES[usize::from(code)].0
                );
            }
        }
        assert!(
            lfo_value(5, 0.0, 0.5).is_none(),
            "random has no fixed curve"
        );
    }

    #[test]
    fn typed_readouts_round_trip_in_their_own_units() {
        for (text, scale, lo, hi, plain) in [
            ("-32%", 100.0, -1.0, 1.0, -0.32),
            ("+78%", 100.0, -1.0, 1.0, 0.78),
            ("90\u{b0}", 360.0, 0.0, 1.0, 0.25),
            ("4.80 Hz", 1.0, 0.05, 20.0, 4.8),
        ] {
            let norm = typed_norm(text, scale, lo, hi).expect("a readout parses");
            let back = lo + norm * (hi - lo);
            assert!((back - plain).abs() < 1e-9, "{text}: {back} vs {plain}");
        }
        assert_eq!(typed_norm("Hz", 1.0, 0.0, 1.0), None);
    }

    #[test]
    fn mpe_curve_roundtrips_five_knots() {
        let src = [0.0, 0.14, 0.5, 0.86, 1.0];
        let model = mpe_to_curve(src);
        let out = sample_mpe_5(&model);
        for (a, b) in src.into_iter().zip(out) {
            assert!((a - b).abs() < 1e-4, "mismatch {a} vs {b}");
        }
    }

    #[test]
    fn all_sixteen_lfo_presets_roundtrip_and_match_by_index() {
        assert_eq!(LFO_CURVE_PRESETS.len(), 16);
        for (i, preset) in LFO_CURVE_PRESETS.iter().enumerate() {
            let knots = preset.knots();
            assert!(knots.len() >= 2, "{} needs >= 2 knots", preset.name);
            let model = editor_knots_to_model(&knots);
            assert_eq!(
                match_lfo_preset(&model),
                Some(i),
                "preset {i} ({}) must match itself after model conversion",
                preset.name
            );
            let back = model_to_editor_knots(&model);
            assert_eq!(back.len(), knots.len());
        }
    }
}
