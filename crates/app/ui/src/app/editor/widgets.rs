//! What the workbench keeps between frames, and the readings and edits its views share. Everything it
//! draws comes from `kontra_design::ui`.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};

use kontra_design::part_color;
use kontra_design::ui::{self, EffectKind, PickerState, TextSize, TextTone};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorModRoute, EditorPillar, EditorRack, EditorSelection, EditorSnapshot,
    EditorZone, LoopMode,
};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::behavior::View as PanView;
use morf_kit::{Face, Tokens, Tone, Type, label};
use morf_kit_curve::{CurveConstraints, CurveModel, CurveState, CurveSurface, Knot, SegmentMode};
use morf_kit_data::s2_icon_font;
use morf_kit_data::signal_plot::SignalPlotStyle;
use morf_kit_mod::{ModMode, ModPolarity, ModRouteSample, ModTargetSummary};

use super::super::Action;
use super::mod_link::ModLinkState;

/// Four-tool Edit workbench navigation (`Map · Sound · Mod · Script`).
///
/// Full FX routing and bus mixing live in Mix; [`WorkbenchTab::MixInspector`] handles direct
/// `EditorPillar::Processing` entry without adding a fifth tab to the Edit strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) enum WorkbenchTab {
    Map,
    #[default]
    Sound,
    Mod,
    Script,
    MixInspector,
}

impl WorkbenchTab {
    pub(super) const LABELS: [&'static str; 4] = ["Map", "Sound", "Mod", "Script"];

    #[must_use]
    pub(super) const fn index(self) -> usize {
        match self {
            Self::Map => 0,
            Self::Sound | Self::MixInspector => 1,
            Self::Mod => 2,
            Self::Script => 3,
        }
    }

    #[must_use]
    pub(super) const fn from_index(i: usize) -> Self {
        match i {
            0 => Self::Map,
            1 => Self::Sound,
            2 => Self::Mod,
            3 => Self::Script,
            _ => Self::Sound,
        }
    }

    #[must_use]
    pub(super) const fn from_pillar(pillar: EditorPillar) -> Self {
        match pillar {
            EditorPillar::Components => Self::Map,
            EditorPillar::SignalFlow => Self::Sound,
            EditorPillar::Processing => Self::MixInspector,
            EditorPillar::Modulation => Self::Mod,
            EditorPillar::Scripting => Self::Script,
        }
    }

    #[must_use]
    pub(super) const fn to_pillar(self) -> EditorPillar {
        match self {
            Self::Map => EditorPillar::Components,
            Self::Sound => EditorPillar::SignalFlow,
            Self::MixInspector => EditorPillar::Processing,
            Self::Mod => EditorPillar::Modulation,
            Self::Script => EditorPillar::Scripting,
        }
    }
}

/// Report only processing sites confirmed by the prepared rack.
pub(super) fn effect_title<'a>(
    snap: &EditorSnapshot,
    fx: &'a kontra_protocol::edit::EditorEffectSlot,
) -> std::borrow::Cow<'a, str> {
    if let EditorRack::Group(i) = fx.rack
        && let Some(g) = snap.groups.iter().find(|g| g.index == i)
        && let Some(bit) = 1u8.checked_shl(u32::from(fx.slot))
    {
        if g.voice_inserts & bit != 0 {
            return format!("{} · Voice", fx.kind).into();
        }
        if g.sum_inserts & bit != 0 {
            return format!("{} · Sum", fx.kind).into();
        }
    }
    fx.kind.as_str().into()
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
///
/// Single source of truth for source tiles, badges, precision editor, and route matrix highlight.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) enum ModSelection {
    #[default]
    None,
    /// A modulator, by the name its routes carry (`LFO 1`, `Amp Env`, `Macro 1`).
    Source(String),
    /// A route, by its [`EditorModRoute::index`].
    Route { group: usize, route: usize },
}

impl ModSelection {
    #[must_use]
    pub(super) const fn selected_route_in(&self, group: usize) -> Option<usize> {
        match *self {
            Self::Route { group: g, route } if g == group => Some(route),
            _ => None,
        }
    }
}

