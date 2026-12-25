//! Shared MORF 2 workbench state, value adapters, and zero-violation kit widget helpers.
//!
//! Composes only `morf-kit`, `morf-kit-controls`, `morf-kit-curve`, `morf-kit-data`,
//! `morf-kit-entry`, `morf-kit-mod`, and `morf-kit-overlay` primitives — zero raw
//! drawing, fills, strokes, gaps, pads, or hardcoded pixel sizes.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use kontra_protocol::edit::{EditOp, EditScope, EditorPillar, EditorSelection, EditorSnapshot};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::container::{self, block_of, field_row, strip_nowrap};
use morf_kit::{Face, ModSpan, Tokens, Tone, Type, Value, dot, label};
use morf_kit_controls::{ToggleStyle, Variant, button, knob, slider, toggle};
use morf_kit_curve::{CurveConstraints, CurveModel, CurveState, CurveSurface, Knot, SegmentMode};
use morf_kit_data::s2_icon_font;
use morf_kit_data::signal_plot::SignalPlotStyle;
use morf_kit_mod::{ModMode, ModPolarity, ring_arc_angles};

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
        "Signal Flow",
        "Map & Wave",
        "FX & Buses",
        "Modulation",
        "Macros & UI",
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

    // Tree inline rename & context menu
    pub(super) renaming_group: Option<usize>,
    pub(super) rename_buf: String,
    pub(super) tree_menu_target: Option<TreeContextTarget>,
    pub(super) tree_menu_open: bool,
    pub(super) tree_menu_pos: Point,

    // Mapping & Wave workbench
    pub(super) automap_open: bool,
    pub(super) automap_paths: Vec<String>,
    pub(super) automap_draft: String,
    pub(super) add_zone_path: String,
    pub(super) wave_zero_cross_snap: bool,
    pub(super) wave_loop_mode: usize,
    pub(super) wave_slice_norm: f32,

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
            tree_menu_target: None,
            tree_menu_open: false,
            tree_menu_pos: Point::new(0.0, 0.0),
            automap_open: false,
            automap_paths: Vec::new(),
            automap_draft: String::new(),
            add_zone_path: String::new(),
            wave_zero_cross_snap: true,
            wave_loop_mode: 1,
            wave_slice_norm: 0.5,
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

/// Continuous or stepped `morf_kit::Value` adapter for editor controls.
pub(super) struct EditorVal {
    id: Id,
    name: String,
    pub(super) value: f64,
    min: f64,
    max: f64,
    default: f64,
    bipolar: bool,
    steps: usize,
    display: String,
    pub(super) changed: bool,
}

impl EditorVal {
    #[must_use]
    pub(super) fn new(
        id: impl Into<Id>,
        name: impl Into<String>,
        value: f64,
        min: f64,
        max: f64,
        default: f64,
        display: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            value: value.clamp(min, max),
            min,
            max,
            default: default.clamp(min, max),
            bipolar: false,
            steps: 0,
            display: display.into(),
            changed: false,
        }
    }

    #[must_use]
    pub(super) const fn bipolar(mut self, bipolar: bool) -> Self {
        self.bipolar = bipolar;
        self
    }

    #[must_use]
    pub(super) const fn steps(mut self, steps: usize) -> Self {
        self.steps = steps;
        self
    }

    fn to_norm(&self, plain: f64) -> f64 {
        let span = self.max - self.min;
        if span.abs() <= f64::EPSILON {
            0.0
        } else {
            ((plain - self.min) / span).clamp(0.0, 1.0)
        }
    }
}

impl Value for EditorVal {
    fn id(&self) -> String {
        self.name.clone()
    }

    fn name(&self) -> String {
        self.name.clone()
    }

    fn hit_id(&self) -> Id {
        self.id
    }

    fn label(&self) -> Cow<'static, str> {
        Cow::Owned(self.name.clone())
    }

    fn norm(&self) -> f64 {
        self.to_norm(self.value)
    }

    fn default_norm(&self) -> f64 {
        self.to_norm(self.default)
    }

    fn bipolar(&self) -> bool {
        self.bipolar
    }

    fn steps(&self) -> usize {
        self.steps
    }

    fn text(&self) -> String {
        self.display.clone()
    }

    fn parse(&self, text: &str) -> Option<f64> {
        let cleaned: String = text
            .chars()
            .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
            .collect();
        let v: f64 = cleaned.parse().ok()?;
        Some(self.to_norm(v))
    }

    fn begin(&mut self) {}

    fn set(&mut self, norm: f64) {
        let clamped = norm.clamp(0.0, 1.0);
        let next = self.min + clamped * (self.max - self.min);
        if (next - self.value).abs() > 1e-6 {
            self.value = next;
            self.changed = true;
        }
    }

    fn end(&mut self) {}
}

/// Boolean switch `morf_kit::Value` adapter for `morf_kit_controls::toggle`.
pub(super) struct BoolVal {
    id: Id,
    name: String,
    pub(super) on: bool,
    pub(super) changed: bool,
}

impl BoolVal {
    #[must_use]
    pub(super) fn new(id: impl Into<Id>, name: impl Into<String>, on: bool) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            on,
            changed: false,
        }
    }
}

impl Value for BoolVal {
    fn id(&self) -> String {
        self.name.clone()
    }

    fn name(&self) -> String {
        self.name.clone()
    }

    fn hit_id(&self) -> Id {
        self.id
    }

