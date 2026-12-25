//! Modulation: the routes on top, what drives them below.
//!
//! The matrix has one line per route, read left to right: source, amount, destination. Beside it is
//! the response curve of the picked route. Under both, the destinations stand in a row above the
//! dock of modulators, so a route is one short pull from a modulator up onto its destination.
//!
//! Colour says what kind of modulator it is and nothing else: LFOs, envelopes, and ink for what is
//! played.

use std::sync::Arc;

use kontra_design::icons::{Icon, glyph};
use kontra_design::ui::{self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, HAIR, MICRO, SPACE, a11y_button};
use kontra_protocol::edit::{
    EditOp, EditorCurveKnot, EditorEnvelope, EditorLfo, EditorModRoute, EditorSelection,
    EditorSnapshot,
};
use morf::geometry::{Point, Rect as GeomRect};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{ModReach, ScalarValue, Taper, Tokens, Tone, activated};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, PointSpec, SegmentMode};
use morf_kit_data::{ResponsePlotCanvas, guide_line, nodes};
use morf_kit_mod::{
    CablePreview, ModBadgeAction, ModDepthBadge, ModPolarity, cable_overlay, format_depth_percent,
    mod_depth_badge,
};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, separator};

use super::super::Action;
use super::widgets::{
    LfoCurveState, WorkbenchUiState, drag_tx_id, emit_edit, hash_val, no_group, selected_group,
    source_color, source_slot, target_groups,
};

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