/// Transient UI state owned per part via `ui.local::<WorkbenchUiState>(id)`.
pub(in crate::app) struct WorkbenchUiState {
    pub(super) instrument: Option<(usize, u64)>,
    pub(super) initialized: bool,
    pub(super) sub_tab: WorkbenchTab,
    pub(super) last_pillar: EditorPillar,
    pub(super) tree_split: f32,
    pub(super) last_valid_group: Option<usize>,
    pub(super) explicit_root: bool,

    // Tree inline rename, filter, articulation filter & context menu
    pub(super) renaming_group: Option<usize>,
    pub(super) rename_buf: String,
    pub(super) tree_filter: String,
    pub(super) tree_art_filter: Option<usize>,
    pub(super) tree_collapsed_groups: std::collections::HashSet<usize>,
    pub(super) tree_menu_target: Option<TreeContextTarget>,
    pub(super) tree_menu_open: bool,
    pub(super) tree_menu_pos: Point,

    // Sound view
    pub(super) setup_graph_open: bool,
    pub(super) setup_master_open: bool,

    // Unified Zone Selection (shared across Tree, Map Grid, and Lanes)
    pub(super) zone_selection_group: Option<usize>,
    pub(super) selected_zones: BTreeSet<usize>,
    pub(super) primary_zone: Option<usize>,
    pub(super) zone_anchor: Option<usize>,
    pub(super) last_zone_scope: Option<EditScope>,

    // Mapping & Wave workbench
    pub(super) automap_open: bool,
    pub(super) automap_paths: Vec<String>,
    pub(super) automap_draft: String,
    pub(super) add_zone_path: String,
    pub(super) add_zone_hint: Option<String>,
    pub(super) wave_zero_cross_snap: bool,
    pub(super) wave_loop_mode: usize,
    pub(super) wave_loop_sync: Option<(usize, usize, u64, LoopMode)>,
    pub(super) wave_slice_norm: f32,
    /// Independent pan/zoom viewports for Map sample bed vs Lanes view.
    pub(super) wave_view_map: PanView,
    pub(super) wave_view_map_zone: Option<(usize, usize)>,
    pub(super) wave_view_lanes: PanView,
    pub(super) wave_view_lanes_group: Option<usize>,
    /// Resizable bottom Sample Bed share (`0.22..=0.65`, default `0.35`) and full-stage Expand flag.
    pub(super) wave_split: f32,
    pub(super) wave_expanded: bool,

    // FX chain picker & reorder
    pub(super) fx_picker_target: Option<(EditScope, u8)>,
    pub(super) fx_picker_open: bool,
    pub(super) fx_reorder_from: Option<(EditScope, usize)>,
    /// The searchable `+` list; `fx_picker_target` says which slot it fills.
    pub(super) fx_picker: PickerState,
    /// The effect of the rack that stands open.
    pub(super) selected_fx_slot: Option<usize>,

    // Amp AHDSR interactive CurveSurface
    pub(super) amp_env_surface: CurveSurface,
    pub(super) amp_env_model: CurveModel,
    pub(super) amp_env_hash: u64,

    // Modulation matrix, shaper curve & per-LFO MSEG curves
    pub(super) mod_add_src_idx: usize,
    pub(super) mod_add_tgt_idx: usize,
    pub(super) selected_mod: ModSelection,
    /// The pull of a modulator onto a parameter, on every page.
    pub(super) mod_link: ModLinkState,
    pub(super) mod_shaper_surface: CurveSurface,
    pub(super) mod_shaper_model: CurveModel,
    pub(super) mod_shaper_init: bool,
    pub(super) lfo_curves: HashMap<(usize, usize), LfoCurveState>,

    // Macro binding inspector (inside Mod)
    pub(super) macro_selected: usize,
    pub(super) macro_bind_target_idx: usize,
    pub(super) macro_bind_min: f32,
    pub(super) macro_bind_max: f32,
    pub(super) macro_live_vals: HashMap<usize, f32>,

    // Script editor explicit draft buffer (never floods SetScriptSource per keystroke)
    pub(super) script_drafts: HashMap<u8, String>,
    pub(super) script_synced_rev: HashMap<u8, u64>,
    pub(super) script_dirty: HashMap<u8, bool>,
    /// `(snapshot_revision_at_send, compiled_source)` awaiting host ack before clearing dirty.
    pub(super) script_pending_compile: HashMap<u8, (u64, String)>,
    pub(super) script_active_line: HashMap<u8, usize>,
    pub(super) script_cursor_line: HashMap<u8, usize>,
    pub(super) script_insert_open: bool,
    pub(super) script_inspector_open: bool,
    pub(super) script_slot_full_notice: bool,
}

