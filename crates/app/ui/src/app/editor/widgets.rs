//! Shared MORF 2 workbench state, value adapters, and zero-violation kit widget helpers.
//!
//! Composes only `morf-kit`, `morf-kit-controls`, `morf-kit-curve`, `morf-kit-data`,
//! `morf-kit-entry`, `morf-kit-mod`, and `morf-kit-overlay` primitives — zero raw
//! drawing, fills, strokes, gaps, pads, or hardcoded pixel sizes.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use kontra_design::{
    BoolVal, KNOB_STYLE, KnobSize, ScalarVal as EditorVal, framed, note_name, on_raised,
    part_color, seam,
};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorModRoute, EditorPillar, EditorRack, EditorSelection,
    EditorSnapshot,
};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::behavior::View as PanView;
use morf_kit::container::strip_nowrap;
use morf_kit::{ModReach, Role, Skin, Tokens, Tone, Type, Value, dot, label, plate, rule};
use morf_kit_controls::{
    ControlFace, ToggleStyle, Variant, bar_slider, button, knob, toggle, value,
};
use morf_kit_curve::{CurveConstraints, CurveModel, CurveState, CurveSurface, Knot, SegmentMode};
use morf_kit_data::s2_icon_font;
use morf_kit_data::signal_plot::SignalPlotStyle;
use morf_kit_mod::{
    ModBadgeAction, ModDepthBadge, ModMode, ModPolarity, ModRouteSample, ModTargetSummary,
    format_depth_percent, mod_depth_badge,
};

use super::super::Action;

/// Progressive-disclosure top-level workbench tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) enum WorkbenchTab {
    #[default]
    SignalFlow,
    MapWave,
    FxBuses,
    Modulation,
    MacrosUi,
    Scripts,
    Profiler,
}

impl WorkbenchTab {
    pub(super) const LABELS: [&'static str; 7] =
        ["Setup", "Map", "FX", "Mod", "Macros", "Script", "Perf"];

    #[must_use]
    pub(super) const fn index(self) -> usize {
        match self {
            Self::SignalFlow => 0,
            Self::MapWave => 1,
            Self::FxBuses => 2,
            Self::Modulation => 3,
            Self::MacrosUi => 4,
            Self::Scripts => 5,
            Self::Profiler => 6,
        }
    }

    #[must_use]
    pub(super) const fn from_index(i: usize) -> Self {
        match i {
            1 => Self::MapWave,
            2 => Self::FxBuses,
            3 => Self::Modulation,
            4 => Self::MacrosUi,
            5 => Self::Scripts,
            6 => Self::Profiler,
            _ => Self::SignalFlow,
        }
    }

    #[must_use]
    pub(super) const fn from_pillar(pillar: EditorPillar) -> Self {
        match pillar {
            EditorPillar::SignalFlow => Self::SignalFlow,
            EditorPillar::Components => Self::MapWave,
            EditorPillar::Processing => Self::FxBuses,
            EditorPillar::Modulation => Self::Modulation,
            EditorPillar::Scripting => Self::Scripts,
        }
    }

    #[must_use]
    pub(super) const fn to_pillar(self) -> Option<EditorPillar> {
        match self {
            Self::SignalFlow => Some(EditorPillar::SignalFlow),
            Self::MapWave => Some(EditorPillar::Components),
            Self::FxBuses => Some(EditorPillar::Processing),
            Self::Modulation => Some(EditorPillar::Modulation),
            Self::Scripts => Some(EditorPillar::Scripting),
            Self::MacrosUi | Self::Profiler => None,
        }
    }
}

/// Target for the structure tree's right-click context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TreeContextTarget {
    Bus(usize),
    Group(usize),
    Zone { group: usize, zone: usize },
}

/// Per-LFO interactive MSEG curve editing state.
pub(super) struct LfoCurveState {
    pub(super) surface: CurveSurface,
    pub(super) model: CurveModel,
    pub(super) snap_hash: u64,
}

impl LfoCurveState {
    pub(super) fn new(model: CurveModel, snap_hash: u64) -> Self {
        let mut st = CurveState::new();
        st.ruler_height = 0.0;
        Self {
            surface: CurveSurface::new(st, 0),
            model,
            snap_hash,
        }
    }
}

/// Transient UI state owned per part via `ui.local::<WorkbenchUiState>(id)`.
pub(super) struct WorkbenchUiState {
    pub(super) initialized: bool,
    pub(super) sub_tab: WorkbenchTab,
    pub(super) last_pillar: EditorPillar,
    pub(super) tree_split: f32,

