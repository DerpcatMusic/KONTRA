//! Shared MORF 2 workbench state, value adapters, and zero-violation kit widget helpers.
//!
//! Composes only `morf-kit`, `morf-kit-controls`, `morf-kit-curve`, `morf-kit-data`,
//! `morf-kit-entry`, `morf-kit-mod`, and `morf-kit-overlay` primitives — zero raw
//! drawing, fills, strokes, gaps, pads, or hardcoded pixel sizes.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use kontra_design::{BoolVal, ScalarVal as EditorVal};
use kontra_protocol::edit::{EditOp, EditScope, EditorPillar, EditorSelection, EditorSnapshot};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::behavior::View as PanView;
use morf_kit::container::{self, field_row, strip_nowrap};
use morf_kit::{Face, ModSpan, Tokens, Tone, Type, dot, label, plate};
use morf_kit_controls::{KnobStyle, ToggleStyle, Variant, button, knob, slider, toggle};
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

    // Tree inline rename, filter, articulation filter & context menu
    pub(super) renaming_group: Option<usize>,
    pub(super) rename_buf: String,
    pub(super) tree_filter: String,
    pub(super) tree_art_filter: Option<usize>,
    pub(super) tree_collapsed_groups: std::collections::HashSet<usize>,
    pub(super) tree_menu_target: Option<TreeContextTarget>,
    pub(super) tree_menu_open: bool,
    pub(super) tree_menu_pos: Point,

    // Setup view collapsible cards
    pub(super) setup_master_open: bool,
    pub(super) setup_amp_open: bool,
    pub(super) setup_env_open: bool,
    pub(super) setup_fx_open: bool,
    pub(super) setup_fx_reorder_mode: bool,
    pub(super) setup_lfo_open: bool,
    pub(super) setup_mod_open: bool,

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
            setup_amp_open: true,
            setup_env_open: true,
            setup_fx_open: true,
            setup_fx_reorder_mode: false,
            setup_lfo_open: false,
            setup_mod_open: true,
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

/// Builds a sleek single-label MORF 2 rotary knob with optional KODA-style outer
/// modulation ring (`ModSpan` + `KnobStyle::mod_lane`).
///
/// `morf_kit_controls::knob` already renders its own single label (`val.label()`) and
/// formatted value readout (`val.text()`) directly beneath the dial — never wrap it in
/// duplicate label or readout text rows.
#[must_use]
fn kit_knob(
    ui: &mut Ui,
    t: &Tokens,
    val: &mut EditorVal,
    mod_delta: Option<f32>,
    mod_tone: Option<Tone>,
    bipolar: bool,
) -> El {
    let mut style = KnobStyle::from_tokens(t);
    let mut k = knob(ui, t, val).bipolar(bipolar);
    if let Some(delta) = mod_delta
        && delta.abs() > 1e-4
    {
        let _ = ring_arc_angles(delta, ModPolarity::Bipolar);
        style.mod_lane = 0.08;
        let span = match mod_tone {
            Some(tone) => ModSpan::new(delta).with_tone(tone),
            None => ModSpan::new(delta),
        };
        k = k.style(style).mod_span(span);
    }
    k.el()
}

/// Shorthand for `EditorVal::new` + [`kit_knob`], returning `(el, next_value, changed)`.
#[allow(clippy::too_many_arguments)]
pub(super) fn kit_knob_val(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    title: &str,
    val: f64,
    (lo, hi, default): (f64, f64, f64),
    readout: &str,
    mod_delta: Option<f32>,
) -> (El, f64, bool) {
    let mut v = EditorVal::new(id, title, val, lo, hi, default, readout);
    let el = kit_knob(ui, t, &mut v, mod_delta, None, lo < 0.0 && hi > 0.0);
    (el, v.value, v.changed)
}

/// Like [`kit_knob_val`], with an explicit KODA-style colored modulation ring tone
/// (derived from the active modulator source).
#[allow(clippy::too_many_arguments)]
pub(super) fn kit_knob_toned(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    title: &str,
    val: f64,
    (lo, hi, default): (f64, f64, f64),
    readout: &str,
    mod_info: Option<(f32, Tone)>,
) -> (El, f64, bool) {
    let mut v = EditorVal::new(id, title, val, lo, hi, default, readout);
    let (delta, tone) = match mod_info {
        Some((d, tn)) => (Some(d), Some(tn)),
        None => (None, None),
    };
    let el = kit_knob(ui, t, &mut v, delta, tone, lo < 0.0 && hi > 0.0);
    (el, v.value, v.changed)
}

/// Builds a tokenized horizontal slider with label and mono readout.
#[must_use]
fn kit_slider(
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

/// Shorthand for `EditorVal::new` + [`kit_slider`], returning `(el, next_value, changed)`.
#[allow(clippy::too_many_arguments)]
pub(super) fn kit_slider_val(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    title: &str,
    val: f64,
    (lo, hi, default, steps): (f64, f64, f64, usize),
    readout: &str,
) -> (El, f64, bool) {
    let mut v = EditorVal::new(id, title, val, lo, hi, default, readout).steps(steps);
    let el = kit_slider(ui, t, &mut v, title, readout, None);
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

/// Shared Volume / Pan / Tune rotary knob triplet with live modulation rings.
pub(super) fn kit_mix_knobs(
    ui: &mut Ui,
    t: &Tokens,
    prefix: &str,
    labels: [&str; 3],
    values: &mut [f64; 3],
    mod_deltas: [Option<f32>; 3],
) -> (bool, El) {
    let (k_vol, v0, c0) = kit_knob_val(
        ui,
        t,
        format!("{prefix}-vol"),
        labels[0],
        values[0],
        (-60.0, 12.0, 0.0),
        &format!("{:+.1} dB", values[0]),
        mod_deltas[0],
    );
    let (k_pan, v1, c1) = kit_knob_val(
        ui,
        t,
        format!("{prefix}-pan"),
        labels[1],
        values[1],
        (-1.0, 1.0, 0.0),
        &format_pan(values[1]),
        mod_deltas[1],
    );
    let (k_tune, v2, c2) = kit_knob_val(
        ui,
        t,
        format!("{prefix}-tune"),
        labels[2],
        values[2],
        (-24.0, 24.0, 0.0),
        &format!("{:+.1} st", values[2]),
        mod_deltas[2],
    );
    *values = [v0, v1, v2];
    (c0 || c1 || c2, container::strip(t, [k_vol, k_pan, k_tune]))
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
    plate(color, [])
        .w(t.stroke.bold)
        .h(t.space.l)
        .pill()
        .shrink(0)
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

/// Formats a MIDI note (`0..=127`) into scientific pitch notation (`24 -> "C1"`, `60 -> "C4"`).
#[must_use]
pub(super) fn midi_note_label(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let pitch = NAMES.get(usize::from(note % 12)).copied().unwrap_or("C");
    let octave = i16::from(note / 12) - 1;
    format!("{pitch}{octave}")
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