impl Default for WorkbenchUiState {
    fn default() -> Self {
        let mut amp_state = CurveState::new();
        amp_state.ruler_height = 0.0;
        let mut shaper_state = CurveState::new();
        shaper_state.ruler_height = 0.0;
        Self {
            instrument: None,
            initialized: false,
            sub_tab: WorkbenchTab::Sound,
            last_pillar: EditorPillar::SignalFlow,
            tree_split: 0.20,
            last_valid_group: None,
            explicit_root: false,
            renaming_group: None,
            rename_buf: String::new(),
            tree_filter: String::new(),
            tree_art_filter: None,
            tree_collapsed_groups: std::collections::HashSet::new(),
            tree_menu_target: None,
            tree_menu_open: false,
            tree_menu_pos: Point::new(0.0, 0.0),
            setup_graph_open: false,
            setup_master_open: false,
            zone_selection_group: None,
            selected_zones: BTreeSet::new(),
            primary_zone: None,
            zone_anchor: None,
            last_zone_scope: None,
            automap_open: false,
            automap_paths: Vec::new(),
            automap_draft: String::new(),
            add_zone_path: String::new(),
            add_zone_hint: None,
            wave_zero_cross_snap: true,
            wave_loop_mode: 1,
            wave_loop_sync: None,
            wave_slice_norm: 0.5,
            wave_view_map: PanView::default(),
            wave_view_map_zone: None,
            wave_view_lanes: PanView::default(),
            wave_view_lanes_group: None,
            wave_split: 0.35,
            wave_expanded: false,
            fx_picker_target: None,
            fx_picker_open: false,
            fx_reorder_from: None,
            fx_picker: PickerState::default(),
            selected_fx_slot: None,
            amp_env_surface: CurveSurface::new(amp_state, 0),
            amp_env_model: default_env_curve(),
            amp_env_hash: 0,
            mod_add_src_idx: 0,
            mod_add_tgt_idx: 0,
            selected_mod: ModSelection::None,
            mod_link: ModLinkState::default(),
            mod_shaper_surface: CurveSurface::new(shaper_state, 0),
            mod_shaper_model: default_shaper_curve(),
            mod_shaper_init: false,
            lfo_curves: HashMap::new(),
            macro_selected: 0,
            macro_bind_target_idx: 0,
            macro_bind_min: 0.0,
            macro_bind_max: 1.0,
            macro_live_vals: HashMap::new(),
            script_drafts: HashMap::new(),
            script_synced_rev: HashMap::new(),
            script_dirty: HashMap::new(),
            script_pending_compile: HashMap::new(),
            script_active_line: HashMap::new(),
            script_cursor_line: HashMap::new(),
            script_insert_open: false,
            script_inspector_open: true,
            script_slot_full_notice: false,
        }
    }
}

impl WorkbenchUiState {
    /// Clears zone selection (e.g. when selecting a group directly without a zone).
    pub(super) fn clear_zone_selection(&mut self, grp: Option<usize>) {
        self.zone_selection_group = grp;
        self.selected_zones.clear();
        self.primary_zone = None;
        self.zone_anchor = None;
    }

    /// Plain selection of a single zone from any surface (Tree, Grid, or Lanes): replaces BOTH
    /// primary and the multi-select set together so batch fields and waveform always target the
    /// exact same zone.
    pub(super) fn select_zone_plain(
        &mut self,
        part_u8: u8,
        grp: usize,
        zone_index: usize,
        selection: &mut EditorSelection,
    ) {
        self.zone_selection_group = Some(grp);
        self.selected_zones.clear();
        self.selected_zones.insert(zone_index);
        self.primary_zone = Some(zone_index);
        self.zone_anchor = Some(zone_index);
        self.last_valid_group = Some(grp);
        self.explicit_root = false;
        let scope = EditScope::Zone {
            part: part_u8,
            group: grp,
            zone: zone_index,
        };
        selection.scope = scope;
        selection.active_rack = EditorRack::Group(grp);
        self.last_zone_scope = Some(scope);
    }