/// The fewest lines the matrix takes, and the most of the page before it scrolls.
const MATRIX_LINES: f32 = 7.0;
const MATRIX_SHARE: f32 = 0.42;
/// A flex share that leaves nothing for a spacer beside it.
const ALL_THE_ROOM: f32 = 1e4;
/// The least width of the list of played modulators: its longest name and its `+`.
const PLAYED: f32 = CONTROL * 6.0;
/// How much of a curve's ink its area gets. The blend is linear, so it reads about twice as strong.
pub(super) const CURVE_WASH: f32 = 0.06;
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
    let pane = ui
        .rect(format!("ed-{part}-main-scroll"))
        .map_or(CONTROL * 22.0, |r| r.h);
    let line = CONTROL + HAIR;
    let least = line * MATRIX_LINES;
    let top = (line * (routes.len() + 3) as f32).clamp(least, least.max(pane * MATRIX_SHARE));

    let mut popups: Vec<El> = Vec::new();
    let dock = dock(ui, t, cx, &env, state, &mut studio, &mut popups, out);
    let drops = destinations(ui, t, cx, state, &mut studio, out);
    let table = matrix(ui, t, cx, state, out);
    let response = response(ui, t, cx, snap, state, out);
    *ui.local::<ModStudioState>(&studio_id) = studio;

    let upper = ui::across(t, [table.flex(2.0).min_w(0), response.flex(1.0).min_w(0)])
        .h(top)
        .shrink(0);
    let lower = ui::down(t, [drops, dock.grow(1.0)])
        .grow(1.0)
        .id(format!("ed-{part}-mod-dock"));
    let page = ui::region(t, Plane::Stage, ui::down(t, [upper, lower]).grow(1.0));
    let mut layers = vec![
        page.w(Len::Fill).min_h(pane),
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

// --- What this page and the effects page share ---

/// A few short choices in flush cells, the picked one raised; returns whether the pick changed.
pub(super) fn choice(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    at: &mut usize,
    names: &[&str],
) -> (El, bool) {
    let before = *at;
    let mut cells = Vec::with_capacity(names.len());
    for (i, name) in names.iter().enumerate() {
        let mut on = i == before;
        let cell = ui::switch(
            ui,
            t,
            format!("{id}:{i}"),
            SwitchKind::Plain,
            name,
            &mut on,
            true,
        );
        if cell.changed {
            *at = i;
        }
        cells.push(cell.el.grow(1.0));
    }
    (ui::across(t, cells), *at != before)
}

/// The one look of every curve: a thin stroke in `ink` over a faint wash, on the well.
pub(super) fn plot(t: &Tokens, ink: Color) -> ResponsePlotCanvas {
    let well = Plane::Well.color(t);
    let (wash, hair) = (ink.with_alpha(CURVE_WASH), t.stroke.hairline);
    ResponsePlotCanvas::from_tokens(t)
        .backdrop(well, well)
        // One wash a plot, the curve's: a reduction and a reference are lines only.
        .fill(Color::TRANSPARENT, Color::TRANSPARENT)
        .glow(0, 0, 0.0, 0)
        .strokes(hair, hair, t.stroke.regular, hair)
        .fill_gradient(wash, wash)
        .plot_ink(ink)
}

/// The list that `anchor` opens, somewhere in `el`, with the frame of a menu.
pub(super) fn framed_menu(t: &Tokens, mut el: El, anchor: &str) -> El {
    fn frame(t: &Tokens, el: &mut El, id: &str) {
        if el.id.as_ref().is_some_and(|i| i.as_str() == id) {
            *el = ui::framed(t, std::mem::replace(el, row([])));
        } else {
            for child in &mut el.children {
                frame(t, child, id);
            }
        }
    }
    frame(t, &mut el, &format!("{anchor}:menu"));
    el
}

/// `canvas` with room at its edges for the handles on them.
fn inset(canvas: El) -> El {
    col![canvas.grow(1.0).min_h(0)]
        .align(Align::Stretch)
        .pad(SPACE)
}

fn fact(t: &Tokens, s: &str) -> El {
    ui::text(t, s, TextSize::Caption, TextTone::Secondary)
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

/// A line of the matrix, its heads included: every one shares these columns.
fn matrix_line(
    t: &Tokens,
    id: &str,
    (picked, mark): (bool, Option<Color>),
    cells: [El; 3],
    [on, del]: [El; 2],
) -> El {
    let [source, amount, target] = cells;
    let lead = strip_nowrap(
        t,
        [
            source.flex(3.0).min_w(0),
            row![amount.flex(1.0).min_w(0)].flex(4.0).min_w(0),
            target.flex(3.0).min_w(0),
        ],
    );
    let end = row![on.w(CONTROL * 1.5), del.w(CONTROL)];
    // `item` puts a spacer after its lead: the columns take that room too.
    ui::item(t, id, picked, mark, lead.flex(ALL_THE_ROOM), end)
}

/// The route table, with a line at its foot that adds one.
fn matrix(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let heads = matrix_line(
        t,
        &format!("ed-{part}-mod-heads"),
        (false, None),
        ["Source", "Amount", "Destination"].map(|s| fact(t, s)),
        [row([]), row([])],
    )
    .cursor(Cursor::Default);
    let picked = picked_route(cx, state).map(|r| r.index);
    let mut rows: Vec<El> = Vec::with_capacity(cx.routes.len() + 1);
    for r in cx.routes {
        rows.push(route_row(ui, t, cx, r, picked == Some(r.index), state, out));
    }

    let id = |what: &str| format!("ed-{part}-mod-add-{what}");
    let sources = &mut state.mod_add_src_idx;
    let source = ui::pick(ui, t, &id("src"), "Source", sources, &MOD_SOURCES);
    let targets = &mut state.mod_add_tgt_idx;
    let target = ui::pick(ui, t, &id("tgt"), "Destination", targets, &MOD_TARGETS);
    let add = ui::press(ui, t, id("commit"), None, "+ Route", PressTone::Primary);
    if add.changed
        && let (Some(source), Some(target)) = (
            MOD_SOURCES.get(state.mod_add_src_idx),
            MOD_TARGETS.get(state.mod_add_tgt_idx),
        )
    {
        add_route(cx, source, target, out);
    }
    rows.push(strip_nowrap(t, [add.el, source.el, fact(t, "to"), target.el]).h(CONTROL));

    let routes = ui::down(t, rows)
        .flex(1.0)
        .min_h(0)
        .scroll_y()
        .id(format!("ed-{part}-mod-routes-scroll"));
    ui::region(
        t,
        Plane::Panel,
        ui::down(t, [heads, routes]).grow(1.0).min_h(0),
    )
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
    if ["-row", "", "-tgt"]
        .map(|cell| activated(ui, id(cell)))
        .contains(&true)
    {
        state.mod_selected_route = Some(route);
    }
    let color = source_color(t, &r.source);
    let reach = (!r.bypassed).then(|| {
        let at = r.depth.mul_add(0.5, 0.5);
        ModReach::new(at.min(0.5), at.max(0.5)).with_color(color)
    });
    let mut depth = f64::from(r.depth);
    let mut v = ScalarValue::new(id("-depth"), &mut depth, -1.0..=1.0)
        .label("")
        .description(format!("{} to {}", r.source, r.target))
        .default(0.0)
        .bipolar(true)
        .format(|v| format_depth_percent(v as f32, ModPolarity::Bipolar))
        .parse(|s| typed(s, 100.0))
        .widest_text("-100%");
    let bar = ui::param(ui, t, ParamKind::Bar, &mut v, reach);
    drop(v);
    if bar.changed {
        state.mod_selected_route = Some(route);
        emit_edit(
            out,
            part,
            drag_tx_id(part, 31, group, route),
            EditOp::SetModRouteDepth {
                group,
                route,
                depth: depth as f32,
            },
        );
    }
    let mut on = !r.bypassed;
    let shown = if on { "On" } else { "Off" };
    let on_cell = ui::switch(ui, t, id("-byp"), SwitchKind::Plain, shown, &mut on, true);
    if on_cell.changed {
        let op = EditOp::SetModRouteBypass {
            group,
            route,
            bypassed: !on,
        };
        emit_edit(out, part, 0, op);
    }
    let del = ui::press(
        ui,
        t,
        id("-del"),
        Some(Icon::Close),
        "Remove route",
        PressTone::Danger,
    );
    if del.changed {
        emit_edit(out, part, 0, EditOp::RemoveModRoute { group, route });
    }

    let tone = if r.bypassed {
        TextTone::Secondary
    } else {
        TextTone::Primary
    };
    let cell = |name: &str, id: String, says: String| {
        row![ui::text(t, name, TextSize::Body, tone)]
            .align(Align::Center)
            .h(CONTROL)
            .id(id)
            .control(a11y_button(says))
    };
    let source = cell(
        &r.source,
        id(""),
        format!("Route {} to {}", r.source, r.target),
    );
    let target = cell(&r.target, id("-tgt"), format!("Destination {}", r.target));
    matrix_line(
        t,
        &id("-row"),
        (picked, Some(color)),
        [source, bar.el, target],
        [on_cell.el, del.el],
    )
}

/// Whether the engine runs this source through the expression curve.
fn is_expression(source: &str) -> bool {
    source == MOD_SOURCES[5] || source == MOD_SOURCES[7] || source.starts_with("Mod Shaper ")
}

/// How the picked route's source reaches its destination. Aftertouch and slide share one curve that
/// can be drawn; every other source passes through straight.
fn response(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    snap: &EditorSnapshot,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let picked = picked_route(cx, state);
    let name = picked.map_or_else(
        || "Aftertouch, Slide".to_owned(),
        |r| format!("{} to {}", r.source, r.target),
    );
    let badge = picked.map_or_else(|| row([]), |r| depth_badge(ui, t, cx, r, out));
    let head = ui::head(
        t,
        Plane::Panel,
        strip_nowrap(
            t,
            [
                fact(t, "Response").shrink(0),
                ui::text(t, &name, TextSize::Body, TextTone::Primary).tip(name),
            ],
        ),
        badge,
    );
    let ink = picked.map_or_else(|| t.tone(Tone::Dim), |r| source_color(t, &r.source));
    let drawn = picked.is_none_or(|r| is_expression(&r.source));
    let (screen, foot) = if drawn {
        response_editor(ui, t, cx.part, snap, ink, state, out)
    } else {
        (
            curve_plot(t, ink, vec![(0.0, 1.0), (1.0, 0.0)], 1.0),
            row![fact(t, "Straight")].center().h(CONTROL),
        )
    };
    let canvas = ui::region(t, Plane::Well, inset(screen).grow(1.0).min_h(0));
    ui::region(
        t,
        Plane::Panel,
        ui::down(t, [head, canvas.flex(1.0).min_h(0), foot.shrink(0)]).grow(1.0),
    )
}

/// The picked route's depth, to drag beside its curve; a right click removes the route.
fn depth_badge(ui: &mut Ui, t: &Tokens, cx: Ctx, r: &EditorModRoute, out: &mut Vec<Action>) -> El {
    let (group, route) = (cx.grp, r.index);
    let id = format!("ed-{}-mod-resp-depth-{route}", cx.part);
    let tip = format!(
        "{} to {}: {} (drag depth, right-click remove)",
        r.source,
        r.target,
        format_depth_percent(r.depth, ModPolarity::Bipolar)
    );
    let spec = ModDepthBadge::new(&id, r.depth)
        .polarity(ModPolarity::Bipolar)
        .tone_slot(source_slot(&r.source))
        .tooltip(Some(&tip))
        .a11y_label(&r.source)
        .selected(true)
        .audible(!r.bypassed);
    let (badge, action) = mod_depth_badge(ui, t, &spec);
    match action {
        ModBadgeAction::SetDepth(depth) | ModBadgeAction::CommitDepth(depth) => emit_edit(
            out,
            cx.part,
            drag_tx_id(cx.part, 31, group, route),
            EditOp::SetModRouteDepth {
                group,
                route,
                depth,
            },
        ),
        ModBadgeAction::Remove => {
            emit_edit(out, cx.part, 0, EditOp::RemoveModRoute { group, route });
        }
        ModBadgeAction::None | ModBadgeAction::Inspect => {}
    }
    badge
}

fn curve_plot(t: &Tokens, ink: Color, curve: Vec<(f64, f64)>, zero: f32) -> El {
    let quarters = vec![0.25, 0.5, 0.75];
    plot(t, ink)
        .curve(curve)
        .grid(quarters.clone(), quarters)
        .zero(zero)
        .el()
}

/// The pointer in the curve `id`, and the curve's own box.
fn pointer_in(ui: &Ui, id: &str) -> Option<(Point, GeomRect)> {
    let (rect, p) = ui.rect(id).zip(ui.last_pointer())?;
    Some((
        Point::new(p.x - rect.x, p.y - rect.y),
        GeomRect::new(0.0, 0.0, rect.w, rect.h),
    ))
}

/// Points of `model` for a plot: its y runs up, as `CurveSurface` reads the pointer; the plot's down.
fn model_points(model: &CurveModel, steps: usize) -> Vec<(f64, f64)> {
    (0..=steps)
        .map(|i| {
            let x = i as f32 / steps as f32;
            let y = model.eval(x).clamp(0.0, 1.0);
            (f64::from(x), f64::from(1.0 - y))
        })
        .collect()
}

fn model_nodes(t: &Tokens, model: &CurveModel, lit: Option<usize>) -> El {
    let at = |k: &Knot| (k.x.clamp(0.0, 1.0), (1.0 - k.y).clamp(0.0, 1.0));
    nodes(t, model.knots().iter().map(at).collect(), Tone::Ink, lit)
}

fn response_editor(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    snap: &EditorSnapshot,
    ink: Color,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> (El, El) {
    if !state.mod_shaper_init && !state.mod_shaper_surface.state.is_dragging() {
        state.mod_shaper_model = mpe_to_curve(snap.mpe_curve);
        state.mod_shaper_init = true;
    }

    let curve_id = format!("ed-{part}-mod-shaper-curve");
    let place = pointer_in(ui, &curve_id);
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
        let mut lit = now.iter().zip(points).all(|(a, b)| (a - b).abs() < 5e-3);
        let id = format!("ed-{part}-mod-curve-{key}");
        let cell = ui::switch(ui, t, id, SwitchKind::Plain, name, &mut lit, true);
        if cell.changed {
            state.mod_shaper_model = mpe_to_curve(points);
            emit_edit(out, part, 0, EditOp::SetMpeCurve { points });
        }
        cell.el.flex(1.0).min_w(0)
    });

    let model = &state.mod_shaper_model;
    let line = curve_plot(t, ink, model_points(model, RESPONSE_STEPS), 1.0)
        .id(&curve_id)
        .control(A11y::new("Modulation transfer shaper curve", "slider"));
    let lit = state.mod_shaper_surface.state.selected.first().copied();
    (
        stack![line, model_nodes(t, model, lit)],
        ui::across(t, presets),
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
        // While a modulator is armed every destination is raised, and the one under it is framed.
        let (plane, tone) = if armed.is_some() {
            (Plane::Control, TextTone::Primary)
        } else {
            (Plane::Panel, TextTone::Secondary)
        };
        let name = row![ui::text(t, target, TextSize::Caption, tone)]
            .center()
            .h(CONTROL);
        let cell = ui::region(t, plane, name);
        let cell = if over && armed.is_some() {
            ui::framed(t, cell)
        } else {
            cell
        };
        cells.push(
            cell.flex(1.0)
                .min_w(0)
                .id(&id)
                .cursor(Cursor::Pointer)
                .control(a11y_button(format!("Modulation target {target}"))),
        );
    }
    if let_go {
        studio.pulling = false;
    }
    // One row where the names fit, two where they do not.
    let wide = ui
        .rect(format!("ed-{part}-mod-dock"))
        .is_some_and(|r| r.w > CONTROL * 4.0 * MOD_TARGETS.len() as f32);
    let rest = if wide {
        Vec::new()
    } else {
        cells.split_off(MOD_TARGETS.len() / 2)
    };
    let mut rows = vec![ui::across(t, cells)];
    if !rest.is_empty() {
        rows.push(ui::across(t, rest));
    }
    ui::down(t, rows).shrink(0)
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
    let name = ui::text(t, source, TextSize::Body, TextTone::Primary);
    let el = ui::item(
        t,
        &id,
        armed,
        Some(source_color(t, source)),
        name,
        fact(t, "+"),
    );
    let el = if armed { ui::framed(t, el) } else { el };
    el.control(a11y_button(format!("Modulation source {source}")))
}

/// Every modulator side by side: those with a shape as cards, the played ones as a list.
#[allow(clippy::too_many_arguments)]
fn dock(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    env: &EditorEnvelope,
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    popups: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    // Equal cards across the dock; past their least width the dock scrolls.
    let lfos = cx.lfos.len().clamp(1, MAX_LFOS);
    let room = ui
        .rect(format!("ed-{part}-mod-dock-scroll"))
        .map_or(0.0, |r| r.w);
    let seams = HAIR * (lfos + 1) as f32;
    let wide = ((room - PLAYED - seams) / (lfos + 1) as f32)
        .floor()
        .max(CONTROL * 8.0);
    let card = |el: El| {
        ui::region(t, Plane::Panel, el.grow(1.0).min_h(0))
            .w(wide)
            .shrink(0)
    };
    let mut cards: Vec<El> = Vec::new();
    for i in 0..lfos {
        cards.push(card(lfo_card(
            ui, t, cx, i, wide, state, studio, popups, out,
        )));
    }
    cards.push(card(env_card(ui, t, cx, env, state, studio, out)));

    let mut played: Vec<El> = Vec::new();
    for name in played_sources(cx) {
        played.push(handle(ui, t, cx, &name, state, studio));
    }
    let played = ui::down(t, played)
        .flex(1.0)
        .min_h(0)
        .scroll_y()
        .id(format!("ed-{part}-mod-played-scroll"));
    cards.push(ui::region(t, Plane::Panel, played).flex(1.0).min_w(PLAYED));

    let end = if (1..MAX_LFOS).contains(&cx.lfos.len()) {
        let add = ui::press(
            ui,
            t,
            format!("ed-{part}-mod-lfo-add"),
            None,
            "+ LFO",
            PressTone::Quiet,
        );
        if add.changed {
            add_lfo(cx, 0, out);
        }
        add.el
    } else {
        row([])
    };
    let hint = state.mod_drag_source.as_ref().map_or_else(
        || fact(t, "Pull one onto a destination"),
        |s| {
            let hint = format!("{s}: pick a destination");
            ui::text(t, hint, TextSize::Caption, TextTone::Primary)
        },
    );
    let title = ui::text(t, "Modulators", TextSize::Body, TextTone::Primary).shrink(0);
    ui::down(
        t,
        [
            ui::head(t, Plane::Panel, strip_nowrap(t, [title, hint]), end),
            ui::across(t, cards)
                .grow(1.0)
                .min_h(CONTROL * 8.0)
                .scroll_x()
                .id(format!("ed-{part}-mod-dock-scroll")),
        ],
    )
}

/// A card's first line: the handle, then what the modulator has to pick.
fn card_head(handle: El, end: impl IntoIterator<Item = El>) -> El {
    row([handle.flex(1.0).min_w(0)].into_iter().chain(end))
        .align(Align::Stretch)
        .h(CONTROL)
        .shrink(0)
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
    let mut arrow = |icon: Icon, way: &str, to: usize| {
        let key = format!("{id}-{way}");
        let name = format!("{way} shape");
        let r = ui::press(ui, t, key, Some(icon), &name, PressTone::Quiet);
        if r.changed {
            *shape = to;
            studio.lfo_preset_menu = None;
        }
        r.el
    };
    let prev = arrow(Icon::Left, "previous", prev_idx);
    let next = arrow(Icon::Right, "next", next_idx);

    if activated(ui, id) {
        let open = studio.lfo_preset_menu == Some(at);
        studio.lfo_preset_menu = (!open).then_some(at);
    }
    let face = strip_nowrap(
        t,
        [
            ui::text(t, shown, TextSize::Body, TextTone::Primary),
            glyph(Icon::Down, MICRO, Fill::from(t.tone(Tone::Dim)), false),
        ],
    )
    .pad((SPACE, 0.0))
    .h(CONTROL);
    let trigger = ui::region(t, Plane::Well, face)
        .shrink(0)
        .id(id)
        .cursor(Cursor::Pointer)
        .control(a11y_button(format!("LFO preset {shown}")));

    let mut open = studio.lfo_preset_menu == Some(at);
    let (menu, picked) = action_menu_at(
        ui,
        &ui::menu(t),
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
        popups.push(framed_menu(t, menu, id));
    }

    let el = if arrows {
        row![prev, trigger, next].shrink(0)
    } else {
        trigger
    };
    (el, *shape != before)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn lfo_card(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    at: usize,
    wide: f32,
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    popups: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let name = format!("LFO {}", at + 1);
    let grip = handle(ui, t, cx, &name, state, studio);
    let Some(lfo) = cx.lfos.get(at) else {
        let id = format!("ed-{part}-mod-lfo-{at}-new");
        let add = ui::press(ui, t, id, None, "Add", PressTone::Primary);
        if add.changed {
            add_lfo(cx, 0, out);
        }
        return col![card_head(grip, [add.el])].align(Align::Stretch);
    };
    let id = |what: &str| format!("ed-{part}-mod-lfo-{at}-{what}");
    let lfo_key = (cx.grp, lfo.index);
    let non_curve = is_shapeless(lfo.wave);
    let ink = source_color(t, &name);

    // Sync local CurveSurface model from snapshot whenever the snapshot's LFO curve changes
    // (never overwriting while the user is actively dragging a knot or tension bow).
    let snap_hash = hash_lfo_curve(lfo);
    let from_snap = || {
        if lfo.curve.len() >= 2 {
            editor_knots_to_model(&lfo.curve)
        } else {
            editor_knots_to_model(&lfo_fallback_knots(lfo.wave))
        }
    };
    let entry = state
        .lfo_curves
        .entry(lfo_key)
        .or_insert_with(|| LfoCurveState::new(from_snap(), snap_hash));
    if entry.snap_hash != snap_hash && !entry.surface.state.is_dragging() {
        entry.model = from_snap();
        entry.snap_hash = snap_hash;
    }

    // Drive live CurveSurface interaction (knot drag, segment tension drag, double-click add/del,
    // right-click knot delete or segment mode cycle) before reading preset match so the picker
    // reflects edits on the same frame.
    let curve_id = id("curve");
    let mut curve_edited = false;
    if !non_curve {
        let place = pointer_in(ui, &curve_id);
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
        wide > CONTROL * 11.0,
        studio,
        popups,
    );
    let mut mode = usize::from(!lfo.free_clock);
    let (mode_el, mode_changed) = choice(ui, t, &id("mode"), &mut mode, &LFO_MODE_LABELS);

    let mut end = vec![picker];
    if cx.lfos.len() > 1 {
        let del = ui::press(
            ui,
            t,
            id("del"),
            Some(Icon::Close),
            "Remove LFO",
            PressTone::Danger,
        );
        if del.changed {
            for &group in cx.targets {
                let op = EditOp::RemoveLfo {
                    group,
                    lfo: lfo.index,
                };
                emit_edit(out, part, 0, op);
            }
        }
        end.push(del.el);
    }

    let mut rate_hz = f64::from(lfo.rate_hz);
    let mut v = ScalarValue::new(id("freq"), &mut rate_hz, 0.05..=20.0)
        .label("Rate")
        .default(2.0)
        .taper(Taper::Log)
        .unit(" Hz")
        .widest_text("20.00 Hz");
    let rate = ui::param(ui, t, ParamKind::Box, &mut v, None);
    drop(v);
    let mut turn = f64::from(lfo.phase);
    let mut v = ScalarValue::new(id("phase"), &mut turn, 0.0..=1.0)
        .label("Phase")
        .default(0.0)
        .format(|v| format!("{:.0}\u{b0}", v.rem_euclid(1.0) * 360.0))
        .parse(|s| typed(s, 360.0))
        .widest_text("360\u{b0}");
    let phase = ui::param(ui, t, ParamKind::Box, &mut v, None);
    drop(v);
    let mut fade_ms = f64::from(lfo.fade_ms);
    let mut v = time(id("fade"), &mut fade_ms, 5000.0, 0.0).label("Fade");
    let fade = ui::param(ui, t, ParamKind::Box, &mut v, None);
    drop(v);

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
    if picked_random.is_some() || mode_changed || rate.changed || phase.changed || fade.changed {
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
                    rate_hz: rate_hz as f32,
                    fade_ms: fade_ms as f32,
                    phase: turn as f32,
                    free_clock: mode == 0,
                },
            );
        }
    }

    let screen = if non_curve && !picked_curve_preset && !curve_edited {
        if matches!(lfo.wave, 6 | 7) {
            let msg = format!("{shown}: pick a preset to draw");
            col![fact(t, &msg)].center()
        } else {
            let sample = (0..=PLOT_STEPS)
                .map(|i| {
                    let x = i as f32 / PLOT_STEPS as f32;
                    let y = random_sample(lfo.wave, x).mul_add(-0.44, 0.5);
                    (f64::from(x), f64::from(y))
                })
                .collect();
            curve_plot(t, ink, sample, 0.5)
                .tip("Random: never the same twice. Pick a preset to draw a shape")
        }
    } else {
        lfo_canvas(t, &curve_id, &name, ink, entry, lfo.phase)
    };
    let screen = inset(screen);
    let body = if wide > CONTROL * 12.0 {
        let numbers = ui::down(t, [rate.el, phase.el, fade.el, mode_el]);
        ui::rail(t, CONTROL * 4.75, numbers, screen)
            .flex(1.0)
            .min_h(0)
    } else {
        // Too narrow for a rail and a curve one can edit: the numbers stand two by two under it.
        let half = |el: El| el.flex(1.0).min_w(0);
        let canvas = ui::region(t, Plane::Well, screen.grow(1.0).min_h(0));
        ui::down(
            t,
            [
                canvas.flex(1.0).min_h(0),
                ui::across(t, [half(rate.el), half(phase.el)]).shrink(0),
                ui::across(t, [half(fade.el), half(mode_el)]).shrink(0),
            ],
        )
        .flex(1.0)
        .min_h(0)
    };
    ui::down(t, [card_head(grip, end), body])
}

