//! Modulation Studio: Vital / Serum 2 / Modulith 3-zone workspace.
//!
//! 1. **Top Band (`mod_dock`)**: Compact live-thumbnail LFO (up to 16) + Envelope tiles and a
//!    compact Played Sources / Macros strip — every source equipped with a draggable `+`
//!    handle via [`super::mod_link::source`].
//! 2. **Center Stage (`mod_dock`)**: ONE spacious `ui::section` showing only the currently selected
//!    modulator (`state.selected_mod`) at full precision, with breathable `ui::fields` beneath.
//! 3. **Bottom Stage (`modulation`)**: Modulation Routes Matrix with `All` / `Selected` source
//!    filter, `mod_link::target` quick destinations (standard + active Group FX params), bipolar
//!    Depth sliders (`EditOp::SetModRouteDepth`), On/Off bypass, Remove `×`, and `[+ Route]`.

use kontra_design::icons::Icon;
use kontra_design::ui::{self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, SPACE, TIGHT, a11y_button};
use kontra_protocol::edit::{
    EditOp, EditorCurveKnot, EditorEnvelope, EditorLfo, EditorModRoute, EditorRack,
    EditorSelection, EditorSnapshot,
};
use morf::geometry::{Point, Rect as GeomRect};
use morf::prelude::*;
use morf_kit::container::{cells, strip_nowrap};
use morf_kit::{ModReach, ScalarValue, Taper, Tokens, Tone, activated};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, SegmentMode};
use morf_kit_data::{ResponsePlotCanvas, nodes};
use morf_kit_mod::{ModPolarity, format_depth_percent};

use super::super::Action;
use super::mod_dock::{self, DockCtx};
use super::mod_link::{self, MAX_MOD_LFOS};
use super::widgets::{
    ModSelection, WorkbenchUiState, drag_tx_id, emit_edit, hash_val, resolve_group, source_color,
    target_groups, target_key,
};

pub(super) const MOD_SOURCES: [&str; 10] = [
    "LFO 1",
    "LFO 2",
    "Amp Env",
    "Velocity",
    "Mod Wheel (CC1)",
    "Aftertouch",
    "Key Position",
    "MPE Slide (CC74)",
    "Random",
    "Pitch Bend",
];
/// The first of [`MOD_SOURCES`] without an editor of its own.
const FIRST_PLAYED: usize = 3;

const MOD_TARGETS: [&str; 10] = [
    "Volume",
    "Pan",
    "Pitch",
    "Filter Cutoff",
    "Filter Resonance",
    "Sample Start",
    "Attack Time",
    "LFO Rate",
    "Decay Time",
    "Release Time",
];

/// A flex share that leaves nothing for a spacer beside it.
const ALL_THE_ROOM: f32 = 1e4;
/// How much of a curve's ink its area gets. The blend is linear, so it reads about twice as strong.
pub(super) const CURVE_WASH: f32 = 0.06;
/// What a new route starts at.
const NEW_DEPTH: f32 = 0.5;

pub(super) const LFO_MODE_LABELS: [&str; 2] = ["Free", "Retrig"];
pub(super) const SHAPER_PRESETS: [(&str, &str, [f32; 5]); 3] = [
    ("lin", "Linear", [0.0, 0.25, 0.5, 0.75, 1.0]),
    ("exp", "Soft Exp", [0.0, 0.12, 0.34, 0.68, 1.0]),
    ("s", "S-Curve", [0.0, 0.14, 0.5, 0.86, 1.0]),
];

/// The engine's wave codes for its two random walks: held steps, and a smooth line through them.
pub(super) const RANDOM: u8 = 5;
pub(super) const SMOOTH_RANDOM: u8 = 9;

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

pub(super) const PLOT_STEPS: usize = 256;
pub(super) const RESPONSE_STEPS: usize = 64;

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