    /// Unified zone click handler (plain, Shift-range, Ctrl/Cmd-toggle) shared by Tree, Grid, and
    /// Lanes. Guarantees `primary_zone` is ALWAYS a member of `selected_zones` (or `None` when the
    /// selection set is empty).
    pub(super) fn select_zone_click(
        &mut self,
        ui: &Ui,
        part_u8: u8,
        grp: usize,
        zone_index: usize,
        ordered_zones: &[usize],
        selection: &mut EditorSelection,
    ) {
        let mods = ui.mods();
        if self.zone_selection_group != Some(grp) {
            self.select_zone_plain(part_u8, grp, zone_index, selection);
            return;
        }
        if mods.shift {
            let anchor = self.zone_anchor.or(self.primary_zone).unwrap_or(zone_index);
            let a_pos = ordered_zones.iter().position(|&z| z == anchor);
            let b_pos = ordered_zones.iter().position(|&z| z == zone_index);
            self.selected_zones.clear();
            if let (Some(a), Some(b)) = (a_pos, b_pos) {
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                for &z in ordered_zones.get(lo..=hi).unwrap_or_default() {
                    self.selected_zones.insert(z);
                }
            } else {
                self.selected_zones.insert(anchor);
                self.selected_zones.insert(zone_index);
            }
            self.primary_zone = Some(zone_index);
            self.zone_anchor = Some(anchor);
            let scope = EditScope::Zone {
                part: part_u8,
                group: grp,
                zone: zone_index,
            };
            selection.scope = scope;
            selection.active_rack = EditorRack::Group(grp);
            self.last_zone_scope = Some(scope);
            return;
        }
        if mods.ctrl || mods.meta {
            if self.selected_zones.contains(&zone_index) {
                self.selected_zones.remove(&zone_index);
                if self.primary_zone == Some(zone_index) {
                    // Pick nearest remaining member in visible order, or clear.
                    let removed_pos = ordered_zones.iter().position(|&z| z == zone_index);
                    let next_primary = if let Some(pos) = removed_pos {
                        ordered_zones
                            .iter()
                            .enumerate()
                            .filter(|(_, z)| self.selected_zones.contains(z))
                            .min_by_key(|(idx, _)| idx.abs_diff(pos))
                            .map(|(_, &z)| z)
                    } else {
                        self.selected_zones.iter().next().copied()
                    };
                    self.primary_zone = next_primary;
                }
            } else {
                self.selected_zones.insert(zone_index);
                self.primary_zone = Some(zone_index);
                self.zone_anchor = Some(zone_index);
            }
            let scope = if let Some(primary) = self.primary_zone {
                EditScope::Zone {
                    part: part_u8,
                    group: grp,
                    zone: primary,
                }
            } else {
                self.zone_anchor = None;
                EditScope::Group {
                    part: part_u8,
                    group: grp,
                }
            };
            selection.scope = scope;
            selection.active_rack = EditorRack::Group(grp);
            self.last_zone_scope = Some(scope);
            return;
        }
        self.select_zone_plain(part_u8, grp, zone_index, selection);
    }

