//! Shared MORF 2 workbench state, value adapters, and zero-violation kit widget helpers.
//!
//! Composes only `morf-kit`, `morf-kit-controls`, `morf-kit-curve`, `morf-kit-data`,
//! `morf-kit-entry`, `morf-kit-mod`, and `morf-kit-overlay` primitives — zero raw
//! drawing, fills, strokes, gaps, pads, or hardcoded pixel sizes.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use kontra_design::{BoolVal, ScalarVal as EditorVal, seam};
use kontra_protocol::edit::{EditOp, EditScope, EditorPillar, EditorSelection, EditorSnapshot};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::behavior::View as PanView;
use morf_kit::container::strip_nowrap;
use morf_kit::{ModSpan, Role, Skin, Tokens, Tone, Type, dot, label, plate, rule};
use morf_kit_controls::{ToggleStyle, Variant, bar_slider, button, toggle};
use morf_kit_curve::{CurveConstraints, CurveModel, CurveState, CurveSurface, Knot, SegmentMode};
use morf_kit_data::s2_icon_font;
use morf_kit_data::signal_plot::SignalPlotStyle;
use morf_kit_mod::{ModMode, ModPolarity};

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
    pub(super) const LABELS: [&'static str; 7] = [
        "Setup",
        "Mapping",
        "FX",
        "Modulation",
        "Macros",
        "Scripts",
        "Profiler",
    ];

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

    // Modulation matrix & shaper curve
    pub(super) mod_drag_source: Option<String>,
    pub(super) mod_add_open: bool,
    pub(super) mod_add_src_idx: usize,
    pub(super) mod_add_tgt_idx: usize,
    pub(super) mod_selected_route: Option<usize>,
    pub(super) mod_route_polarity: HashMap<usize, ModPolarity>,
    pub(super) mod_route_mode: HashMap<usize, ModMode>,
    pub(super) mod_shaper_surface: CurveSurface,
    pub(super) mod_shaper_model: CurveModel,
    pub(super) mod_shaper_init: bool,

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
    pub(super) report_copied: bool,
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
            mod_add_open: false,
            mod_add_src_idx: 0,
            mod_add_tgt_idx: 0,
            mod_selected_route: None,
            mod_route_polarity: HashMap::new(),
            mod_route_mode: HashMap::new(),
            mod_shaper_surface: CurveSurface::new(shaper_state, 0),
            mod_shaper_model: default_shaper_curve(),
            mod_shaper_init: false,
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
            report_copied: false,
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

fn bar_el(
    ui: &mut Ui,
    t: &Tokens,
    v: &mut EditorVal,
    parse: impl Fn(&str) -> Option<f64>,
    modulation: Option<(f32, Tone)>,
) -> El {
    let mut bar = bar_slider(v).spread().parse_with(parse);
    if let Some((delta, tone)) = modulation
        && delta.abs() > 1e-4
    {
        bar = bar.modulated(ModSpan::new(delta).with_tone(tone));
    }
    bar.el(ui, t)
}

/// A flush parameter bar: name at the left, value at the right, modulation along the foot.
/// Returns `(el, next_value, changed)`. A value can be typed only where the readout shows
/// the value itself; a percentage or pan side resets on a double click instead.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn kit_bar(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    name: &str,
    val: f64,
    (lo, hi, default): (f64, f64, f64),
    readout: &str,
    modulation: Option<(f32, Tone)>,
) -> (El, f64, bool) {
    let mut v =
        EditorVal::new(id, name, val, lo, hi, default, readout).bipolar(lo < 0.0 && hi > 0.0);
    let typed = leading_number(readout).is_some_and(|n| (n - val).abs() < 0.06);
    let parse = |text: &str| {
        leading_number(text)
            .filter(|_| typed)
            .map(|n| (n.clamp(lo, hi) - lo) / (hi - lo))
    };
    let el = bar_el(ui, t, &mut v, parse, modulation);
    (el, v.value, v.changed)
}