    // Tree inline rename, filter, articulation filter & context menu
    pub(super) renaming_group: Option<usize>,
    pub(super) rename_buf: String,
    pub(super) tree_filter: String,
    pub(super) tree_art_filter: Option<usize>,
    pub(super) tree_collapsed_groups: std::collections::HashSet<usize>,
    pub(super) tree_menu_target: Option<TreeContextTarget>,
    pub(super) tree_menu_open: bool,
    pub(super) tree_menu_pos: Point,

    // Setup view
    pub(super) setup_master_open: bool,
    pub(super) setup_fx_reorder_mode: bool,

    // Mapping & Wave workbench
    pub(super) automap_open: bool,
    pub(super) automap_paths: Vec<String>,
    pub(super) automap_draft: String,
    pub(super) add_zone_path: String,
    pub(super) add_zone_hint: Option<String>,
    pub(super) wave_zero_cross_snap: bool,
    pub(super) wave_loop_mode: usize,
    pub(super) wave_loop_zone: Option<(usize, usize)>,
    pub(super) wave_slice_norm: f32,
    pub(super) wave_view: PanView,
    pub(super) wave_view_zone: Option<(usize, usize)>,

    // FX chain picker & reorder
    pub(super) fx_picker_target: Option<(EditScope, u8)>,
    pub(super) fx_picker_open: bool,
    pub(super) fx_reorder_from: Option<(EditScope, usize)>,

    // Amp AHDSR interactive CurveSurface
    pub(super) amp_env_surface: CurveSurface,
    pub(super) amp_env_model: CurveModel,
    pub(super) amp_env_hash: u64,

    // Modulation matrix, shaper curve & per-LFO MSEG curves
    pub(super) mod_drag_source: Option<String>,
    pub(super) mod_add_src_idx: usize,
    pub(super) mod_add_tgt_idx: usize,
    pub(super) mod_selected_route: Option<usize>,
    pub(super) mod_shaper_surface: CurveSurface,
    pub(super) mod_shaper_model: CurveModel,
    pub(super) mod_shaper_init: bool,
    pub(super) lfo_curves: HashMap<(usize, usize), LfoCurveState>,

    // Macros & UI builder
    pub(super) macro_new_name: String,
    pub(super) macro_selected: usize,
    pub(super) macro_bind_target_idx: usize,
    pub(super) macro_bind_min: f32,
    pub(super) macro_bind_max: f32,
    pub(super) macro_live_vals: HashMap<usize, f32>,

    // Script editor explicit draft buffer (never floods SetScriptSource per keystroke)
    pub(super) script_drafts: HashMap<u8, String>,
    pub(super) script_synced_rev: HashMap<u8, u64>,
    pub(super) script_dirty: HashMap<u8, bool>,
    pub(super) script_active_line: HashMap<u8, usize>,
    // Profiler
}

impl Default for WorkbenchUiState {
    fn default() -> Self {
        let mut amp_state = CurveState::new();
        amp_state.ruler_height = 0.0;
        let mut shaper_state = CurveState::new();
        shaper_state.ruler_height = 0.0;
        Self {
            initialized: false,
            sub_tab: WorkbenchTab::SignalFlow,
            last_pillar: EditorPillar::SignalFlow,
            tree_split: 0.24,
            renaming_group: None,
            rename_buf: String::new(),
            tree_filter: String::new(),
            tree_art_filter: None,
            tree_collapsed_groups: std::collections::HashSet::new(),
            tree_menu_target: None,
            tree_menu_open: false,
            tree_menu_pos: Point::new(0.0, 0.0),
            setup_master_open: false,
            setup_fx_reorder_mode: false,
            automap_open: false,
            automap_paths: Vec::new(),
            automap_draft: String::new(),
            add_zone_path: String::new(),
            add_zone_hint: None,
            wave_zero_cross_snap: true,
            wave_loop_mode: 1,
            wave_loop_zone: None,
            wave_slice_norm: 0.5,
            wave_view: PanView::default(),
            wave_view_zone: None,
            fx_picker_target: None,
            fx_picker_open: false,
            fx_reorder_from: None,
            amp_env_surface: CurveSurface::new(amp_state, 0),
            amp_env_model: default_env_curve(),
            amp_env_hash: 0,
            mod_drag_source: None,
            mod_add_src_idx: 0,
            mod_add_tgt_idx: 0,
            mod_selected_route: None,
            mod_shaper_surface: CurveSurface::new(shaper_state, 0),
            mod_shaper_model: default_shaper_curve(),
            mod_shaper_init: false,
            lfo_curves: HashMap::new(),
            macro_new_name: String::new(),
            macro_selected: 0,
            macro_bind_target_idx: 0,
            macro_bind_min: 0.0,
            macro_bind_max: 1.0,
            macro_live_vals: HashMap::new(),
            script_drafts: HashMap::new(),
            script_synced_rev: HashMap::new(),
            script_dirty: HashMap::new(),
            script_active_line: HashMap::new(),
        }
    }
}