    /// Reconciles `selected_zones` and `primary_zone` with `selection.scope` and the live
    /// `group_zones` slice. Never falls back silently to zone 0 when no zone is selected!
    pub(super) fn sync_zone_selection(
        &mut self,
        part_u8: u8,
        grp: usize,
        group_zones: &[&EditorZone],
        selection: &mut EditorSelection,
    ) {
        let scope_changed = self.last_zone_scope != Some(selection.scope);
        let group_changed = self.zone_selection_group != Some(grp);
        if group_changed {
            self.clear_zone_selection(Some(grp));
        }

        if scope_changed || group_changed {
            match selection.scope {
                EditScope::Zone { group, zone, .. }
                    if group == grp && group_zones.iter().any(|z| z.index == zone) =>
                {
                    // External scope change to a zone (e.g. tree click or restored scope):
                    // replace BOTH primary and set together unless already matching our primary.
                    if self.primary_zone != Some(zone) || !self.selected_zones.contains(&zone) {
                        self.selected_zones.clear();
                        self.selected_zones.insert(zone);
                        self.primary_zone = Some(zone);
                        self.zone_anchor = Some(zone);
                    }
                }
                EditScope::Zone { group, .. } if group == grp => {
                    // Deleted zone: invalidate without silently jumping to zone 0.
                    self.clear_zone_selection(Some(grp));
                    selection.scope = EditScope::Group {
                        part: part_u8,
                        group: grp,
                    };
                }
                EditScope::Group { .. } | EditScope::Part(_) => {
                    // Group or part selected: no implicit primary sample until chosen.
                    self.clear_zone_selection(Some(grp));
                }
                _ => {}
            }
        }

        // Retain only zones still present in `group_zones`.
        self.selected_zones
            .retain(|zi| group_zones.iter().any(|z| z.index == *zi));
        if let Some(p) = self.primary_zone
            && !self.selected_zones.contains(&p)
        {
            self.primary_zone = group_zones
                .iter()
                .map(|z| z.index)
                .find(|zi| self.selected_zones.contains(zi));
            if let Some(next) = self.primary_zone {
                selection.scope = EditScope::Zone {
                    part: part_u8,
                    group: grp,
                    zone: next,
                };
            } else {
                self.zone_anchor = None;
                if matches!(selection.scope, EditScope::Zone { .. }) {
                    selection.scope = EditScope::Group {
                        part: part_u8,
                        group: grp,
                    };
                }
            }
        }
        if self.primary_zone.is_none() && !self.selected_zones.is_empty() {
            self.selected_zones.clear();
        }
        self.last_zone_scope = Some(selection.scope);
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

/// The group an edit explicitly addresses. `None` while a bus is selected or when no explicit
/// group scope is active.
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
        _ => None,
    }
}

/// Resolves the active group for group-scoped tools (`Map`, `Sound`, `Mod`):
/// 1. Explicit `Group` / `Zone` / `Rack(Group)` if present in `snap.groups`.
/// 2. `None` when a Bus is selected (a bus never impersonates a group).
/// 3. Restores `state.last_valid_group` (when returning from Script or instrument racks) rather
///    than silently snapping to group 0.
/// 4. If the user explicitly clicked the Instrument root (`state.explicit_root`), returns `None`.
/// 5. On fresh default state (`EditScope::Part` before any explicit selection), falls back to the
///    first group only if one exists.
#[must_use]
pub(super) fn resolve_group(
    snap: &EditorSnapshot,
    sel: &EditorSelection,
    state: &WorkbenchUiState,
) -> Option<usize> {
    match sel.scope {
        EditScope::Group { group, .. }
        | EditScope::Zone { group, .. }
        | EditScope::Rack {
            rack: EditorRack::Group(group),
            ..
        } => snap
            .groups
            .iter()
            .any(|g| g.index == group)
            .then_some(group),
        EditScope::Bus { .. }
        | EditScope::Rack {
            rack: EditorRack::Bus(_),
            ..
        } => None,
        EditScope::Part(_) if state.explicit_root => None,
        _ => state
            .last_valid_group
            .filter(|&g| snap.groups.iter().any(|item| item.index == g))
            .or_else(|| {
                (!state.explicit_root)
                    .then(|| snap.groups.first().map(|g| g.index))
                    .flatten()
            }),
    }
}