/// The curve of an LFO to draw in: its line, where the cycle starts, and its knots.
fn lfo_canvas(
    t: &Tokens,
    id: &str,
    name: &str,
    ink: Color,
    curve: &LfoCurveState,
    phase: f32,
) -> El {
    let hand = &curve.surface.state;
    let cursor = if hand.is_dragging() {
        Cursor::Grabbing
    } else if hand.hot_knot.is_some() || hand.hot_segment.is_some() {
        Cursor::Pointer
    } else {
        Cursor::Crosshair
    };
    let line = curve_plot(t, ink, model_points(&curve.model, PLOT_STEPS), 0.5)
        .id(id)
        .cursor(cursor)
        .tip(
            "Drag knots or segments; double-click to add/delete; right-click segment to cycle mode",
        )
        .control(A11y::new(format!("{name} MSEG curve"), "slider"));
    let mut layers = vec![line];
    let start = phase.rem_euclid(1.0);
    if start > 1e-3 {
        let guide = guide_line(
            Arc::from([(start, 0.0), (start, 1.0)]),
            t.tone(Tone::Dim),
            t.stroke.hairline,
            true,
        );
        layers.push(guide.pass_through());
    }
    let lit = hand.selected.first().copied().or(hand.hot_knot);
    layers.push(model_nodes(t, &curve.model, lit));
    stack(layers)
}