/// A [`kit_bar`] from zero to `hi` whose travel follows the cube root, so short times and low
/// frequencies get most of the bar. `val` is in the readout's base unit (ms or Hz).
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn kit_bar_tapered(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    name: &str,
    val: f64,
    (hi, default): (f64, f64),
    readout: &str,
    modulation: Option<(f32, Tone)>,
) -> (El, f64, bool) {
    let top = hi.cbrt();
    let mut v = EditorVal::new(id, name, val.cbrt(), 0.0, top, default.cbrt(), readout);
    let parse = |text: &str| leading_number(text).map(|n| n.clamp(0.0, hi).cbrt() / top);
    let el = bar_el(ui, t, &mut v, parse, modulation);
    let next = if v.changed { v.value.powi(3) } else { val };
    (el, next, v.changed)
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

#[must_use]
pub(super) fn selected_group(sel: &EditorSelection) -> usize {
    match sel.scope {
        EditScope::Group { group, .. } | EditScope::Zone { group, .. } => group,
        _ => 0,
    }
}

#[must_use]
pub(super) fn target_groups(snap: &EditorSnapshot, all: bool, fallback: usize) -> Vec<usize> {
    if all {
        snap.groups.iter().map(|g| g.index).collect()
    } else {
        vec![fallback]
    }
}

/// Returns summed active modulation depth for a given group + target substring.
#[must_use]
pub(super) fn mod_delta_for_target(
    snap: &EditorSnapshot,
    group: usize,
    target_key: &str,
) -> Option<f32> {
    mod_ring_for_target(snap, group, target_key).map(|(delta, _)| delta)
}

/// Maps a modulation source name to a distinct KODA-style MORF 2 semantic ring tone.
#[must_use]
pub(super) fn mod_source_tone(source: &str) -> Tone {
    let lower = source.to_ascii_lowercase();
    if lower.contains("vel") {
        Tone::Success
    } else if lower.contains("lfo 2")
        || lower.contains("lfo2")
        || lower.contains("after")
        || lower.contains("mpe")
    {
        Tone::Danger
    } else if lower.contains("lfo")
        || lower.contains("wheel")
        || lower.contains("cc")
        || lower.contains("env")
    {
        Tone::Warning
    } else {
        Tone::Accent
    }
}

/// Returns summed active modulation depth AND dominant source tone for a group + target substring.
#[must_use]
pub(super) fn mod_ring_for_target(
    snap: &EditorSnapshot,
    group: usize,
    target_key: &str,
) -> Option<(f32, Tone)> {
    let needle = target_key.to_ascii_lowercase();
    let mut sum = 0.0f32;
    let mut dominant: Option<(f32, Tone)> = None;
    for r in &snap.mod_routes {
        if r.group == group && !r.bypassed && r.target.to_ascii_lowercase().contains(&needle) {
            sum += r.depth;
            let mag = r.depth.abs();
            if dominant.is_none_or(|(best, _)| mag > best) {
                dominant = Some((mag, mod_source_tone(&r.source)));
            }
        }
    }
    dominant.map(|(_, tone)| (sum.clamp(-1.0, 1.0), tone))
}

/// Pure-token vertical color accent notch for KODA-style articulation/group rows.
#[must_use]
pub(super) fn accent_notch(t: &Tokens, color: Color) -> El {
    plate(color, []).w(t.stroke.bold).h(t.space.l).shrink(0)
}

/// Distinct pure-token color palette for articulations/keyswitches (zero color literals).
#[must_use]
pub(super) fn articulation_color(t: &Tokens, index: usize) -> Color {
    let accent = t.tone(Tone::Accent);
    let success = t.tone(Tone::Success);
    let warning = t.tone(Tone::Warning);
    let danger = t.tone(Tone::Danger);
    match index % 6 {
        0 => danger,
        1 => success,
        2 => warning,
        3 => accent,
        4 => accent.mix(success, 0.5),
        _ => accent.mix(danger, 0.5),
    }
}

/// Distinct pure-token color palette for buses/signals (zero color literals).
#[must_use]
pub(super) fn bus_color(t: &Tokens, index: usize) -> Color {
    let accent = t.tone(Tone::Accent);
    let success = t.tone(Tone::Success);
    let warning = t.tone(Tone::Warning);
    let dim = t.tone(Tone::Dim);
    match index % 4 {
        0 => accent,
        1 => success,
        2 => warning,
        _ => accent.mix(dim, 0.35),
    }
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
    use super::leading_number;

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
}