#[must_use]
pub(super) fn default_env_curve() -> CurveModel {
    CurveModel::new(
        vec![
            Knot::new(0.0, 0.0, SegmentMode::Smooth),
            Knot::new(0.12, 1.0, SegmentMode::Smooth),
            Knot::new(0.24, 1.0, SegmentMode::Smooth),
            Knot::new(0.55, 0.72, SegmentMode::Smooth),
            Knot::new(1.0, 0.0, SegmentMode::Smooth),
        ],
        CurveConstraints::envelope(),
    )
}

#[must_use]
pub(super) fn default_shaper_curve() -> CurveModel {
    CurveModel::new(
        vec![
            Knot::new(0.0, 0.0, SegmentMode::Smooth),
            Knot::new(0.25, 0.25, SegmentMode::Smooth),
            Knot::new(0.5, 0.5, SegmentMode::Smooth),
            Knot::new(0.75, 0.75, SegmentMode::Smooth),
            Knot::new(1.0, 1.0, SegmentMode::Smooth),
        ],
        CurveConstraints::envelope(),
    )
}

/// Edge-to-edge surface: a tonal plane with square corners and no padding of its own.
pub(in crate::app) fn plane(t: &Tokens, role: Role, el: El) -> El {
    Skin::new(role).apply(t, el).radius(0)
}

/// Rows and bands stacked with nothing between them.
pub(in crate::app) fn stacked(children: impl IntoIterator<Item = El>) -> El {
    col(children).align(Align::Stretch).shrink(0)
}

/// One control-high row of a flush region: `start` and `end` at either side, no surface.
pub(in crate::app) fn line(
    t: &Tokens,
    start: impl IntoIterator<Item = El>,
    end: impl IntoIterator<Item = El>,
) -> El {
    strip_nowrap(t, start.into_iter().chain([spacer()]).chain(end))
        .min_h(t.size.control)
        .pad((t.space.m, 0.0))
        .shrink(0)
}

/// The title strip of a region: a [`line`] one plane above the stage it heads.
pub(in crate::app) fn band(
    t: &Tokens,
    start: impl IntoIterator<Item = El>,
    end: impl IntoIterator<Item = El>,
) -> El {
    plane(t, Role::Group, line(t, start, end))
}

/// The one picked slot or strip among its neighbours: raised, with a quiet frame.
pub(in crate::app) fn picked(el: El) -> El {
    framed(on_raised(el).radius(0))
}

/// The name of a region, for the `start` of its [`line`].
pub(in crate::app) fn title(t: &Tokens, text: &str) -> El {
    label(t, text)
        .ty(Type::Caption)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .shrink(0)
}

/// Regions side by side in equal columns, one hairline between neighbours. A child that already
/// has a `flex` share keeps it.
pub(in crate::app) fn columns(children: impl IntoIterator<Item = El>) -> El {
    let mut out = Vec::new();
    for child in children {
        if !out.is_empty() {
            out.push(seam());
        }
        let share = if child.grow > 1.0 { child.grow } else { 1.0 };
        out.push(child.flex(share).min_w(0));
    }
    row(out).align(Align::Stretch).shrink(0)
}

/// Param boxes in a tight column, left of the canvas whose numbers they hold; see [`beside_rail`].
/// `named` rails spell their names out and take the room for it; the others go by a letter. The width
/// is fixed, so a reading that grows moves nothing.
pub(in crate::app) fn param_rail(
    t: &Tokens,
    named: bool,
    boxes: impl IntoIterator<Item = El>,
) -> El {
    let mut rows = Vec::new();
    for el in boxes {
        rows.extend([el, rule(t)]);
    }
    let across = if named { 6.0 } else { 4.0 };
    plane(t, Role::Group, col(rows).align(Align::Stretch))
        .w(t.size.control * across)
        .shrink(0)
}

/// `canvas` with its [`param_rail`] at the left, one hairline between them.
pub(in crate::app) fn beside_rail(rail: El, canvas: El) -> El {
    row![rail, seam(), canvas.flex(1.0).min_w(0)]
        .align(Align::Stretch)
        .shrink(0)
}