const PLOT_STEPS: usize = 256;
const RESPONSE_STEPS: usize = 64;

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

fn env_card(
    ui: &mut Ui,
    t: &Tokens,
    cx: Ctx,
    env: &EditorEnvelope,
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let mut next = *env;
    let mut changed = false;
    let mut boxes = Vec::with_capacity(5);
    for (key, short, name, value, max, default) in [
        ("a", "A", "Attack", &mut next.attack_ms, 5000.0, 0.0),
        ("h", "H", "Hold", &mut next.hold_ms, 5000.0, 0.0),
        ("d", "D", "Decay", &mut next.decay_ms, 8000.0, 250.0),
        ("s", "S", "Sustain", &mut next.sustain, 1.0, 1.0),
        ("r", "R", "Release", &mut next.release_ms, 8000.0, 150.0),
    ] {
        let id = format!("ed-{part}-mod-env-{key}");
        let mut now = f64::from(*value);
        let v = if key == "s" {
            ScalarValue::new(id, &mut now, 0.0..=max)
                .default(default)
                .format(|v| format!("{:.0}%", v * 100.0))
                .parse(|s| typed(s, 100.0))
        } else {
            time(id, &mut now, max, default)
        };
        let mut v = v.label(short).description(name).widest_text("8000 ms");
        let cell = ui::param(ui, t, ParamKind::Box, &mut v, None);
        drop(v);
        if cell.changed {
            *value = now as f32;
            changed = true;
        }
        boxes.push(cell.el);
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
    let outline = curve_plot(t, ink, env_outline(env), 0.96).id(format!("ed-{part}-mod-env-curve"));
    let rail = ui::rail(t, CONTROL * 3.75, ui::down(t, boxes), inset(outline));
    ui::down(t, [card_head(grip, []), rail.flex(1.0).min_h(0)])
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

/// Reads a typed number in display units, `per` of them to one plain unit.
pub(super) fn typed(text: &str, per: f64) -> Option<f64> {
    let number = text
        .trim()
        .trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.');
    number.parse::<f64>().ok().map(|n| n / per)
}

/// Reads a typed time in milliseconds: `250`, `250 ms`, `1.2 s`.
fn typed_ms(text: &str) -> Option<f64> {
    let seconds = text
        .trim()
        .strip_suffix('s')
        .is_some_and(|s| !s.ends_with('m'));
    typed(text, if seconds { 1e-3 } else { 1.0 })
}

/// A time from zero to `max` ms whose travel follows the cube root, so short times get most of it.
fn time(id: String, ms: &mut f64, max: f64, default: f64) -> ScalarValue<'_> {
    ScalarValue::new(id, ms, 0.0..=max)
        .default(default)
        .taper(Taper::CubeRoot)
        .format(|v| format!("{v:.0} ms"))
        .parse(typed_ms)
        .widest_text("8000 ms")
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
        for (text, per, plain) in [
            ("-32%", 100.0, -0.32),
            ("+78%", 100.0, 0.78),
            ("90\u{b0}", 360.0, 0.25),
        ] {
            let back = typed(text, per).expect("a readout parses");
            assert!((back - plain).abs() < 1e-9, "{text}: {back} vs {plain}");
        }
        assert_eq!(typed("Hz", 1.0), None);
        for (text, ms) in [("250", 250.0), ("250 ms", 250.0), ("1.2 s", 1200.0)] {
            let back = typed_ms(text).expect("a time parses");
            assert!((back - ms).abs() < 1e-9, "{text}: {back} vs {ms}");
        }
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