/// Derives the authoritative [`EditorRack`] strictly from `sel.scope`, validated against `snap`.
/// Eliminates stale `active_rack` drift across parts, groups, and buses.
#[must_use]
pub(super) fn derive_active_rack(
    snap: &EditorSnapshot,
    sel: &EditorSelection,
) -> Option<EditorRack> {
    match sel.scope {
        EditScope::Group { group, .. } | EditScope::Zone { group, .. } => snap
            .groups
            .iter()
            .any(|g| g.index == group)
            .then_some(EditorRack::Group(group)),
        EditScope::Bus { bus, .. } => snap
            .buses
            .iter()
            .any(|b| b.index == bus)
            .then_some(EditorRack::Bus(bus)),
        EditScope::Rack { rack, .. } => match rack {
            EditorRack::Group(g) => snap
                .groups
                .iter()
                .any(|item| item.index == g)
                .then_some(rack),
            EditorRack::Bus(b) => snap
                .buses
                .iter()
                .any(|item| item.index == b)
                .then_some(rack),
            EditorRack::Inserts | EditorRack::Sends | EditorRack::Main => Some(rack),
        },
        EditScope::Part(_) | EditScope::Script { .. } | EditScope::GraphNode { .. } => {
            match sel.active_rack {
                EditorRack::Inserts | EditorRack::Sends | EditorRack::Main => Some(sel.active_rack),
                EditorRack::Group(g) if snap.groups.iter().any(|item| item.index == g) => {
                    Some(EditorRack::Group(g))
                }
                EditorRack::Bus(b) if snap.buses.iter().any(|item| item.index == b) => {
                    Some(EditorRack::Bus(b))
                }
                _ => Some(EditorRack::Inserts),
            }
        }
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
    if contains_ascii_ci(source, "lfo") {
        Some(2)
    } else if contains_ascii_ci(source, "env") {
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

/// Zero-allocation canonical alias for a modulation target name, for case-insensitive matching.
fn canonical_target_alias(name: &str) -> &str {
    const ALIASES: &[(&str, &str)] = &[
        ("vol", "volume"),
        ("tune", "pitch"),
        ("cutoff", "filter cutoff"),
        ("filtercutoff", "filter cutoff"),
        ("filter 1 cutoff", "filter cutoff"),
        ("resonance", "filter resonance"),
        ("reso", "filter resonance"),
        ("filter reso", "filter resonance"),
        ("filter 1 reso", "filter resonance"),
        ("attack", "attack time"),
        ("amp attack", "attack time"),
        ("hold", "env hold"),
        ("decay", "decay time"),
        ("amp decay", "decay time"),
        ("sustain", "env sustain"),
        ("release", "release time"),
        ("amp release", "release time"),
        ("lfo 1 rate", "lfo rate"),
    ];
    let trimmed = name.trim();
    ALIASES
        .iter()
        .find(|&&(alias, _)| trimmed.eq_ignore_ascii_case(alias))
        .map_or(trimmed, |&(_, canon)| canon)
}

/// Zero-allocation equality check between two modulation destination names ([`target_key`]).
#[must_use]
pub(super) fn targets_match(a: &str, b: &str) -> bool {
    canonical_target_alias(a).eq_ignore_ascii_case(canonical_target_alias(b))
}

/// The one spelling of a route's destination, so that two names compare as wholes. A control's short
/// label (`vol`, `Cutoff`) and the host's own aliases (`Filter 1 Cutoff`) read as the same thing;
/// anything else is itself in lower case.
#[must_use]
pub(super) fn target_key(name: &str) -> String {
    canonical_target_alias(name).to_ascii_lowercase()
}

/// Every route into `group`'s `target`, bypassed ones too. The names match whole ([`target_key`]), so
/// `Pan` never takes the routes of `Expansion`.
pub(super) fn routes_into<'a, 'b>(
    snap: &'a EditorSnapshot,
    group: usize,
    target: &'b str,
) -> impl Iterator<Item = &'a EditorModRoute> + use<'a, 'b> {
    let key = canonical_target_alias(target);
    snap.mod_routes.iter().filter(move |r| {
        r.group == group && canonical_target_alias(&r.target).eq_ignore_ascii_case(key)
    })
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
    let mut iter = routes_into(snap, group, target_key).peekable();
    iter.peek()?;
    let samples: Vec<ModRouteSample> = iter
        .map(|r| {
            let slot = source_slot(&r.source);
            ModRouteSample {
                depth: r.depth,
                live_offset: 0.0,
                polarity: if slot == Some(2) {
                    ModPolarity::Bipolar
                } else {
                    ModPolarity::Unipolar
                },
                mode: ModMode::Add,
                tone_slot: slot.unwrap_or(NEUTRAL_MOD_SLOT),
                enabled: !r.bypassed,
            }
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

/// Floor in dB for Sustain level readout / drag.
pub(in crate::app) const SUSTAIN_FLOOR_DB: f64 = -60.0;
/// Opacity of a disabled `+` trigger when all 8 slots are occupied.
pub(in crate::app) const DISABLED_OPACITY: f32 = 0.42;

/// Fallback effect catalog when `EditorSnapshot::available_effects` is empty.
const DEFAULT_EFFECTS: &[EffectKind<'static>] = &[
    EffectKind {
        name: "LP Filter",
        family: "Filter",
    },
    EffectKind {
        name: "HP Filter",
        family: "Filter",
    },
    EffectKind {
        name: "BP Filter",
        family: "Filter",
    },
    EffectKind {
        name: "Formant",
        family: "Filter",
    },
    #[cfg(feature = "compat")]
    EffectKind {
        name: "Solid EQ",
        family: "EQ",
    },
    EffectKind {
        name: "Console EQ",
        family: "EQ",
    },
    EffectKind {
        name: "Compressor",
        family: "Dynamics",
    },
    EffectKind {
        name: "Multiband Comp",
        family: "Dynamics",
    },
    EffectKind {
        name: "Limiter",
        family: "Dynamics",
    },
    EffectKind {
        name: "Transient",
        family: "Dynamics",
    },
    EffectKind {
        name: "Gate",
        family: "Dynamics",
    },
    EffectKind {
        name: "Tape Saturator",
        family: "Drive",
    },
    EffectKind {
        name: "Tube Amp",
        family: "Drive",
    },
    EffectKind {
        name: "Overdrive",
        family: "Drive",
    },
    EffectKind {
        name: "Clipper",
        family: "Drive",
    },
    EffectKind {
        name: "Lo-Fi",
        family: "Drive",
    },
    EffectKind {
        name: "Chorus",
        family: "Modulation",
    },
    EffectKind {
        name: "Phaser",
        family: "Modulation",
    },
    EffectKind {
        name: "Flanger",
        family: "Modulation",
    },
    EffectKind {
        name: "Tremolo",
        family: "Modulation",
    },
    EffectKind {
        name: "Delay",
        family: "Space",
    },
    EffectKind {
        name: "Convolution Reverb",
        family: "Space",
    },
    EffectKind {
        name: "Gain",
        family: "Utility",
    },
    EffectKind {
        name: "Stereo Modeler",
        family: "Utility",
    },
];

/// Secondary caption fact label shared across editor views.
#[must_use]
pub(super) fn fact(t: &Tokens, s: &str) -> El {
    ui::text(t, s, TextSize::Caption, TextTone::Secondary)
}

/// Geist Mono glyph for signal arrows (`→` is only bundled in Geist Mono).
#[must_use]
pub(in crate::app) fn mono(t: &Tokens, s: &str) -> El {
    label(t, s)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .shrink(0)
}

/// Available effects grouped by canonical family for searchable `ui::effect_picker`.
#[must_use]
pub(in crate::app) fn effect_catalog(snap: Option<&EditorSnapshot>) -> Vec<EffectKind<'_>> {
    if let Some(ed) = snap
        && !ed.available_effects.is_empty()
    {
        return ed
            .available_effects
            .iter()
            .map(|name| EffectKind {
                name: name.as_str(),
                family: super::fx_visual::effect_family(name),
            })
            .collect();
    }
    DEFAULT_EFFECTS.to_vec()
}

#[must_use]
pub(in crate::app) fn sustain_to_db(linear: f64) -> f64 {
    if linear <= 1e-3 {
        SUSTAIN_FLOOR_DB
    } else {
        (20.0 * linear.log10()).clamp(SUSTAIN_FLOOR_DB, 0.0)
    }
}

#[must_use]
pub(in crate::app) fn db_to_sustain(db: f64) -> f64 {
    if db <= SUSTAIN_FLOOR_DB + 0.05 {
        0.0
    } else {
        10.0_f64.powf(db.clamp(SUSTAIN_FLOOR_DB, 0.0) / 20.0)
    }
}

#[must_use]
pub(in crate::app) fn format_sustain_db(db: f64) -> String {
    if db <= SUSTAIN_FLOOR_DB + 0.05 {
        "-\u{221e} dB".to_owned()
    } else {
        format!("{db:.1} dB")
    }
}

/// Zero-allocation ASCII case-insensitive substring check (`needle` expected lowercase).
#[must_use]
pub(super) fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let (hb, nb) = (haystack.as_bytes(), needle.as_bytes());
    hb.len() >= nb.len() && hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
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
        assert_eq!(of(EditScope::Part(0)), None);
    }
}