/// Equal cells, `across` to a row, with hairlines between them.
pub(in crate::app) fn cell_grid(t: &Tokens, cells: Vec<El>, across: usize) -> El {
    let across = across.max(1);
    let mut rows = Vec::new();
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        if !rows.is_empty() {
            rows.push(rule(t));
        }
        let mut cols: Vec<El> = cells.by_ref().take(across).collect();
        while cols.len() < across {
            cols.push(spacer());
        }
        rows.push(columns(cols).min_h(t.size.control));
    }
    stacked(rows)
}

/// The number a readout starts with, in its base unit (`1.2 s` is 1200, `8 kHz` is 8000).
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

/// The reach of a modulation `depth` from `at`, in its source's colour; `None` when it is nil.
fn reach(at: f64, modulation: Option<(f32, Color)>) -> Option<ModReach> {
    let (depth, color) = modulation.filter(|(depth, _)| depth.abs() > 1e-4)?;
    let at = at as f32;
    let to = at + depth;
    Some(ModReach::new(at.min(to), at.max(to)).with_color(color))
}

fn bar_el(
    ui: &mut Ui,
    t: &Tokens,
    v: &mut EditorVal,
    parse: impl Fn(&str) -> Option<f64>,
    modulation: Option<(f32, Color)>,
) -> El {
    let reach = reach(v.norm(), modulation);
    let mut bar = bar_slider(v).spread().parse_with(parse);
    if let Some(reach) = reach {
        bar = bar.modulated(reach);
    }
    bar.el(ui, t)
}

/// The machined dial, for the few values a view is about: a macro, a filter's cutoff, a drive.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn hero_knob(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    name: &str,
    val: f64,
    (lo, hi, default): (f64, f64, f64),
    readout: &str,
    modulation: Option<(f32, Color)>,
) -> (El, f64, bool) {
    let mut t = t.clone();
    t.size.knob = KnobSize::Hero.px();
    let mut v = EditorVal::new(id, name, val, lo, hi, default, readout);
    let reach = reach(v.norm(), modulation);
    let mut dial = knob(ui, &t, &mut v).style(KNOB_STYLE);
    if let Some(reach) = reach {
        dial = dial.mod_reach(reach);
    }
    let el = dial
        .el()
        .cursor(Cursor::NsResize)
        .tip(format!("{name}: {readout}"))
        .shrink(0);
    (el, v.value, v.changed)
}

/// Dials in equal shares of one row, with room around them.
pub(in crate::app) fn knob_row(t: &Tokens, knobs: impl IntoIterator<Item = El>) -> El {
    let shares = knobs
        .into_iter()
        .map(|k| row![k].justify(Justify::Center).flex(1.0).min_w(0));
    row(shares)
        .align(Align::Center)
        .pad((t.space.s, t.space.s))
        .shrink(0)
}

/// Whether an effect is played by this parameter, and so gets a dial.
fn is_hero(name: &str) -> bool {
    ["cutoff", "resonance", "drive", "mix", "wet"]
        .iter()
        .any(|hero| name.eq_ignore_ascii_case(hero))
}

/// The most dials one effect shows.
const MAX_HEROES: usize = 4;

/// An effect's parameters: a row of dials for the ones it is played by, then a box for each time,
/// frequency or ratio and a bar for each level or amount.
#[allow(clippy::too_many_arguments)]
pub(super) fn effect_controls(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    id_prefix: &str,
    scope: EditScope,
    fx: &EditorEffectSlot,
    out: &mut Vec<Action>,
) -> (Option<El>, Vec<El>) {
    // Routes land on groups: a bus or instrument effect has none.
    let group = match fx.rack {
        EditorRack::Group(group) => Some(group),
        _ => None,
    };
    let (mut knobs, mut bars) = (Vec::new(), Vec::new());
    for pm in &fx.params {
        let readout = if pm.display.is_empty() {
            format!("{:.0}%", pm.norm * 100.0)
        } else {
            pm.display.clone()
        };
        let hero = knobs.len() < MAX_HEROES && is_hero(&pm.name);
        let id = Id::from(format!("{id_prefix}-s-{}-p-{}", fx.slot, pm.id));
        let at = f64::from(pm.norm);
        let range = (0.0, 1.0, f64::from(pm.default_norm));
        let ring = group.and_then(|g| mod_ring_for_target(t, snap, g, &pm.name));
        let (mut el, value, changed) = if hero {
            hero_knob(ui, t, id, &pm.name, at, range, &readout, ring)
        } else if is_spoken(&pm.name, &readout) {
            scalar_box(ui, t, id, (&pm.name, &pm.name), at, range, &readout, ring)
        } else {
            kit_bar(ui, t, id, &pm.name, at, range, &readout, ring)
        };
        if changed {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 20, usize::from(fx.slot), usize::from(pm.id)),
                EditOp::SetEffectParam {
                    scope,
                    slot: fx.slot,
                    param: pm.id,
                    value: value as f32,
                },
            );
        }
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
        if hero { &mut knobs } else { &mut bars }.push(el);
    }
    ((!knobs.is_empty()).then(|| knob_row(t, knobs)), bars)
}