    fn label(&self) -> Cow<'static, str> {
        Cow::Owned(self.name.clone())
    }

    fn norm(&self) -> f64 {
        if self.on { 1.0 } else { 0.0 }
    }

    fn steps(&self) -> usize {
        1
    }

    fn text(&self) -> String {
        if self.on { "On" } else { "Off" }.to_owned()
    }

    fn begin(&mut self) {}

    fn set(&mut self, norm: f64) {
        let next = norm >= 0.5;
        if next != self.on {
            self.on = next;
            self.changed = true;
        }
    }

    fn end(&mut self) {}
}

/// Builds a tokenized MORF 2 rotary knob cell with label, optional modulation ring span,
/// and mono numeric readout.
#[must_use]
pub(super) fn kit_knob(
    ui: &mut Ui,
    t: &Tokens,
    val: &mut EditorVal,
    title: &str,
    readout: &str,
    mod_delta: Option<f32>,
) -> El {
    let mut k = knob(ui, t, val);
    if let Some(delta) = mod_delta
        && delta.abs() > 1e-4
    {
        let _ = ring_arc_angles(delta, ModPolarity::Bipolar);
        k = k.mod_span(ModSpan::new(delta));
    }
    block_of(
        t,
        [
            label(t, title).ty(Type::Caption).tone(Tone::Dim).el(),
            k.el(),
            label(t, readout)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el(),
        ],
    )
    .align(Align::Center)
}

/// Builds a tokenized horizontal slider with label and mono readout.
#[must_use]
pub(super) fn kit_slider(
    ui: &mut Ui,
    t: &Tokens,
    val: &mut EditorVal,
    title: &str,
    readout: &str,
    mod_delta: Option<f32>,
) -> El {
    let mut s = slider(ui, t, val);
    if let Some(delta) = mod_delta
        && delta.abs() > 1e-4
    {
        s = s.mod_span(ModSpan::new(delta));
    }
    let body = strip_nowrap(
        t,
        [
            s.el().grow(1.0),
            label(t, readout)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el()
                .shrink(0),
        ],
    )
    .grow(1.0);
    field_row(t, title, body)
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

/// Primary accent button (at most one per region).
pub(super) fn kit_btn_primary(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    text: &str,
) -> (El, bool) {
    let b = button(ui, t, id, text)
        .label(text)
        .variant(Variant::Solid)
        .tone(Tone::Accent);
    let clicked = b.clicked();
    (b.el(), clicked)
}

/// Quiet tonal button (secondary action).
pub(super) fn kit_btn_soft(ui: &mut Ui, t: &Tokens, id: impl Into<Id>, text: &str) -> (El, bool) {
    let b = button(ui, t, id, text)
        .label(text)
        .variant(Variant::Soft)
        .tone(Tone::Ink);
    let clicked = b.clicked();
    (b.el(), clicked)
}

/// Subtle ghost button (inline compact action).
pub(super) fn kit_btn_ghost(ui: &mut Ui, t: &Tokens, id: impl Into<Id>, text: &str) -> (El, bool) {
    let b = button(ui, t, id, text)
        .label(text)
        .variant(Variant::Ghost)
        .tone(Tone::Ink);
    let clicked = b.clicked();
    (b.el(), clicked)
}

/// Destructive tonal button (remove/delete action).
pub(super) fn kit_btn_danger(ui: &mut Ui, t: &Tokens, id: impl Into<Id>, text: &str) -> (El, bool) {
    let b = button(ui, t, id, text)
        .label(text)
        .variant(Variant::Ghost)
        .tone(Tone::Danger);
    let clicked = b.clicked();
    (b.el(), clicked)
}

/// Shared Volume / Pan / Tune rotary knob triplet with live modulation rings.
pub(super) fn kit_mix_knobs(
    ui: &mut Ui,
    t: &Tokens,
    prefix: &str,
    labels: [&str; 3],
    values: &mut [f64; 3],
    mod_deltas: [Option<f32>; 3],
) -> (bool, El) {
    let vol_text = format!("{:+.1} dB", values[0]);
    let pan_text = format_pan(values[1]);
    let tune_text = format!("{:+.1} st", values[2]);

    let mut vol_v = EditorVal::new(
        format!("{prefix}-vol"),
        labels[0],
        values[0],
        -60.0,
        12.0,
        0.0,
        &vol_text,
    );
    let mut pan_v = EditorVal::new(
        format!("{prefix}-pan"),
        labels[1],
        values[1],
        -1.0,
        1.0,
        0.0,
        &pan_text,
    )
    .bipolar(true);
    let mut tune_v = EditorVal::new(
        format!("{prefix}-tune"),
        labels[2],
        values[2],
        -24.0,
        24.0,
        0.0,
        &tune_text,
    )
    .bipolar(true);

    let k_vol = kit_knob(ui, t, &mut vol_v, labels[0], &vol_text, mod_deltas[0]);
    let k_pan = kit_knob(ui, t, &mut pan_v, labels[1], &pan_text, mod_deltas[1]);
    let k_tune = kit_knob(ui, t, &mut tune_v, labels[2], &tune_text, mod_deltas[2]);

    values[0] = vol_v.value;
    values[1] = pan_v.value;
    values[2] = tune_v.value;

    let changed = vol_v.changed || pan_v.changed || tune_v.changed;
    (changed, container::strip(t, [k_vol, k_pan, k_tune]))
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
    let needle = target_key.to_ascii_lowercase();
    let mut sum = 0.0f32;
    let mut any = false;
    for r in &snap.mod_routes {
        if r.group == group && !r.bypassed && r.target.to_ascii_lowercase().contains(&needle) {
            sum += r.depth;
            any = true;
        }
    }
    any.then(|| sum.clamp(-1.0, 1.0))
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