pub(super) const fn next_lfo_segment_mode(mode: SegmentMode) -> SegmentMode {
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

pub(super) fn model_to_editor_knots(model: &CurveModel) -> Vec<EditorCurveKnot> {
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

pub(super) fn lfo_fallback_knots(wave: u8) -> Vec<EditorCurveKnot> {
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

pub(super) fn hash_lfo_curve(lfo: &EditorLfo) -> u64 {
    let bits: Vec<(u32, u32, u32, u8)> = lfo
        .curve
        .iter()
        .map(|k| (k.x.to_bits(), k.y.to_bits(), k.tension.to_bits(), k.mode))
        .collect();
    hash_val(&(lfo.wave, bits))
}

pub(super) fn match_lfo_preset(model: &CurveModel) -> Option<usize> {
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

/// Built-in waves start at the engine's phase origin, before any knots are edited.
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
pub(super) fn lfo_cycle(wave: u8) -> Option<impl Fn(f32) -> f32> {
    let model = lfo_points(wave)?;
    Some(move |x: f32| model.eval_raw((x + lfo_origin(wave)).rem_euclid(1.0)))
}

/// Lane-local state for the Modulation Routes Matrix filter and quick-add bar.
struct MatrixLocal {
    /// `0` = All routes, `1` = Selected modulator only.
    filter_selected: usize,
    /// Initial depth for newly created routes (`-1.0..=1.0`).
    add_depth: f32,
    /// Last active modulator name synced into `state.mod_add_src_idx`.
    synced_source: String,
    /// Transient notice when `+ Route` selects an existing duplicate route.
    notice: Option<String>,
}

impl Default for MatrixLocal {
    fn default() -> Self {
        Self {
            filter_selected: 0,
            add_depth: NEW_DEPTH,
            synced_source: String::new(),
            notice: None,
        }
    }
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
    let Some(grp) = resolve_group(snap, selection, state) else {
        return row![fact(t, "Select a group")].center().h(CONTROL);
    };
    let targets = target_groups(snap, selection.edit_all_groups, grp);
    let routes: Vec<&EditorModRoute> = snap.mod_routes.iter().filter(|r| r.group == grp).collect();
    let group = snap.groups.iter().find(|g| g.index == grp);
    let env = group.map(|g| g.envelope).unwrap_or_default();
    let cx = DockCtx {
        compact: false,
        part,
        grp,
        targets: &targets,
        routes: &routes,
        lfos: group.map_or(&[], |g| g.lfos.as_slice()),
        mod_envelopes: group.map_or(&[], |g| g.mod_envelopes.as_slice()),
        snap,
    };

    let pane = ui
        .rect(format!("ed-{part}-main-scroll"))
        .map_or(CONTROL * 22.0, |r| r.h);

    let (dock_el, editor_el, popups) =
        mod_dock::render_dock_and_editor(ui, t, cx, &env, selection, state, out);
    let active_source = mod_dock::active_source_name(cx, state);

    let matrix_id = format!("kontra-mod-matrix-{part}");
    let mut mat_local = std::mem::take(ui.local::<MatrixLocal>(&matrix_id));
    let routes_el = routes_matrix(ui, t, cx, &active_source, state, &mut mat_local, out);
    *ui.local::<MatrixLocal>(&matrix_id) = mat_local;

    let page = ui::region(
        t,
        Plane::Stage,
        ui::down(
            t,
            [
                dock_el.id(format!("ed-{part}-mod-dock")),
                editor_el.shrink(0),
                routes_el.grow(1.0).min_h(CONTROL * 8.0),
            ],
        )
        .grow(1.0),
    );

    let mut layers = vec![page.w(Len::Fill).min_h(pane)];
    layers.extend(popups);
    let body = stack(layers)
        .shrink(0)
        .id(format!("ed-{part}-mod-patchbay"));
    col![body].align(Align::Stretch)
}

/// The modulators that only pass on what is played, and any other that a route already uses.
pub(super) fn played_sources(routes: &[&EditorModRoute]) -> Vec<String> {
    let mut names: Vec<String> = MOD_SOURCES
        .iter()
        .skip(FIRST_PLAYED)
        .map(|&s| s.to_owned())
        .collect();
    for r in routes {
        let known = |n: &str| r.source.eq_ignore_ascii_case(n);
        if lfo_index(&r.source).is_none()
            && mod_dock::mod_env_index(&r.source).is_none()
            && !MOD_SOURCES.iter().any(|&n| known(n))
            && !names.iter().any(|n| known(n))
        {
            names.push(r.source.clone());
        }
    }
    names
}

/// The element id of a modulator's handle: [`MOD_SOURCES`] by their place, the others by name.
pub(super) fn handle_id(part: usize, source: &str) -> String {
    let at = MOD_SOURCES
        .iter()
        .position(|&s| s.eq_ignore_ascii_case(source));
    at.map_or_else(
        || format!("ed-{part}-mod-src-pill-{source}"),
        |i| format!("ed-{part}-mod-src-pill-{i}"),
    )
}

pub(super) fn lfo_index(source: &str) -> Option<usize> {
    let n: usize = source.strip_prefix("LFO ")?.parse().ok()?;
    n.checked_sub(1)
}

// --- Shared helpers imported by fx_chain.rs, signal_flow.rs, and mod_dock.rs ---

/// A few short choices in flush cells, the picked one raised; returns whether the pick changed.
pub(super) fn choice(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    at: &mut usize,
    names: &[&str],
) -> (El, bool) {
    let before = *at;
    let mut cells_out = Vec::with_capacity(names.len());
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
        cells_out.push(cell.el.grow(1.0));
    }
    (ui::across(t, cells_out), *at != before)
}

/// The one look of every curve: a thin stroke in `ink` over a faint wash, on the well.
pub(super) fn plot(t: &Tokens, ink: Color) -> ResponsePlotCanvas {
    let well = Plane::Well.color(t);
    let (wash, hair) = (ink.with_alpha(CURVE_WASH), t.stroke.hairline);
    ResponsePlotCanvas::from_tokens(t)
        .backdrop(well, well)
        .fill(Color::TRANSPARENT, Color::TRANSPARENT)
        .glow(0, 0, 0.0, 0)
        .strokes(hair, hair, t.stroke.regular, hair)
        .fill_gradient(wash, wash)
        .plot_ink(ink)
}

pub(super) fn pointer_in(ui: &Ui, id: &str) -> Option<(Point, GeomRect)> {
    let (rect, p) = ui.rect(id).zip(ui.last_pointer())?;
    Some((
        Point::new(p.x - rect.x, p.y - rect.y),
        GeomRect::new(0.0, 0.0, rect.w, rect.h),
    ))
}

pub(super) fn model_points(model: &CurveModel, steps: usize) -> Vec<(f64, f64)> {
    (0..=steps)
        .map(|i| {
            let x = i as f32 / steps as f32;
            let y = model.eval(x).clamp(0.0, 1.0);
            (f64::from(x), f64::from(1.0 - y))
        })
        .collect()
}

pub(super) fn model_nodes(t: &Tokens, model: &CurveModel, lit: Option<usize>) -> El {
    let at = |k: &Knot| (k.x.clamp(0.0, 1.0), (1.0 - k.y).clamp(0.0, 1.0));
    nodes(t, model.knots().iter().map(at).collect(), Tone::Ink, lit)
}

/// The amp envelope's outline: attack, hold, decay, a sustain of fixed width, release.
pub(super) fn env_outline(env: &EditorEnvelope) -> Vec<(f64, f64)> {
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

/// Whether the engine runs this source through the expression curve.
pub(super) fn is_expression(source: &str) -> bool {
    source == MOD_SOURCES[5] || source == MOD_SOURCES[7] || source.starts_with("Mod Shaper ")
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
pub(super) fn time(id: String, ms: &mut f64, max: f64, default: f64) -> ScalarValue<'_> {
    ScalarValue::new(id, ms, 0.0..=max)
        .default(default)
        .taper(Taper::CubeRoot)
        .format(|v| format!("{v:.0} ms"))
        .parse(typed_ms)
        .widest_text("8000 ms")
}

pub(super) fn mpe_to_curve(points: [f32; 5]) -> CurveModel {
    let knots = points
        .into_iter()
        .enumerate()
        .map(|(i, y)| Knot::new(i as f32 * 0.25, y.clamp(0.0, 1.0), SegmentMode::Smooth))
        .collect();
    CurveModel::new(knots, CurveConstraints::envelope())
}

pub(super) fn sample_mpe_5(model: &CurveModel) -> [f32; 5] {
    [
        model.eval(0.0).clamp(0.0, 1.0),
        model.eval(0.25).clamp(0.0, 1.0),
        model.eval(0.5).clamp(0.0, 1.0),
        model.eval(0.75).clamp(0.0, 1.0),
        model.eval(1.0).clamp(0.0, 1.0),
    ]
}

fn fact(t: &Tokens, s: &str) -> El {
    ui::text(t, s, TextSize::Caption, TextTone::Secondary)
}

fn add_route(cx: DockCtx<'_>, source: &str, target: &str, depth: f32, out: &mut Vec<Action>) {
    for &group in cx.targets {
        emit_edit(
            out,
            cx.part,
            0,
            EditOp::AddModRoute {
                group,
                source: source.to_owned(),
                target: target.to_owned(),
                depth: depth.clamp(-1.0, 1.0),
            },
        );
    }
}

/// All routable sources currently present in `cx`: active LFOs, Amp Env, active Mod Envelopes,
/// and Played Sources.
fn available_sources(cx: DockCtx<'_>) -> Vec<String> {
    let mut src_names: Vec<String> = Vec::new();
    let lfo_n = cx.lfos.len().min(MAX_MOD_LFOS);
    for i in 1..=lfo_n {
        src_names.push(format!("LFO {i}"));
    }
    src_names.push(MOD_SOURCES[2].to_owned());
    for env in cx.mod_envelopes.iter().filter(|e| e.index >= 1) {
        src_names.push(format!("Envelope {}", env.index + 1));
    }
    for name in MOD_SOURCES.iter().skip(FIRST_PLAYED) {
        src_names.push((*name).to_owned());
    }
    src_names
}

/// All routable destinations in `cx`: standard targets, active `LFO 2..N Rate`, and active Group FX.
fn available_targets(cx: DockCtx<'_>, fx_targets: &[(String, String)]) -> Vec<(String, String)> {
    let mut tgt_pairs: Vec<(String, String)> = MOD_TARGETS
        .iter()
        .map(|&s| (s.to_owned(), s.to_owned()))
        .collect();
    let lfo_n = cx.lfos.len().min(MAX_MOD_LFOS);
    for i in 2..=lfo_n {
        let name = format!("LFO {i} Rate");
        tgt_pairs.push((name.clone(), name));
    }
    tgt_pairs.extend(fx_targets.iter().cloned());
    tgt_pairs
}

/// Active Group FX parameter targets (`(display_label, canonical_target)`), synced with `mod_link`.
fn group_fx_targets(cx: DockCtx<'_>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for fx in cx
        .snap
        .effects
        .iter()
        .filter(|fx| !fx.empty && matches!(fx.rack, EditorRack::Group(g) if g == cx.grp))
    {
        for pm in &fx.params {
            if let Some(target) = mod_link::effect_target(fx.slot, &pm.name) {
                let already = MOD_TARGETS.iter().any(|t| t.eq_ignore_ascii_case(&target))
                    || out.iter().any(|(_, existing): &(String, String)| {
                        existing.eq_ignore_ascii_case(&target)
                    });
                if !already {
                    out.push((mod_link::format_target_label(&target), target));
                }
            }
        }
    }
    out
}

/// Zone 3: Modulation Routes Matrix (`All` / `Selected` filter, modulation drop targets, routes table,
/// and quick `[+ Route]` footer).
#[allow(clippy::too_many_lines)]
fn routes_matrix(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    active_source: &str,
    state: &mut WorkbenchUiState,
    mat_local: &mut MatrixLocal,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let link_cx = cx.link_cx();

    // Filter toggle in section header: `All` vs `Selected`.
    let (filter_el, _) = choice(
        ui,
        t,
        &format!("ed-{part}-mod-filter"),
        &mut mat_local.filter_selected,
        &["All", "Selected"],
    );

    // Quick drop destinations bar: every destination wrapped in `mod_link::target` so dragging a
    // `+` handle highlights legal targets, snaps magnetically within 24 px, and attaches depth
    // badges right on the destination pills.
    let fx_targets = group_fx_targets(cx);
    let mut dest_cells: Vec<El> = Vec::with_capacity(MOD_TARGETS.len() + fx_targets.len().min(6));
    for (i, &target) in MOD_TARGETS.iter().enumerate() {
        let id = format!("ed-{part}-mod-tgt-pill-{i}");
        let pill = ui::region(
            t,
            Plane::Well,
            row![ui::text(t, target, TextSize::Caption, TextTone::Primary)]
                .align(Align::Center)
                .pad((SPACE, 0.0))
                .h(CONTROL),
        );
        let wrapped = mod_link::target(
            ui,
            t,
            link_cx,
            &mut state.mod_link,
            (&id, target),
            pill,
            out,
        );
        dest_cells.push(wrapped.shrink(0));
    }
    for (i, (label, target)) in fx_targets.iter().take(6).enumerate() {
        let id = format!("ed-{part}-mod-tgt-fx-{i}");
        let pill = ui::region(
            t,
            Plane::Well,
            row![ui::text(t, label, TextSize::Caption, TextTone::Primary)]
                .align(Align::Center)
                .pad((SPACE, 0.0))
                .h(CONTROL),
        );
        let wrapped = mod_link::target(
            ui,
            t,
            link_cx,
            &mut state.mod_link,
            (&id, target),
            pill,
            out,
        );
        dest_cells.push(wrapped.shrink(0));
    }
    let quick_targets = ui::region(
        t,
        Plane::Panel,
        cells(t, dest_cells)
            .pad((SPACE, TIGHT))
            .scroll_x()
            .id(format!("ed-{part}-mod-targets-scroll")),
    )
    .shrink(0);

    // Column headers.
    let heads = matrix_line(
        t,
        &format!("ed-{part}-mod-heads"),
        (false, None),
        ["Source", "Depth", "Target"].map(|s| fact(t, s)),
        [row([]), row([])],
    )
    .cursor(Cursor::Default);

    // Filtered routes list.
    let filtered: Vec<&EditorModRoute> = if mat_local.filter_selected == 1 {
        cx.routes
            .iter()
            .copied()
            .filter(|r| r.source.eq_ignore_ascii_case(active_source))
            .collect()
    } else {
        cx.routes.to_vec()
    };
    let picked = state.selected_mod.selected_route_in(cx.grp);
    let visible_count = filtered.len();
    let mut rows: Vec<El> = Vec::with_capacity(visible_count + 1);
    if filtered.is_empty() {
        let msg = if mat_local.filter_selected == 1 {
            format!("No routes from {active_source} yet — drag + onto any highlighted target")
        } else {
            "No modulation routes yet — drag + from any modulator onto a target".to_owned()
        };
        rows.push(
            row![fact(t, &msg)]
                .align(Align::Center)
                .pad((SPACE, 0.0))
                .h(CONTROL),
        );
    } else {
        for r in filtered {
            rows.push(route_row(ui, t, cx, r, picked == Some(r.index), state, out));
        }
    }

    // Complete source & destination lists (active LFOs, Amp Env, Mod Envelopes, Played, LFO Rates, FX).
    let src_names = available_sources(cx);
    let tgt_pairs = available_targets(cx, &fx_targets);

    // Inline editor bar for the currently selected route (re-source, re-target, invert, or explicit read-only).
    let selected_bar = picked
        .and_then(|idx| cx.routes.iter().copied().find(|r| r.index == idx))
        .map(|sel| selected_route_bar(ui, t, cx, sel, &src_names, &tgt_pairs, out));

    // Sync quick-add source automatically when the user picks a different routable modulator tile.
    if !active_source.is_empty() && !mat_local.synced_source.eq_ignore_ascii_case(active_source) {
        if let Some(pos) = src_names
            .iter()
            .position(|s| s.eq_ignore_ascii_case(active_source))
        {
            state.mod_add_src_idx = pos;
        }
        mat_local.synced_source = active_source.to_owned();
        mat_local.notice = None;
    }

    let src_refs: Vec<&str> = src_names.iter().map(String::as_str).collect();
    if state.mod_add_src_idx >= src_refs.len() {
        state.mod_add_src_idx = 0;
    }

    let tgt_labels: Vec<&str> = tgt_pairs.iter().map(|(label, _)| label.as_str()).collect();
    if state.mod_add_tgt_idx >= tgt_labels.len() {
        state.mod_add_tgt_idx = 0;
    }

    let id = |what: &str| format!("ed-{part}-mod-add-{what}");
    let source_pick = ui::pick(
        ui,
        t,
        &id("src"),
        "Source",
        &mut state.mod_add_src_idx,
        &src_refs,
    );
    let target_pick = ui::pick(
        ui,
        t,
        &id("tgt"),
        "Destination",
        &mut state.mod_add_tgt_idx,
        &tgt_labels,
    );
    if source_pick.changed || target_pick.changed {
        mat_local.notice = None;
    }
    let mut add_depth = f64::from(mat_local.add_depth);
    let mut depth_val = ScalarValue::new(id("depth"), &mut add_depth, -1.0..=1.0)
        .label("")
        .description("New route depth")
        .default(f64::from(NEW_DEPTH))
        .bipolar(true)
        .format(|v| format_depth_percent(v as f32, ModPolarity::Bipolar))
        .parse(|s| typed(s, 100.0))
        .widest_text("-100%");
    let depth_box = ui::param(ui, t, ParamKind::Box, &mut depth_val, None);
    drop(depth_val);
    if depth_box.changed {
        mat_local.add_depth = (add_depth as f32).clamp(-1.0, 1.0);
    }

    let add = ui::press(ui, t, id("commit"), None, "+ Route", PressTone::Primary);
    if add.changed
        && let (Some(src), Some((_, tgt))) = (
            src_names.get(state.mod_add_src_idx),
            tgt_pairs.get(state.mod_add_tgt_idx),
        )
    {
        let tgt_k = target_key(tgt);
        if let Some(existing) = cx
            .routes
            .iter()
            .find(|r| r.source.eq_ignore_ascii_case(src) && target_key(&r.target) == tgt_k)
        {
            state.selected_mod = ModSelection::Route {
                group: cx.grp,
                route: existing.index,
            };
            mat_local.notice = Some(format!(
                "{src} to {} already exists — selected above",
                mod_link::format_target_label(&existing.target)
            ));
        } else {
            add_route(cx, src, tgt, mat_local.add_depth, out);
            state.selected_mod = ModSelection::Route {
                group: cx.grp,
                route: cx.routes.len(),
            };
            mat_local.notice = None;
        }
    }
    let mut add_items = vec![
        add.el,
        source_pick.el,
        fact(t, "to"),
        target_pick.el,
        depth_box.el,
    ];
    if let Some(msg) = &mat_local.notice {
        add_items.push(fact(t, msg).min_w(0).shrink(1));
    }
    let add_bar = strip_nowrap(t, add_items)
        .pad((SPACE, 0.0))
        .h(CONTROL)
        .shrink(0);

    let visible_rows = rows.len().clamp(1, 6) as f32;
    let routes_scroll = ui::down(t, rows)
        .min_h(CONTROL * visible_rows + TIGHT)
        .max_h(CONTROL * 10.0)
        .scroll_y()
        .id(format!("ed-{part}-mod-routes-scroll"));

    let mut sections = vec![quick_targets, heads, routes_scroll];
    if let Some(bar) = selected_bar {
        sections.push(bar);
    }
    sections.push(add_bar);

    let title = if mat_local.filter_selected == 1 && visible_count != cx.routes.len() {
        format!("Modulation Routes ({visible_count} / {})", cx.routes.len())
    } else {
        format!("Modulation Routes ({})", cx.routes.len())
    };
    ui::section(t, &title, filter_el.w(CONTROL * 5.0), ui::down(t, sections))
}

/// Inline endpoint editor for the selected matrix route, or an explicit read-only banner when
/// the route is script-driven or targets/reads an engine-only modulator.
#[allow(clippy::too_many_lines)]
fn selected_route_bar(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    r: &EditorModRoute,
    base_sources: &[String],
    base_targets: &[(String, String)],
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let tgt_label = mod_link::format_target_label(&r.target);
    if r.script_driven
        || !mod_link::is_routable_source(&r.source)
        || !mod_link::is_routable_target(&r.target)
    {
        let reason = if r.script_driven {
            "script-driven route"
        } else {
            "engine-specific route"
        };
        let msg = format!(
            "{} to {tgt_label}: {reason} (endpoints read-only; depth, bypass and remove stay live)",
            r.source
        );
        return ui::region(
            t,
            Plane::Panel,
            row![fact(t, &msg)]
                .align(Align::Center)
                .pad((SPACE, 0.0))
                .h(CONTROL),
        )
        .id(format!("ed-{part}-mod-edit-readonly"))
        .shrink(0);
    }

    let mut src_opts: Vec<String> = base_sources.to_vec();
    let mut src_idx = if let Some(pos) = src_opts
        .iter()
        .position(|s| s.eq_ignore_ascii_case(&r.source))
    {
        pos
    } else {
        src_opts.push(r.source.clone());
        src_opts.len() - 1
    };
    let src_refs: Vec<&str> = src_opts.iter().map(String::as_str).collect();

    let mut tgt_opts: Vec<(String, String)> = base_targets.to_vec();
    let cur_tgt_key = target_key(&r.target);
    let mut tgt_idx = if let Some(pos) = tgt_opts
        .iter()
        .position(|(_, raw)| target_key(raw) == cur_tgt_key)
    {
        pos
    } else {
        tgt_opts.push((tgt_label.clone(), r.target.clone()));
        tgt_opts.len() - 1
    };
    let tgt_labels: Vec<&str> = tgt_opts.iter().map(|(l, _)| l.as_str()).collect();

    let src_pick = ui::pick(
        ui,
        t,
        &format!("ed-{part}-mod-edit-src"),
        "Selected route source",
        &mut src_idx,
        &src_refs,
    );
    let tgt_pick = ui::pick(
        ui,
        t,
        &format!("ed-{part}-mod-edit-tgt"),
        "Selected route destination",
        &mut tgt_idx,
        &tgt_labels,
    );
    if (src_pick.changed || tgt_pick.changed)
        && let (Some(new_src), Some((_, new_tgt))) = (src_opts.get(src_idx), tgt_opts.get(tgt_idx))
    {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetModRoute {
                group: cx.grp,
                route: r.index,
                source: new_src.clone(),
                target: new_tgt.clone(),
            },
        );
    }

    let inv = ui::press(
        ui,
        t,
        format!("ed-{part}-mod-edit-inv"),
        None,
        "Invert",
        PressTone::Quiet,
    );
    if inv.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetModRouteDepth {
                group: cx.grp,
                route: r.index,
                depth: (-r.depth).clamp(-1.0, 1.0),
            },
        );
    }

    ui::region(
        t,
        Plane::Panel,
        strip_nowrap(
            t,
            [
                fact(t, "Edit route"),
                src_pick.el,
                fact(t, "to"),
                tgt_pick.el,
                inv.el,
            ],
        )
        .pad((SPACE, 0.0))
        .h(CONTROL),
    )
    .id(format!("ed-{part}-mod-edit-bar"))
    .shrink(0)
}

/// A line of the matrix, its heads included: every one shares these columns.
fn matrix_line(
    t: &Tokens,
    id: &str,
    (picked, mark): (bool, Option<Color>),
    cells_in: [El; 3],
    [on, del]: [El; 2],
) -> El {
    let [source, amount, target] = cells_in;
    let lead = strip_nowrap(
        t,
        [
            source.flex(3.0).min_w(0),
            row![amount.flex(1.0).min_w(0)].flex(4.0).min_w(0),
            target.flex(3.0).min_w(0),
        ],
    );
    let end = row![on.w(CONTROL * 1.5), del.w(CONTROL)];
    ui::item(t, id, picked, mark, lead.flex(ALL_THE_ROOM), end)
}

pub(super) fn route_row(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    r: &EditorModRoute,
    picked: bool,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let (part, group, route) = (cx.part, cx.grp, r.index);
    let id = |what: &str| {
        if cx.compact {
            format!("ed-{part}-sf-mtx-{group}-r-{route}{what}")
        } else {
            format!("ed-{part}-mod-r-{route}{what}")
        }
    };
    if ["-row", "", "-tgt"]
        .map(|cell| activated(ui, id(cell)))
        .contains(&true)
    {
        state.selected_mod = ModSelection::Route { group, route };
        ui.request_frame();
    }
    let color = source_color(t, &r.source);
    let reach = (!r.bypassed).then(|| {
        let at = r.depth.mul_add(0.5, 0.5);
        ModReach::new(at.min(0.5), at.max(0.5)).with_color(color)
    });
    let target_label = mod_link::format_target_label(&r.target);
    let mut depth = f64::from(r.depth);
    let mut v = ScalarValue::new(id("-depth"), &mut depth, -1.0..=1.0)
        .label(if cx.compact {
            target_label.clone()
        } else {
            String::new()
        })
        .description(format!("{} to {}", r.source, r.target))
        .default(0.0)
        .bipolar(true)
        .format(|v| format_depth_percent(v as f32, ModPolarity::Bipolar))
        .parse(|s| typed(s, 100.0))
        .widest_text("-100%");
    let bar = ui::param(ui, t, ParamKind::Bar, &mut v, reach);
    drop(v);
    if bar.changed {
        state.selected_mod = ModSelection::Route { group, route };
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
    let (on_cell, changed) = if cx.compact {
        morf_kit_controls::power_toggle_btn(ui, t, id("-byp"), "Bypass route", !r.bypassed)
    } else {
        let mut on = !r.bypassed;
        let shown = if on { "On" } else { "Off" };
        let cell = ui::switch(ui, t, id("-byp"), SwitchKind::Plain, shown, &mut on, true);
        (cell.el, cell.changed)
    };
    if changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetModRouteBypass {
                group,
                route,
                bypassed: !r.bypassed,
            },
        );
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

    if cx.compact {
        let tip = format!("{} modulates {target_label}", r.source);
        let tag = r
            .source
            .strip_prefix("LFO ")
            .or_else(|| r.source.strip_prefix("Envelope "))
            .unwrap_or_else(|| r.source.get(..1).unwrap_or("·"));
        let mark = morf_kit::ink_text(t, tag, morf_kit::Type::Caption, morf_kit::Face::Mono, color);
        let inspect = row![mark]
            .center()
            .w(CONTROL * 0.8)
            .h(CONTROL)
            .id(id("-row"))
            .control(a11y_button(&tip))
            .tip(&tip);
        return row![
            inspect,
            bar.el
                .tip(tip)
                .flex(1.0)
                .min_w(0)
                .opacity(if r.bypassed { 0.5 } else { 1.0 }),
            ui::tight([on_cell, del.el]),
        ]
        .align(Align::Center)
        .h(CONTROL)
        .shrink(0);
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
    let source_display = if r.script_driven {
        format!("{} (Script)", r.source)
    } else {
        r.source.clone()
    };
    let source = cell(
        &source_display,
        id(""),
        format!("Route {} to {target_label}", r.source),
    );
    let target = cell(
        &target_label,
        id("-tgt"),
        format!("Destination {target_label}"),
    );
    matrix_line(
        t,
        &id("-row"),
        (picked, Some(color)),
        [source, bar.el, target],
        [on_cell, del.el],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_protocol::edit::EditorGroup;
    use morf_kit::testing::{Bench, centre};

    struct Rig {
        bench: Bench,
        snap: EditorSnapshot,
        state: WorkbenchUiState,
    }

    impl Rig {
        fn new(routes: &[(&str, &str, f32)], lfo_count: usize) -> Self {
            let lfos = (0..lfo_count)
                .map(|index| EditorLfo {
                    index,
                    wave: (index % 5) as u8,
                    rate_hz: 1.0 + index as f32 * 0.5,
                    ..EditorLfo::default()
                })
                .collect();
            let mut rig = Self {
                bench: Bench::new((1000.0, 700.0)),
                snap: EditorSnapshot {
                    groups: vec![EditorGroup {
                        index: 0,
                        name: "Lead".into(),
                        lfos,
                        ..EditorGroup::default()
                    }],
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
            };
            rig.step(|b, build| b.frame(Input::default(), build));
            rig.step(|b, build| b.frame(Input::default(), build));
            rig
        }

        fn step(
            &mut self,
            act: impl FnOnce(&mut Bench, &mut dyn FnMut(&mut Ui) -> El),
        ) -> Vec<EditOp> {
            let (snap, state) = (&self.snap, &mut self.state);
            let mut out = Vec::new();
            act(&mut self.bench, &mut |ui| {
                let t = kontra_design::kit();
                mod_link::begin(ui, 0, snap, &mut state.mod_link);
                let page = view(
                    ui,
                    &t,
                    snap,
                    0,
                    &mut EditorSelection::default(),
                    state,
                    &mut out,
                );
                let cable = mod_link::cable(ui, &t, "ed-0-mod-patchbay", &state.mod_link);
                stack([page, cable])
            });
            out.into_iter()
                .filter_map(|a| match a {
                    Action::Edit { op, .. } => Some(op),
                    _ => None,
                })
                .collect()
        }

        fn click(&mut self, id: &str) -> Vec<EditOp> {
            let at = centre(self.bench.rect(id));
            let mut ops = self.step(|b, build| b.hover(at, build));
            ops.extend(self.step(|b, build| b.press(at, build)));
            ops.extend(self.step(|b, build| b.release(at, build)));
            ops.extend(self.step(|b, build| b.frame(Input::default(), build)));
            ops
        }
    }

    const SOURCE: &str = "ed-0-mod-src-pill-3";
    const TARGET: &str = "ed-0-mod-tgt-pill-3";

    fn is_patch(ops: &[EditOp]) -> bool {
        matches!(ops, [EditOp::AddModRoute { source, target, .. }]
            if source == MOD_SOURCES[3] && target == MOD_TARGETS[3])
    }

    #[test]
    fn pulling_a_source_onto_a_target_patches_once() {
        let mut rig = Rig::new(&[], 2);
        let from = centre(rig.bench.rect(SOURCE));
        let to = centre(rig.bench.rect(TARGET));
        rig.step(|b, build| b.hover(from, build));
        rig.step(|b, build| b.press(from, build));
        for _ in 0..3 {
            assert!(
                rig.step(|b, build| b.move_held(to, false, build))
                    .is_empty()
            );
        }
        let ops = rig.step(|b, build| b.release(to, build));
        assert!(is_patch(&ops), "{ops:?}");
        assert!(rig.step(|b, build| b.hover(to, build)).is_empty());
    }

    #[test]
    fn clicking_a_source_arms_it_and_clicking_a_target_patches() {
        let mut rig = Rig::new(&[], 2);
        assert!(rig.click(SOURCE).is_empty());
        let ops = rig.click(TARGET);
        assert!(is_patch(&ops), "{ops:?}");
    }

    #[test]
    fn clicking_tiles_switches_single_precision_editor() {
        let mut rig = Rig::new(&[], 4);
        assert!(rig.bench.ui.rect("ed-0-mod-lfo-0-curve").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-lfo-2-curve").is_none());

        let _ = rig.click("ed-0-mod-tile-lfo-2");
        assert!(rig.bench.ui.rect("ed-0-mod-lfo-2-curve").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-lfo-0-curve").is_none());

        let _ = rig.click("ed-0-mod-tile-env");
        assert!(rig.bench.ui.rect("ed-0-mod-env-curve").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-env-a").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-env-s").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-lfo-2-curve").is_none());
    }

    #[test]
    fn matrix_columns_line_up_and_filter_toggles_selected_source() {
        let mut rig = Rig::new(
            &[
                ("LFO 1", "Pitch", 0.24),
                ("Breath (CC2)", "fx:1:drive", 0.75),
                ("Mod Wheel (CC1)", "Filter Resonance", -0.32),
            ],
            2,
        );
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
        // Toggle to "Selected" filter (LFO 1 is selected by default -> only row 0 remains visible).
        let _ = rig.click("ed-0-mod-filter:1");
        assert!(rig.bench.ui.rect("ed-0-mod-r-0-row").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-r-1-row").is_none());
        assert!(rig.bench.ui.rect("ed-0-mod-r-2-row").is_none());
    }

    #[test]
    fn selecting_expression_source_shows_interactive_shaper_curve() {
        let mut rig = Rig::new(
            &[
                (MOD_SOURCES[0], MOD_TARGETS[0], 0.5),
                (MOD_SOURCES[7], MOD_TARGETS[1], 0.5),
            ],
            2,
        );
        let editable = |rig: &Rig| rig.bench.ui.rect("ed-0-mod-shaper-curve").is_some();
        assert!(!editable(&rig));
        let r1 = rig.bench.rect("ed-0-mod-r-1");
        let _ = rig.click("ed-0-mod-r-1");
        assert!(
            editable(&rig),
            "r1={r1:?} selected={:?} shaper={:?}",
            rig.state.selected_mod,
            rig.bench.ui.rect("ed-0-mod-shaper-curve")
        );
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
            let cycle = lfo_cycle(code).expect("a preset has points");
            for i in 0..64 {
                let p = (i as f32 + 0.5) / 64.0;
                let drawn = cycle(p);
                let played = engine_wave(code, p);
                assert!(
                    (drawn - played).abs() < 1e-3,
                    "{} at {p}: {drawn} vs {played}",
                    LFO_CURVE_PRESETS[usize::from(code)].name
                );
            }
        }
        assert!(lfo_cycle(RANDOM).is_none(), "random has no fixed curve");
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

    #[test]
    fn mod_envelope_and_last_lfo_crud_and_route_edit_bar_work() {
        use kontra_protocol::edit::EditorModEnvelope;

        let mut rig = Rig::new(
            &[
                ("LFO 1", "Filter Cutoff", 0.4),
                ("Script Mod 1", "Volume", 0.25),
            ],
            1,
        );
        rig.snap.mod_routes[1].script_driven = true;
        rig.snap.groups[0].mod_envelopes = vec![
            EditorModEnvelope {
                index: 0,
                envelope: EditorEnvelope::default(),
                editable_ahdsr: true,
                kind_label: "AHDSR".into(),
            },
            EditorModEnvelope {
                index: 1,
                envelope: EditorEnvelope {
                    attack_ms: 15.0,
                    hold_ms: 0.0,
                    decay_ms: 300.0,
                    sustain: 0.2,
                    release_ms: 200.0,
                },
                editable_ahdsr: true,
                kind_label: "AHDSR".into(),
            },
            EditorModEnvelope {
                index: 2,
                envelope: EditorEnvelope::default(),
                editable_ahdsr: false,
                kind_label: "DBD".into(),
            },
        ];
        rig.step(|b, build| b.frame(Input::default(), build));
        rig.step(|b, build| b.frame(Input::default(), build));

        // 1. + Env emits AddModEnvelope.
        let ops = rig.click("ed-0-mod-env-add");
        assert!(
            ops.iter()
                .any(|op| matches!(op, EditOp::AddModEnvelope { group: 0, .. })),
            "expected AddModEnvelope: {ops:?}"
        );

        // 2. Selecting Envelope 2 opens editable AHDSR editor (not Amp Env) and Remove emits RemoveModEnvelope.
        let _ = rig.click("ed-0-mod-tile-modenv-1");
        assert!(rig.bench.ui.rect("ed-0-mod-modenv-1-curve").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-modenv-1-a").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-env-a").is_none());
        let ops = rig.click("ed-0-mod-modenv-1-del");
        assert!(
            ops.iter().any(|op| matches!(
                op,
                EditOp::RemoveModEnvelope {
                    group: 0,
                    envelope: 1
                }
            )),
            "expected RemoveModEnvelope(1): {ops:?}"
        );

        // 3. Selecting non-AHDSR Envelope 3 shows read-only preview with zero fake AHDSR param boxes.
        let _ = rig.click("ed-0-mod-tile-modenv-2");
        assert!(rig.bench.ui.rect("ed-0-mod-modenv-2-curve").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-modenv-2-a").is_none());

        // 4. Removing the last LFO is allowed and emits RemoveLfo(0).
        let _ = rig.click("ed-0-mod-tile-lfo-0");
        let ops = rig.click("ed-0-mod-lfo-0-del");
        assert!(
            ops.iter()
                .any(|op| matches!(op, EditOp::RemoveLfo { group: 0, lfo: 0 })),
            "expected RemoveLfo(0): {ops:?}"
        );

        // 5. Selecting regular route 0 shows edit bar and Invert flips depth; script route 1 shows read-only bar.
        let _ = rig.click("ed-0-mod-r-0");
        assert!(rig.bench.ui.rect("ed-0-mod-edit-bar").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-edit-readonly").is_none());
        let ops = rig.click("ed-0-mod-edit-inv");
        assert!(
            ops.iter().any(|op| matches!(
                op,
                EditOp::SetModRouteDepth {
                    group: 0,
                    route: 0,
                    depth
                } if (*depth + 0.4).abs() < 1e-5
            )),
            "expected inverted depth -0.4: {ops:?}"
        );

        let _ = rig.click("ed-0-mod-r-1");
        assert!(rig.bench.ui.rect("ed-0-mod-edit-readonly").is_some());
        assert!(rig.bench.ui.rect("ed-0-mod-edit-bar").is_none());
    }
}