/// A MIDI note by name (`F#3`) or number.
fn typed_note(text: &str) -> Option<f64> {
    let text = text.trim();
    (0..=127u8)
        .find(|&n| note_name(n).eq_ignore_ascii_case(text))
        .map(f64::from)
        .or_else(|| text.parse().ok())
}

/// What one plain unit of `val` is in its `readout`: 100 for a percentage, 360 for a phase, 1 where
/// the readout shows the value itself. `None` where the text does not say the value.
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

/// Whether `name` is an equaliser band's or a filter's Q: a plain ratio, without a unit.
pub(super) fn is_q(name: &str) -> bool {
    name.rsplit(' ').next() == Some("Q")
}

/// Whether a reading is a number one would say, a time, a frequency, a pitch or a ratio, and so
/// stands in a box. A level or an amount is a share of its range, and keeps its bar.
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

/// The no-fill face: `shown` at the left, the reading at the right, nothing behind them. The pointer
/// frames it; modulation runs along its foot in the source's colour.
fn box_el(
    ui: &mut Ui,
    t: &Tokens,
    v: &mut EditorVal,
    shown: &str,
    parse: impl Fn(&str) -> Option<f64>,
    modulation: Option<(f32, Color)>,
) -> El {
    let id = v.hit_id();
    let (name, readout) = (v.name(), v.text());
    let mut t = t.clone();
    // A field is a well; without a level to show it lies flush on the panel plane instead.
    t.color.well = t.color.surface;
    // The face marks its level with a line of this width, and its caret too: it has only the caret.
    if !ui.focused(id.join("value")) {
        t.stroke.regular = 0.0;
    }
    let reach = reach(v.norm(), modulation);
    let el = value(v)
        .face(ControlFace::Pill)
        .accent(Tone::Surface)
        .label(shown)
        .parse_with(parse)
        .el(ui, &t)
        .radius(0)
        .control(A11y::new(name.as_str(), "slider").value(readout.as_str()));
    let el = if shown == name { el } else { el.tip(name) };
    let el = if ui.hovered(id) || ui.active(id) {
        framed(el)
    } else {
        el
    };
    let Some(reach) = reach else {
        return el.min_w(0);
    };
    let (lo, hi) = (reach.lo.clamp(0.0, 1.0), reach.hi.clamp(0.0, 1.0));
    let foot = row![
        row![].flex(lo),
        plate(reach.color.unwrap_or_else(|| t.tone(Tone::Dim)), []).flex(hi - lo),
        row![].flex(1.0 - hi)
    ]
    .align(Align::Stretch)
    .h(t.space.xxs);
    stack![
        el.w(Len::Pct(100.0)),
        col![spacer(), foot]
            .align(Align::Stretch)
            .w(Len::Pct(100.0))
            .h(Len::Pct(100.0))
            .pass_through()
    ]
    .min_w(0)
}

/// The no-fill box for a whole number one would speak: a key, a velocity, a sample position. It drags
/// up and down, and a double click types.
pub(in crate::app) fn param_box(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    name: &str,
    val: f64,
    (lo, hi, default): (f64, f64, f64),
    readout: &str,
) -> (El, f64, bool) {
    let steps = (hi - lo).round().max(1.0) as usize;
    let mut v = EditorVal::new(id, name, val, lo, hi, default, readout).steps(steps);
    let parse = |text: &str| {
        typed_note(text)
            .or_else(|| leading_number(text))
            .map(|n| (n.clamp(lo, hi) - lo) / (hi - lo))
    };
    let el = box_el(ui, t, &mut v, name, parse, None).flex(1.0);
    (el, v.value, v.changed)
}

