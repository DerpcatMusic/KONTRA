//! What the workbench keeps between frames, and the readings and edits its views share. Everything it
//! draws comes from `kontra_design::ui`.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use kontra_design::part_color;
use kontra_design::ui::PickerState;
use kontra_protocol::edit::{
    EditOp, EditScope, EditorModRoute, EditorPillar, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::behavior::View as PanView;
use morf_kit::{Tokens, Tone};
use morf_kit_curve::{CurveConstraints, CurveModel, CurveState, CurveSurface, Knot, SegmentMode};
use morf_kit_data::s2_icon_font;
use morf_kit_data::signal_plot::SignalPlotStyle;
use morf_kit_mod::{ModMode, ModPolarity, ModRouteSample, ModTargetSummary};

use super::super::Action;
use super::mod_link::ModLinkState;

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

/// The one modulation object the modulation page shows in full.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(dead_code, reason = "Wave 12 lane 12-3 picks a source by its name")]
pub(super) enum ModSelection {
    #[default]
    None,
    /// A modulator, by the name its routes carry (`LFO 1`, `Amp Env`).
    Source(String),
    /// A route, by its [`EditorModRoute::index`].
    Route { group: usize, route: usize },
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
    /// The searchable `+` list; `fx_picker_target` says which slot it fills.
    #[allow(dead_code, reason = "Wave 12 lane 12-2 opens it")]
    pub(super) fx_picker: PickerState,
    /// The effect of the rack that stands open.
    #[allow(dead_code, reason = "Wave 12 lane 12-2 reads it")]
    pub(super) selected_fx_slot: Option<usize>,

    // Amp AHDSR interactive CurveSurface
    pub(super) amp_env_surface: CurveSurface,
    pub(super) amp_env_model: CurveModel,
    pub(super) amp_env_hash: u64,

    // Modulation matrix, shaper curve & per-LFO MSEG curves
    pub(super) mod_drag_source: Option<String>,
    pub(super) mod_add_src_idx: usize,
    pub(super) mod_add_tgt_idx: usize,
    pub(super) mod_selected_route: Option<usize>,
    pub(super) selected_mod: ModSelection,
    /// The pull of a modulator onto a parameter, on every page.
    pub(super) mod_link: ModLinkState,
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
    /// The line the caret is on, by script slot.
    #[allow(dead_code, reason = "Wave 12 lane 12-4 reads it")]
    pub(super) script_cursor_line: HashMap<u8, usize>,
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
            fx_picker: PickerState::default(),
            selected_fx_slot: None,
            amp_env_surface: CurveSurface::new(amp_state, 0),
            amp_env_model: default_env_curve(),
            amp_env_hash: 0,
            mod_drag_source: None,
            mod_add_src_idx: 0,
            mod_add_tgt_idx: 0,
            mod_selected_route: None,
            selected_mod: ModSelection::None,
            mod_link: ModLinkState::default(),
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
            script_cursor_line: HashMap::new(),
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

/// The number a readout starts with, in its base unit (`1.2 s` is 1200, `8 kHz` is 8000).
pub(super) fn leading_number(text: &str) -> Option<f64> {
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

/// What one plain unit of `val` is in its `readout`: 100 for a percentage, 360 for a phase, 1 where
/// the readout shows the value itself. `None` where the text does not say the value.
pub(super) fn shown_scale(readout: &str, val: f64) -> Option<f64> {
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
pub(super) fn is_spoken(name: &str, readout: &str) -> bool {
    if is_q(name) {
        return true;
    }
    let unit = readout.trim_start_matches(|c: char| !c.is_alphabetic() && c != '\u{b0}');
    matches!(
        unit,
        "ms" | "s" | "Hz" | "kHz" | "st" | "ct" | "x" | "\u{b0}"
    )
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

/// The one spelling of a route's destination, so that two names compare as wholes. A control's short
/// label (`vol`, `Cutoff`) and the host's own aliases (`Filter 1 Cutoff`) read as the same thing;
/// anything else is itself in lower case.
#[must_use]
pub(super) fn target_key(name: &str) -> String {
    let name = name.trim().to_ascii_lowercase();
    let one = match name.as_str() {
        "vol" => "volume",
        "tune" => "pitch",
        "cutoff" | "filtercutoff" | "filter 1 cutoff" => "filter cutoff",
        "resonance" | "reso" | "filter reso" | "filter 1 reso" => "filter resonance",
        "attack" | "amp attack" => "attack time",
        "hold" => "env hold",
        "decay" | "amp decay" => "decay time",
        "sustain" => "env sustain",
        "release" | "amp release" => "release time",
        "lfo 1 rate" => "lfo rate",
        _ => return name,
    };
    one.to_owned()
}

/// Every route into `group`'s `target`, bypassed ones too. The names match whole ([`target_key`]), so
/// `Pan` never takes the routes of `Expansion`.
pub(super) fn routes_into<'a>(
    snap: &'a EditorSnapshot,
    group: usize,
    target: &str,
) -> impl Iterator<Item = &'a EditorModRoute> {
    let key = target_key(target);
    snap.mod_routes
        .iter()
        .filter(move |r| r.group == group && target_key(&r.target) == key)
}

/// Strongest active modulation route into `group`'s `target_key`.
#[must_use]
pub(super) fn strongest_mod_route<'a>(
    snap: &'a EditorSnapshot,
    group: usize,
    target_key: &str,
) -> Option<&'a EditorModRoute> {
    routes_into(snap, group, target_key)
        .filter(|r| !r.bypassed)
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
    let samples: Vec<ModRouteSample> = routes_into(snap, group, target_key)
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
    use super::{
        is_spoken, leading_number, mod_ring_for_target, selected_group, shown_scale,
        strongest_mod_route,
    };
    use kontra_protocol::edit::{
        EditScope, EditorModRoute, EditorRack, EditorSelection, EditorSnapshot,
    };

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
    fn a_target_takes_only_the_routes_that_name_it_whole() {
        let t = kontra_design::Look::GRAPHITE.kit();
        let routes = [
            ("Volume", 0.2),
            ("Filter 2 Cutoff", 0.9),
            ("Expansion", 0.8),
            ("Filter Cutoff", 0.4),
        ];
        let snap = EditorSnapshot {
            mod_routes: routes
                .into_iter()
                .enumerate()
                .map(|(index, (target, depth))| EditorModRoute {
                    index,
                    source: "LFO 1".into(),
                    target: target.into(),
                    depth,
                    ..EditorModRoute::default()
                })
                .collect(),
            ..EditorSnapshot::default()
        };
        let depth = |key| mod_ring_for_target(&t, &snap, 0, key).map(|(depth, _)| depth);
        assert_eq!(depth("vol"), Some(0.2), "a short label is the same target");
        assert_eq!(depth("Cutoff"), Some(0.4), "not the second filter's 0.9");
        assert_eq!(depth("filter 2 cutoff"), Some(0.9));
        for other in ["pan", "filter", "", "o"] {
            assert_eq!(depth(other), None, "{other:?} is part of a name only");
        }
        let strongest = strongest_mod_route(&snap, 0, "Cutoff").map(|r| r.index);
        assert_eq!(strongest, Some(3));
        assert!(mod_ring_for_target(&t, &snap, 1, "vol").is_none());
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