/// A [`param_box`] for a continuous value. `shown` is the name as drawn, `name` in full: a rail beside
/// an envelope says `A` and answers to `Attack`.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn scalar_box(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    (shown, name): (&str, &str),
    val: f64,
    (lo, hi, default): (f64, f64, f64),
    readout: &str,
    modulation: Option<(f32, Color)>,
) -> (El, f64, bool) {
    let mut v = EditorVal::new(id, name, val, lo, hi, default, readout);
    let scale = shown_scale(readout, val);
    let parse =
        |text: &str| Some(((leading_number(text)? / scale?).clamp(lo, hi) - lo) / (hi - lo));
    let el = box_el(ui, t, &mut v, shown, parse, modulation);
    (el, v.value, v.changed)
}

/// A [`scalar_box`] from zero to `hi` whose travel follows the cube root, so short times
/// and low frequencies get most of it.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn scalar_box_tapered(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    (shown, name): (&str, &str),
    val: f64,
    (hi, default): (f64, f64),
    readout: &str,
    modulation: Option<(f32, Color)>,
) -> (El, f64, bool) {
    let top = hi.cbrt();
    let mut v = EditorVal::new(id, name, val.cbrt(), 0.0, top, default.cbrt(), readout);
    let parse = |text: &str| leading_number(text).map(|n| n.clamp(0.0, hi).cbrt() / top);
    let el = box_el(ui, t, &mut v, shown, parse, modulation);
    let next = if v.changed { v.value.powi(3) } else { val };
    (el, next, v.changed)
}

/// A flush parameter bar: name at the left, value at the right, modulation along the foot.
/// Returns `(el, next_value, changed)`. A value can be typed only where the readout says it
/// ([`shown_scale`]); a pan side resets on a double click instead.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn kit_bar(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    name: &str,
    val: f64,
    (lo, hi, default): (f64, f64, f64),
    readout: &str,
    modulation: Option<(f32, Color)>,
) -> (El, f64, bool) {
    let mut v =
        EditorVal::new(id, name, val, lo, hi, default, readout).bipolar(lo < 0.0 && hi > 0.0);
    let scale = shown_scale(readout, val);
    let parse =
        |text: &str| Some(((leading_number(text)? / scale?).clamp(lo, hi) - lo) / (hi - lo));
    let el = bar_el(ui, t, &mut v, parse, modulation);
    (el, v.value, v.changed)
}

/// Builds a compact neutral or toned toggle button.
pub(super) fn kit_toggle(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    text: &str,
    on: bool,
    style: ToggleStyle,
) -> (El, bool) {
    let mut v = BoolVal::new(id, text, on);
    let el = toggle(ui, t, &mut v)
        .label(text)
        .style(style)
        .compact()
        .el();
    (el, v.changed)
}

fn kit_btn(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    text: &str,
    variant: Variant,
    tone: Tone,
) -> (El, bool) {
    let b = button(ui, t, id, text)
        .label(text)
        .variant(variant)
        .tone(tone);
    let clicked = b.clicked();
    (b.el(), clicked)
}

/// Primary accent button (at most one per region).
pub(super) fn kit_btn_primary(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    text: &str,
) -> (El, bool) {
    kit_btn(ui, t, id, text, Variant::Solid, Tone::Accent)
}

/// Quiet tonal button (secondary action).
pub(super) fn kit_btn_soft(ui: &mut Ui, t: &Tokens, id: impl Into<Id>, text: &str) -> (El, bool) {
    kit_btn(ui, t, id, text, Variant::Soft, Tone::Ink)
}

/// Subtle ghost button (inline compact action).
pub(super) fn kit_btn_ghost(ui: &mut Ui, t: &Tokens, id: impl Into<Id>, text: &str) -> (El, bool) {
    kit_btn(ui, t, id, text, Variant::Ghost, Tone::Ink)
}

/// Destructive tonal button (remove/delete action).
pub(super) fn kit_btn_danger(ui: &mut Ui, t: &Tokens, id: impl Into<Id>, text: &str) -> (El, bool) {
    kit_btn(ui, t, id, text, Variant::Ghost, Tone::Danger)
}

/// Quiet `+` that says what it adds.
pub(super) fn kit_btn_add(ui: &mut Ui, t: &Tokens, id: impl Into<Id>, name: &str) -> (El, bool) {
    let b = button(ui, t, id, name)
        .label("+")
        .variant(Variant::Ghost)
        .tone(Tone::Ink);
    let clicked = b.clicked();
    (b.el().tip(name.to_owned()), clicked)
}

/// Derives a pure token-driven `SignalPlotStyle` (zero color literals).
#[must_use]
pub(super) fn plot_style(t: &Tokens, accent_tone: Tone) -> SignalPlotStyle {
    let ink1 = t.tone(Tone::Ink);
    let panel = t.tone(Tone::Surface);
    let accent = t.tone(accent_tone);
    let mono = t
        .fonts
        .mono
        .clone()
        .or_else(kontra_design::mono_font)
        .unwrap_or_else(s2_icon_font);
    SignalPlotStyle {
        plot: t.tone(Tone::Well),
        panel,
        ink1,
        ink2: t.tone(Tone::Dim),
        accent,
        wave_stops: Some([
            ink1.mix(accent, 0.25),
            ink1.mix(panel, 0.22),
            ink1.mix(panel, 0.36),
        ]),
        font: mono,
        symbols: s2_icon_font(),
        corner: t.radius.control,
        border: t.tone(Tone::Well),
        border_width: 0.0,
    }
}

/// Status dot using MORF 2 kit `dot`.
#[must_use]
pub(super) fn status_dot(t: &Tokens, bypassed: bool, faults: u32) -> El {
    let tone = if bypassed {
        Tone::Dim
    } else if faults > 0 {
        Tone::Warning
    } else {
        Tone::Success
    };
    dot(t, tone)
}

#[must_use]
pub(super) fn hash_val<T: Hash>(v: &T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

pub(super) fn emit_edit(out: &mut Vec<Action>, part: usize, tx_id: u64, op: EditOp) {
    out.push(Action::Edit { part, tx_id, op });
}

/// The group an edit goes to. `None` while a bus is selected: a bus has no group parameters, and
/// showing another group's in their place would edit it unseen.
#[must_use]
pub(super) fn selected_group(sel: &EditorSelection) -> Option<usize> {
    match sel.scope {
        EditScope::Group { group, .. }
        | EditScope::Zone { group, .. }
        | EditScope::Rack {
            rack: EditorRack::Group(group),
            ..
        } => Some(group),
        EditScope::Bus { .. }
        | EditScope::Rack {
            rack: EditorRack::Bus(_),
            ..
        } => None,
        _ => Some(0),
    }
}

/// What a view of group parameters shows while a bus is selected.
#[must_use]
pub(super) fn no_group(t: &Tokens) -> El {
    row![title(t, "Select a group")].center().h(t.size.control)
}

#[must_use]
pub(super) fn target_groups(snap: &EditorSnapshot, all: bool, fallback: usize) -> Vec<usize> {
    if all {
        snap.groups.iter().map(|g| g.index).collect()
    } else {
        vec![fallback]
    }
}

/// The series slot of a modulator's kind: teal for an LFO, violet for an envelope, `None` for what
/// is played. Status tones stay out of it.
#[must_use]
pub(super) fn source_slot(source: &str) -> Option<u8> {
    let kind = source.to_ascii_lowercase();
    if kind.contains("lfo") {
        Some(2)
    } else if kind.contains("env") {
        Some(6)
    } else {
        None
    }
}

/// The colour of a modulator's kind, neutral for what is played.
#[must_use]
pub(super) fn source_color(t: &Tokens, source: &str) -> Color {
    source_slot(source).map_or_else(|| t.tone(Tone::Dim), |slot| t.color.series(slot))
}

/// A bus's own colour, the same in the tree, the strips and the inspector.
#[must_use]
pub(super) fn bus_color(index: usize) -> Color {
    part_color(index)
}

/// Strongest active modulation route into `group`'s `target_key`.
#[must_use]
pub(super) fn strongest_mod_route<'a>(
    snap: &'a EditorSnapshot,
    group: usize,
    target_key: &str,
) -> Option<&'a EditorModRoute> {
    let needle = target_key.to_ascii_lowercase();
    snap.mod_routes
        .iter()
        .filter(|r| {
            r.group == group && !r.bypassed && r.target.to_ascii_lowercase().contains(&needle)
        })
        .max_by(|a, b| a.depth.abs().total_cmp(&b.depth.abs()))
}

/// Sentinel palette slot for neutral played modulators inside [`ModRouteSample`].
const NEUTRAL_MOD_SLOT: u8 = u8::MAX;

/// The summed depth of the routes into `group`'s `target_key`, and the colour of the deepest one,
/// aggregated through [`ModTargetSummary::from_routes`].
#[must_use]
pub(super) fn mod_ring_for_target(
    t: &Tokens,
    snap: &EditorSnapshot,
    group: usize,
    target_key: &str,
) -> Option<(f32, Color)> {
    let needle = target_key.to_ascii_lowercase();
    let samples: Vec<ModRouteSample> = snap
        .mod_routes
        .iter()
        .filter(|r| r.group == group && r.target.to_ascii_lowercase().contains(&needle))
        .map(|r| ModRouteSample {
            depth: r.depth,
            live_offset: 0.0,
            polarity: if source_slot(&r.source) == Some(2) {
                ModPolarity::Bipolar
            } else {
                ModPolarity::Unipolar
            },
            mode: ModMode::Add,
            tone_slot: source_slot(&r.source).unwrap_or(NEUTRAL_MOD_SLOT),
            enabled: !r.bypassed,
        })
        .collect();
    let summary = ModTargetSummary::from_routes(0.5, &samples);
    if summary.active_count == 0 {
        return None;
    }
    let color = match summary.primary_tone_slot {
        Some(slot) if slot != NEUTRAL_MOD_SLOT => t.color.series(slot),
        _ => t.tone(Tone::Dim),
    };
    Some((summary.net_delta, color))
}

/// Pure-token vertical color accent notch for KODA-style articulation/group rows.
#[must_use]
pub(super) fn accent_notch(t: &Tokens, color: Color) -> El {
    plate(color, []).w(t.stroke.bold).h(t.space.l).shrink(0)
}

#[must_use]
pub(super) fn drag_tx_id(part: usize, kind: u64, a: usize, b: usize) -> u64 {
    ((part as u64 + 1) << 48) | (kind << 32) | (((a as u64) & 0xFFFF) << 16) | ((b as u64) & 0xFFFF)
}

#[must_use]
pub(super) fn format_pan(pan: f64) -> String {
    let pct = (pan * 100.0).round() as i32;
    if pct.abs() <= 1 {
        "C".to_owned()
    } else if pct < 0 {
        format!("L{}", -pct)
    } else {
        format!("R{pct}")
    }
}

#[must_use]
pub(super) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::{is_spoken, leading_number, selected_group, shown_scale, typed_note};
    use kontra_protocol::edit::{EditScope, EditorRack, EditorSelection};

    #[test]
    fn typed_readouts_read_back_in_their_base_unit() {
        for (text, want) in [
            ("42 ms", Some(42.0)),
            ("1.20 s", Some(1200.0)),
            ("8.00 kHz", Some(8000.0)),
            ("-1.2 dB", Some(-1.2)),
            ("+3", Some(3.0)),
            ("L22", None),
            ("C", None),
        ] {
            assert_eq!(leading_number(text), want, "{text}");
        }
    }

    #[test]
    fn a_reading_types_back_only_in_the_unit_it_shows() {
        for (text, val, want) in [
            ("78%", 0.78, Some(100.0)),
            ("0%", 0.0, Some(100.0)),
            ("90\u{b0}", 0.25, Some(360.0)),
            ("4.80 Hz", 4.8, Some(1.0)),
            ("L22", -0.22, None),
            // An effect's own scale: the readout is not the normalized value.
            ("250 ms", 0.4, None),
        ] {
            assert_eq!(shown_scale(text, val), want, "{text}");
        }
    }

    #[test]
    fn times_and_pitches_are_spoken_and_levels_are_not() {
        assert!(is_spoken("LoMid Q", "1.41") && !is_spoken("Resonance", "0.50"));
        for text in [
            "42 ms", "1.20 s", "8.00 kHz", "+0.0 st", "1.00x", "90\u{b0}",
        ] {
            assert!(is_spoken("Any", text), "{text}");
        }
        for text in ["-1.2 dB", "78%", "L22", "C", "0.50", "On"] {
            assert!(!is_spoken("Any", text), "{text}");
        }
    }

    #[test]
    fn a_note_reads_back_from_its_name_or_number() {
        for n in 0..=127u8 {
            assert_eq!(typed_note(&kontra_design::note_name(n)), Some(f64::from(n)));
            assert_eq!(typed_note(&n.to_string()), Some(f64::from(n)));
        }
        assert_eq!(typed_note("H9"), None);
    }

    #[test]
    fn a_selected_bus_never_stands_for_a_group() {
        let of = |scope| {
            selected_group(&EditorSelection {
                scope,
                ..EditorSelection::default()
            })
        };
        let rack = |rack| EditScope::Rack { part: 0, rack };
        assert_eq!(of(EditScope::Bus { part: 0, bus: 2 }), None);
        assert_eq!(of(rack(EditorRack::Bus(2))), None);
        assert_eq!(of(rack(EditorRack::Group(3))), Some(3));
        assert_eq!(of(EditScope::Group { part: 0, group: 3 }), Some(3));
        assert_eq!(of(EditScope::Part(0)), Some(0));
    }
}
