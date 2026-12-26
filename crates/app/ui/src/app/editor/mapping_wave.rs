//! Mapping and sample/waveform editing: clear spatial split on exact `kontra_design::ui::Plane`
//! surfaces following Falcon / Ableton Sampler / Kontakt clarity.
//!
//! - Toolbar (`Plane::Panel`): `Mapping | Lanes`, key zoom (or fold/unfold lanes), zero-crossing
//!   `Snap`, and `Auto-Map`.
//! - Top row — **Zone Mapping**:
//!   - Left: 2D Key×Velocity mapping grid + 1:1 aligned octave piano on recessed `Plane::Well`
//!     (or per-zone stacked DAW lanes in `Lanes` mode).
//!   - Right (`Plane::Sidebar`): explicit scope header (`Zone X of N · <sample>`,
//!     `N Zones Selected (batch edit)`, or `No Zone Selected`), breathable `ui::fields` grid with
//!     ONLY Zone Mapping parameters (`Vol` as left-to-right `ParamKind::Level`, `Pan`, `Tune`,
//!     `Root`, `Key lo/hi`, `Vel lo/hi`, `Fade key/vel in/out`), and scrollable `Zones in Group`
//!     list with single `[Sample path] [+ Zone]` entry.
//! - Bottom row — **Waveform & Sample Editor** (full width):
//!   - Sample Header Bar (`Plane::Panel`): `Sample · <filename>`, sample length metadata, Loop
//!     Mode segmented selector (`Off | Fwd | Ping | 1-Shot`), `Rev` toggle, and slice actions.
//!   - Recessed Waveform Canvas (`Plane::Well`): interactive start/end/loop handles & zoom/pan.
//!   - Sample / Loop Footer Bar (`ui::fields` on `Plane::Panel`): `Start`, `End`, `Loop start`,
//!     `Loop end`, `Xfade`, and `Slice %`, visually attached directly beneath the waveform.
//! - Auto-Map preview: floating `Plane::Modal` + `ui::framed` over a 50% scrim.

use std::collections::HashSet;
use std::sync::Arc;

use kontra_design::ui::{
    self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone, across, down, entry, framed,
    item, menu, num, param, press, region, switch, text,
};
use kontra_design::{
    CONTROL, HAIR, Icon, Keys, SPACE, TIGHT, ZoneBox, keyboard, mapping_grid_ranged, note_name,
    scrim_backdrop,
};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorSelection, EditorSnapshot, EditorZone, LoopMode,
};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::behavior::{Cx, PanZoom, Span as PanSpan, View as PanView};
use morf_kit::container::{cells, strip, strip_nowrap};
use morf_kit::{AxisScale, Face, ScalarValue, Tokens, Tone, Type, activated, label};
use morf_kit_controls::segmented;
use morf_kit_data::signal_plot::{Plot, PlotSignal, PlotView, RULER, signal_plot};
use morf_kit_data::{axis, guide_line, nodes, ruler, shade, splitter, tiles};
use morf_kit_overlay::{
    MenuItem, context_menu, heading as menu_heading, item as menu_item, separator as menu_separator,
};

use super::super::Action;
use super::beside_thumb;
use super::tree::existing_sample_path;
use super::widgets::{
    WorkbenchUiState, drag_tx_id, emit_edit, format_pan, plot_style, selected_group,
};

const ENVELOPE_POINTS: usize = 512;
const MODE_LABELS: [&str; 2] = ["Mapping", "Lanes"];
const LOOP_MODES: [&str; 4] = ["Off", "Fwd", "Ping", "1-Shot"];
const ZOOM_MODES: [&str; 3] = ["Fit", "Tight", "Full"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum ViewMode {
    #[default]
    Mapping,
    LaneEdit,
}

impl ViewMode {
    const fn index(self) -> usize {
        match self {
            Self::Mapping => 0,
            Self::LaneEdit => 1,
        }
    }

    const fn from_index(i: usize) -> Self {
        if i == 1 {
            Self::LaneEdit
        } else {
            Self::Mapping
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MapDragMode {
    Body,
    KeyLo,
    KeyHi,
    VelLo,
    VelHi,
}

#[derive(Clone, Copy, Debug)]
struct MapDragSession {
    zone: usize,
    mode: MapDragMode,
    start_key_lo: u8,
    start_key_hi: u8,
    start_root: u8,
    start_vel_lo: u8,
    start_vel_hi: u8,
    origin_px: Point,
    last_key: (u8, u8, u8),
    last_vel: (u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaveHandle {
    SampleStart,
    SampleEnd,
    LoopStart,
    LoopEnd,
}

#[derive(Clone, Copy, Debug)]
struct WaveDragSession {
    zone: usize,
    handle: WaveHandle,
    total_frames: u32,
    last_frame: u32,
}

struct MappingWaveLocal {
    mode: ViewMode,
    inspector_split: f32,
    map_zoom_mode: usize,
    map_drag: Option<MapDragSession>,
    wave_drag: Option<WaveDragSession>,
    collapsed_lanes: HashSet<usize>,
    selected_zones: HashSet<usize>,
    selected_zones_group: Option<usize>,
    piano_playing: Option<u8>,
}

impl Default for MappingWaveLocal {
    fn default() -> Self {
        Self {
            mode: ViewMode::Mapping,
            inspector_split: 0.66,
            map_zoom_mode: 0,
            map_drag: None,
            wave_drag: None,
            collapsed_lanes: HashSet::new(),
            selected_zones: HashSet::new(),
            selected_zones_group: None,
            piano_playing: None,
        }
    }
}

#[derive(Default)]
struct ZoneListMenuState {
    open: bool,
    zone: usize,
    pos: Point,
}

#[derive(Clone, Debug)]
enum ZoneListCtxAction {
    RevealSample(String),
    TogglePurge(usize, bool),
    RemoveZone(usize),
}

#[derive(Clone, Debug)]
struct KeyswitchInfo {
    note: u8,
    group_name: String,
    is_active_group: bool,
}

fn parse_typed_note(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    (0..=127u8)
        .find(|&n| note_name(n).eq_ignore_ascii_case(trimmed))
        .map(f64::from)
        .or_else(|| trimmed.parse::<f64>().ok().map(|v| v.clamp(0.0, 127.0)))
}

fn parse_percent(raw: &str) -> Option<f64> {
    let trimmed = raw.trim().trim_end_matches('%').trim();
    trimmed
        .parse::<f64>()
        .ok()
        .map(|v| (v / 100.0).clamp(0.0, 1.0))
}

fn format_note(v: f64) -> String {
    note_name(v.round().clamp(0.0, 127.0) as u8)
}

fn format_int(v: f64) -> String {
    format!("{:.0}", v.round().max(0.0))
}

fn format_st_int(v: f64) -> String {
    format!("{:.0} st", v.round().max(0.0))
}

fn format_db(v: f64) -> String {
    format!("{v:+.1} dB")
}

fn format_st(v: f64) -> String {
    format!("{v:+.1} st")
}

fn format_pct(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

fn format_vol_short(v: f64) -> String {
    format!("{v:+.1}")
}

fn format_sample_meta(frames: u32) -> String {
    if frames <= 1 {
        return String::new();
    }
    let secs = f64::from(frames) / 48_000.0;
    if secs >= 1.0 {
        format!("{frames} smpl · {secs:.2} s")
    } else {
        format!("{frames} smpl · {:.0} ms", secs * 1000.0)
    }
}

fn select_zone_click(
    ui: &Ui,
    part_u8: u8,
    grp: usize,
    zone_index: usize,
    selection: &mut EditorSelection,
    local: &mut MappingWaveLocal,
) {
    let mods = ui.mods();
    let multi = mods.ctrl || mods.meta || mods.shift;
    if multi {
        if local.selected_zones.contains(&zone_index) && local.selected_zones.len() > 1 {
            local.selected_zones.remove(&zone_index);
        } else {
            local.selected_zones.insert(zone_index);
        }
    } else {
        local.selected_zones.clear();
        local.selected_zones.insert(zone_index);
    }
    selection.scope = EditScope::Zone {
        part: part_u8,
        group: grp,
        zone: zone_index,
    };
}

#[allow(clippy::too_many_lines)]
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
    let Some(grp) = selected_group(selection) else {
        return region(
            t,
            Plane::Stage,
            row![text(
                t,
                "Select a group",
                TextSize::Caption,
                TextTone::Secondary
            )]
            .center()
            .h(CONTROL),
        );
    };
    let group_zones: Vec<&EditorZone> = snap.zones.iter().filter(|z| z.group == grp).collect();
    let selected_zone_idx = match selection.scope {
        EditScope::Zone { group, zone, .. }
            if group == grp && group_zones.iter().any(|z| z.index == zone) =>
        {
            Some(zone)
        }
        _ => group_zones.first().map(|z| z.index),
    };
    let selected_zone =
        selected_zone_idx.and_then(|zi| group_zones.iter().copied().find(|z| z.index == zi));

    // Pull per-part local workbench view state out so `&mut Ui` stays freely borrowable.
    let local_id = Id::from(format!("ed-{part}-mw-local"));
    let mut local = std::mem::take(ui.local::<MappingWaveLocal>(local_id));

    // Keep multi-select set coherent with the active group & primary selection.
    if local.selected_zones_group != Some(grp) {
        local.selected_zones.clear();
        local.selected_zones_group = Some(grp);
    }
    local
        .selected_zones
        .retain(|zi| group_zones.iter().any(|z| z.index == *zi));
    if let Some(zi) = selected_zone_idx {
        if local.selected_zones.is_empty() {
            local.selected_zones.insert(zi);
        }
    } else {
        local.selected_zones.clear();
    }

    // --- Inbound OS File Drop on Mapping Grid ---
    let drop_id = format!("ed-{part}-map-grid");
    if let Some(dropped) = ui.dropped_files(&drop_id) {
        let paths: Vec<String> = dropped
            .into_iter()
            .filter_map(|p| p.to_str().map(str::to_owned))
            .collect();
        if paths.len() == 1 {
            if let Some(path) = paths.into_iter().next() {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::AddZone {
                        group: grp,
                        path,
                        key_lo: 36,
                        key_hi: 84,
                        root: 60,
                        vel_lo: 1,
                        vel_hi: 127,
                    },
                );
            }
        } else if paths.len() > 1 {
            state.automap_paths = paths;
            state.automap_open = true;
        }
    }

    // Reset waveform PanZoom viewport when switching group/zone.
    if let Some(z) = selected_zone {
        let zone_key = (grp, z.index);
        if state.wave_view_zone != Some(zone_key) {
            state.wave_view = PanView::default();
            state.wave_view_zone = Some(zone_key);
        }
    }

    // Compute active octave range and extract keyswitch notes from all groups.
    let keyswitches = extract_keyswitches(snap, grp);
    let (view_lo, view_hi) = compute_octave_span(&group_zones, &keyswitches, local.map_zoom_mode);

    // --- 1. Top Mode & Action Toolbar (`Plane::Panel`) ---
    let mut mode_idx = local.mode.index();
    let mode_seg = segmented(
        ui,
        t,
        &format!("ed-{part}-mw-mode"),
        &mut mode_idx,
        &MODE_LABELS,
    )
    .neutral()
    .el();
    local.mode = ViewMode::from_index(mode_idx);

    let path_entry_id = format!("ed-{part}-zone-add-path");
    let snap_r = switch(
        ui,
        t,
        format!("ed-{part}-mw-snap"),
        SwitchKind::Plain,
        "Snap",
        &mut state.wave_zero_cross_snap,
        true,
    );
    let snap_toggled = snap_r.changed;

    let automap_r = press(
        ui,
        t,
        format!("ed-{part}-automap"),
        None,
        "Auto-Map",
        PressTone::Quiet,
    );
    if automap_r.changed {
        state.automap_open = !state.automap_open;
        if state.automap_open && state.automap_paths.is_empty() {
            state.automap_paths = group_zones
                .iter()
                .filter(|z| !z.sample_name.is_empty())
                .map(|z| z.sample_name.clone())
                .collect();
        }
    }

    let mode_aux_el = match local.mode {
        ViewMode::Mapping => {
            let zoom_lbl = format!(
                "{} {}–{}",
                ZOOM_MODES
                    .get(local.map_zoom_mode)
                    .copied()
                    .unwrap_or("Fit"),
                note_name(view_lo),
                note_name(view_hi),
            );
            let z_r = press(
                ui,
                t,
                format!("ed-{part}-mw-zoom"),
                None,
                &zoom_lbl,
                PressTone::Quiet,
            );
            if z_r.changed {
                local.map_zoom_mode = (local.map_zoom_mode + 1) % ZOOM_MODES.len();
            }
            z_r.el
        }
        ViewMode::LaneEdit => {
            let all_collapsed = !group_zones.is_empty()
                && group_zones
                    .iter()
                    .all(|z| local.collapsed_lanes.contains(&z.index));
            let lbl = if all_collapsed { "Unfold" } else { "Fold" };
            let c_r = press(
                ui,
                t,
                format!("ed-{part}-mw-lanes-toggle"),
                None,
                lbl,
                PressTone::Quiet,
            );
            if c_r.changed {
                if all_collapsed {
                    local.collapsed_lanes.clear();
                } else {
                    for z in &group_zones {
                        local.collapsed_lanes.insert(z.index);
                    }
                }
            }
            c_r.el
        }
    };

    let toolbar = ui::head(
        t,
        Plane::Panel,
        strip_nowrap(
            t,
            [
                mode_seg,
                mode_aux_el,
                snap_r
                    .el
                    .tip("Snap loop points and slices to zero crossings"),
            ],
        )
        .align(Align::Center),
        automap_r.el,
    );

    // --- 2. Optional Auto-Map preview modal (`Plane::Modal` + `ui::framed` over scrim) ---
    let automap_el_opt = state
        .automap_open
        .then(|| automap_modal(ui, t, part, grp, state, out))
        // `Map` and `Cancel` close it: leave this frame's layout without it.
        .filter(|_| state.automap_open);

    // --- 3. Spatial Height Split: Top Row (Zone Mapping) vs Bottom Row (Sample & Waveform) ---
    let stage_h = stage_height(ui, part);
    let show_waveform_canvas = local.mode == ViewMode::Mapping && selected_zone.is_some();
    let wave_h = (stage_h * 0.17).clamp(CONTROL * 3.2, CONTROL * 4.5);
    let has_slices = selected_zone.is_some_and(|z| !z.slices.is_empty());
    let bottom_chrome_est = if selected_zone.is_some() {
        let hdr = CONTROL + HAIR * 2.0;
        let chips = if has_slices {
            CONTROL + TIGHT * 2.0 + HAIR
        } else {
            0.0
        };
        let footer = CONTROL + SPACE * 2.0 + HAIR;
        hdr + chips + footer
    } else {
        CONTROL + HAIR
    };
    let measured_non_wave = selected_zone.and_then(|z| {
        let head_r = ui.rect(format!("ed-{part}-sample-head"))?;
        let foot_r = ui.rect(format!("ed-{part}-sample-fields"))?;
        let total = (foot_r.y + foot_r.h - head_r.y).max(CONTROL);
        let prev_wave = ui
            .rect(format!("ed-{part}-wave-plot-{}", z.index))
            .map_or(0.0, |w| w.h);
        Some((total - prev_wave).max(CONTROL))
    });
    let bottom_h = if selected_zone.is_some() {
        measured_non_wave.unwrap_or(bottom_chrome_est)
            + if show_waveform_canvas { wave_h } else { 0.0 }
    } else {
        CONTROL + HAIR
    };
    let top_h = (stage_h - bottom_h - HAIR * 2.0 - TIGHT).max(CONTROL * 12.5);

    // --- 4. Top Row: 2D Mapping Grid (Left) | Zone Mapping Inspector (Right) ---
    let split_body_id = format!("ed-{part}-mw-split-body");
    let body_w = ui.rect(&split_body_id).map_or(880.0, |r| r.w.max(360.0));
    let (_, split_handle) = splitter(
        ui,
        t,
        &format!("ed-{part}-mw-split"),
        &mut local.inspector_split,
        body_w,
        0.26,
        true,
    );

    let ctx_state_key = format!("ed-{part}-zone-ctx-state");

    let center_view = match local.mode {
        ViewMode::Mapping => build_mapping_stage(
            ui,
            t,
            part,
            part_u8,
            grp,
            &drop_id,
            &group_zones,
            selected_zone,
            (view_lo, view_hi),
            &keyswitches,
            top_h,
            selection,
            &mut local,
            out,
        ),
        ViewMode::LaneEdit => build_lane_edit_stage(
            ui,
            t,
            part,
            part_u8,
            grp,
            &group_zones,
            selected_zone,
            (view_lo, view_hi),
            &keyswitches,
            &ctx_state_key,
            top_h,
            selection,
            state,
            &mut local,
            out,
        ),
    };

    let right_inspector = build_zone_mapping_inspector(
        ui,
        t,
        part,
        part_u8,
        grp,
        &path_entry_id,
        &ctx_state_key,
        &group_zones,
        selected_zone,
        top_h,
        selection,
        state,
        &mut local,
        out,
    );

    // --- 5. Bottom Row: Full-Width Sample & Waveform Editor (`Plane::Panel` + `Plane::Well`) ---
    let sample_editor = build_sample_waveform_editor(
        ui,
        t,
        part,
        grp,
        selected_zone,
        show_waveform_canvas,
        wave_h,
        snap_toggled,
        state,
        &mut local,
        out,
    );

    // Shared right-click context menu for Zone List & Lane Edit headers ("Open Sample Location").
    let zone_menu_el = build_zone_context_menu(ui, t, part, grp, &ctx_state_key, &group_zones, out);

    let center_pane = center_view.grow(1.0).min_w(0);
    let right_pane = region(t, Plane::Sidebar, right_inspector)
        .w(Len::Pct(
            ((1.0 - local.inspector_split) * 100.0).clamp(28.0, 44.0),
        ))
        .min_w(CONTROL * 11.5)
        .h(top_h)
        .shrink(0);

    let split_body = row![center_pane, split_handle, right_pane]
        .align(Align::Stretch)
        .h(top_h)
        .shrink(0)
        .id(&split_body_id);

    // Persist local workbench state back into `ui.local`.
    *ui.local::<MappingWaveLocal>(local_id) = local;

    let base = region(
        t,
        Plane::Stage,
        down(t, [toolbar, split_body, sample_editor]),
    );

    let mut layers: Vec<El> = vec![base];
    if let Some(modal) = automap_el_opt {
        layers.push(scrim_backdrop(modal).full());
    }
    if let Some(menu_el) = zone_menu_el {
        layers.push(menu_el);
    }
    if layers.len() == 1 {
        layers.into_iter().next().unwrap_or_else(|| row![])
    } else {
        stack(layers)
    }
}

fn try_add_zone(
    ui: &mut Ui,
    path_entry_id: &str,
    part: usize,
    grp: usize,
    zone_count: usize,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) {
    let trimmed = state.add_zone_path.trim();
    if trimmed.is_empty() {
        ui.focus(path_entry_id);
        state.add_zone_hint = Some("Enter a path or drop files on the grid".into());
    } else {
        let next_key = u8::try_from((36 + zone_count * 4).min(115)).unwrap_or(60);
        emit_edit(
            out,
            part,
            0,
            EditOp::AddZone {
                group: grp,
                path: trimmed.to_owned(),
                key_lo: next_key,
                key_hi: next_key.saturating_add(11).min(127),
                root: next_key,
                vel_lo: 1,
                vel_hi: 127,
            },
        );
        state.add_zone_path.clear();
        state.add_zone_hint = None;
    }
}

/// Extracts keyswitch MIDI notes declared in group `start_rule_summary` strings (e.g. `"KS C1"`).
fn extract_keyswitches(snap: &EditorSnapshot, active_grp: usize) -> Vec<KeyswitchInfo> {
    let mut out = Vec::new();
    for g in &snap.groups {
        let upper = g.start_rule_summary.to_ascii_uppercase();
        if (upper.contains("KS") || upper.contains("KEY"))
            && let Some(note) = parse_note_hint(&g.start_rule_summary)
        {
            out.push(KeyswitchInfo {
                note,
                group_name: g.name.clone(),
                is_active_group: g.index == active_grp,
            });
        }
    }
    out
}

/// Computes an octave-snapped `(lo, hi)` MIDI range matching KODA's zoomed mapping view.
fn compute_octave_span(
    zones: &[&EditorZone],
    keyswitches: &[KeyswitchInfo],
    zoom_mode: usize,
) -> (u8, u8) {
    if zoom_mode >= 2 {
        return (0, 127);
    }
    let mut lo = zones.iter().map(|z| z.key_lo).min().unwrap_or(36);
    let mut hi = zones.iter().map(|z| z.key_hi).max().unwrap_or(96);
    if zoom_mode == 0 {
        for ks in keyswitches {
            if ks.note < lo && lo.saturating_sub(ks.note) <= 36 {
                lo = ks.note;
            }
            if ks.note > hi && ks.note.saturating_sub(hi) <= 24 {
                hi = ks.note;
            }
        }
    }
    let mut oct_lo = lo - (lo % 12);
    let mut oct_hi = (hi - (hi % 12) + 11).min(127);
    // Guarantee at least 3 full octaves so tiles and keyboard remain readable.
    while oct_hi.saturating_sub(oct_lo) < 35 {
        if oct_lo >= 12 {
            oct_lo -= 12;
        } else if oct_hi + 12 <= 127 {
            oct_hi = (oct_hi + 12).min(127);
        } else {
            break;
        }
    }
    (oct_lo, oct_hi)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn build_mapping_stage(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    part_u8: u8,
    grp: usize,
    grid_id: &str,
    zones: &[&EditorZone],
    selected_zone: Option<&EditorZone>,
    (view_lo, view_hi): (u8, u8),
    keyswitches: &[KeyswitchInfo],
    top_h: f32,
    selection: &mut EditorSelection,
    local: &mut MappingWaveLocal,
    out: &mut Vec<Action>,
) -> El {
    let selected_idx = selected_zone.map(|z| z.index);
    let key_span = f32::from(view_hi.saturating_sub(view_lo) + 1).max(1.0);
    let piano_h = CONTROL * 2.0;
    let grid_h = (top_h - t.size.line - piano_h).max(CONTROL * 6.5);

    // 1. Interactive 2D Key × Velocity Grid (`kontra_design::mapping_grid_ranged`)
    let zone_boxes: Vec<(ZoneBox, Color)> = zones
        .iter()
        .map(|z| {
            let tint = t.tone(if z.purged { Tone::Dim } else { Tone::Accent });
            let is_selected =
                Some(z.index) == selected_idx || local.selected_zones.contains(&z.index);
            let tint = if is_selected {
                tint
            } else {
                tint.mix(Plane::Well.color(t), 0.4)
            };
            (
                ZoneBox {
                    index: z.index,
                    key_lo: z.key_lo,
                    key_hi: z.key_hi,
                    vel_lo: z.vel_lo,
                    vel_hi: z.vel_hi,
                },
                tint,
            )
        })
        .collect();

    let (base_grid, clicked_zone) = mapping_grid_ranged(
        ui,
        grid_id,
        &zone_boxes,
        (view_lo, view_hi),
        selected_idx,
        grid_h,
    );
    if let Some(hit) = clicked_zone {
        select_zone_click(ui, part_u8, grp, hit, selection, local);
    }

    // Live drag-to-resize (edges) or reposition (body) zones directly on the Mapping Grid.
    let active_grid = ui.active(grid_id) && ui.last_buttons().primary;
    let mut active_map_target: Option<(usize, MapDragMode)> = None;
    if let Some(rect) = ui.rect(grid_id)
        && rect.w > 1.0
        && rect.h > 1.0
    {
        let edge_px = SPACE;
        let local_ptr = ui
            .last_pointer()
            .map(|p| Point::new(p.x - rect.x, p.y - rect.y));

        if active_grid {
            if local.map_drag.is_none()
                && let Some(ptr) = local_ptr
                && let Some((z, mode)) =
                    hit_test_map_zone(zones, selected_idx, (view_lo, view_hi), rect, ptr, edge_px)
            {
                if !(ui.mods().ctrl || ui.mods().meta || ui.mods().shift) {
                    local.selected_zones.clear();
                    local.selected_zones.insert(z.index);
                }
                selection.scope = EditScope::Zone {
                    part: part_u8,
                    group: grp,
                    zone: z.index,
                };
                local.map_drag = Some(MapDragSession {
                    zone: z.index,
                    mode,
                    start_key_lo: z.key_lo,
                    start_key_hi: z.key_hi,
                    start_root: z.root,
                    start_vel_lo: z.vel_lo,
                    start_vel_hi: z.vel_hi,
                    origin_px: ptr,
                    last_key: (z.key_lo, z.key_hi, z.root),
                    last_vel: (z.vel_lo, z.vel_hi),
                });
            }

            if let (Some(sess), Some(ptr)) = (local.map_drag.as_mut(), local_ptr) {
                active_map_target = Some((sess.zone, sess.mode));
                let px_per_key = rect.w / key_span;
                let px_per_vel = rect.h / 127.0;
                let dx_keys = if px_per_key > 0.5 {
                    ((ptr.x - sess.origin_px.x) / px_per_key).round() as i16
                } else {
                    0
                };
                let dy_vel = if px_per_vel > 0.25 {
                    -((ptr.y - sess.origin_px.y) / px_per_vel).round() as i16
                } else {
                    0
                };

                let next_key = match sess.mode {
                    MapDragMode::Body => {
                        let span_k = sess.start_key_hi.saturating_sub(sess.start_key_lo);
                        let lo = (i16::from(sess.start_key_lo) + dx_keys)
                            .clamp(0, i16::from(127u8.saturating_sub(span_k)))
                            as u8;
                        let hi = lo.saturating_add(span_k).min(127);
                        let delta_actual = i16::from(lo) - i16::from(sess.start_key_lo);
                        let root = (i16::from(sess.start_root) + delta_actual).clamp(0, 127) as u8;
                        (lo, hi, root)
                    }
                    MapDragMode::KeyLo => {
                        let lo = (i16::from(sess.start_key_lo) + dx_keys)
                            .clamp(0, i16::from(sess.start_key_hi))
                            as u8;
                        (lo, sess.start_key_hi, sess.start_root)
                    }
                    MapDragMode::KeyHi => {
                        let hi = (i16::from(sess.start_key_hi) + dx_keys)
                            .clamp(i16::from(sess.start_key_lo), 127)
                            as u8;
                        (sess.start_key_lo, hi, sess.start_root)
                    }
                    MapDragMode::VelLo | MapDragMode::VelHi => sess.last_key,
                };

                if next_key != sess.last_key {
                    sess.last_key = next_key;
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 10, grp, sess.zone),
                        EditOp::SetZoneKeyRange {
                            group: grp,
                            zone: sess.zone,
                            lo: next_key.0,
                            hi: next_key.1,
                            root: next_key.2,
                        },
                    );
                }

                let next_vel = match sess.mode {
                    MapDragMode::Body => {
                        let span_v = sess.start_vel_hi.saturating_sub(sess.start_vel_lo);
                        let lo = (i16::from(sess.start_vel_lo) + dy_vel)
                            .clamp(1, i16::from(127u8.saturating_sub(span_v)))
                            as u8;
                        let hi = lo.saturating_add(span_v).min(127);
                        (lo, hi)
                    }
                    MapDragMode::VelLo => {
                        let lo = (i16::from(sess.start_vel_lo) + dy_vel)
                            .clamp(1, i16::from(sess.start_vel_hi))
                            as u8;
                        (lo, sess.start_vel_hi)
                    }
                    MapDragMode::VelHi => {
                        let hi = (i16::from(sess.start_vel_hi) + dy_vel)
                            .clamp(i16::from(sess.start_vel_lo), 127)
                            as u8;
                        (sess.start_vel_lo, hi)
                    }
                    MapDragMode::KeyLo | MapDragMode::KeyHi => sess.last_vel,
                };

                if next_vel != sess.last_vel {
                    sess.last_vel = next_vel;
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 11, grp, sess.zone),
                        EditOp::SetZoneVelRange {
                            group: grp,
                            zone: sess.zone,
                            lo: next_vel.0,
                            hi: next_vel.1,
                        },
                    );
                }
            }
        } else {
            local.map_drag = None;
            if ui.hovered(grid_id)
                && let Some(ptr) = local_ptr
                && let Some((z, mode)) =
                    hit_test_map_zone(zones, selected_idx, (view_lo, view_hi), rect, ptr, edge_px)
            {
                active_map_target = Some((z.index, mode));
            }
        }
    } else if !active_grid {
        local.map_drag = None;
    }

    // Horizontal velocity gridlines (v=96, 64, 32) + keyswitch strip + selected root-note dot.
    let mut grid_layers: Vec<El> = vec![base_grid];
    let hair_c = t.tone(Tone::Hairline);
    for vel in [96u8, 64, 32] {
        let y = 1.0 - f32::from(vel) / 127.0;
        grid_layers.push(guide_line(
            Arc::from([(0.0, y), (1.0, y)]),
            hair_c,
            HAIR,
            true,
        ));
    }

    // Keyswitch vertical bands at the bottom edge of the mapping grid.
    let ks_tiles: Vec<[f32; 4]> = keyswitches
        .iter()
        .filter(|ks| ks.note >= view_lo && ks.note <= view_hi)
        .map(|ks| {
            let x0 = f32::from(ks.note - view_lo) / key_span;
            let x1 = f32::from(ks.note - view_lo + 1) / key_span;
            [x0, x1, 0.94, 1.0]
        })
        .collect();
    if !ks_tiles.is_empty() {
        grid_layers.push(tiles(t, Arc::from(ks_tiles), Tone::Dim).pass_through());
    }

    // Highlight hovered or actively dragged zone boundary edge.
    if let Some((zi, mode)) = active_map_target
        && let Some(z) = zones.iter().copied().find(|z| z.index == zi)
    {
        let x0 = ((f32::from(z.key_lo) - f32::from(view_lo)) / key_span).clamp(0.0, 1.0);
        let x1 = ((f32::from(z.key_hi) + 1.0 - f32::from(view_lo)) / key_span).clamp(0.0, 1.0);
        let y0 = (1.0 - f32::from(z.vel_hi) / 127.0).clamp(0.0, 1.0);
        let y1 = (1.0 - f32::from(z.vel_lo) / 127.0).clamp(0.0, 1.0);
        let edge_pts: Option<[(f32, f32); 2]> = match mode {
            MapDragMode::KeyLo => Some([(x0, y0), (x0, y1)]),
            MapDragMode::KeyHi => Some([(x1, y0), (x1, y1)]),
            MapDragMode::VelHi => Some([(x0, y0), (x1, y0)]),
            MapDragMode::VelLo => Some([(x0, y1), (x1, y1)]),
            MapDragMode::Body => None,
        };
        if let Some(pts) = edge_pts {
            grid_layers.push(
                guide_line(Arc::from(pts), t.tone(Tone::Ink), t.stroke.bold, false).pass_through(),
            );
        }
    }

    // Root-note dot on the selected zone.
    if let Some(z) = selected_zone
        && z.root >= view_lo
        && z.root <= view_hi
    {
        let rx = (f32::from(z.root - view_lo) + 0.5) / key_span;
        let ry = (1.0 - f32::from(z.vel_lo).max(4.0) / 127.0).clamp(0.06, 0.94);
        grid_layers.push(nodes(t, vec![(rx, ry)], Tone::Ink, Some(0)));
    }

    let grid_cursor = match active_map_target.map(|(_, m)| m) {
        Some(MapDragMode::KeyLo | MapDragMode::KeyHi) => Cursor::EwResize,
        Some(MapDragMode::VelLo | MapDragMode::VelHi) => Cursor::NsResize,
        Some(MapDragMode::Body) if active_grid => Cursor::Grabbing,
        Some(MapDragMode::Body) => Cursor::Grab,
        None => Cursor::Default,
    };
    let grid_stack = stack(grid_layers).h(grid_h).cursor(grid_cursor);

    // 2. Top Chromatic Pitch Ruler aligned 1:1 with the Mapping Grid.
    let show_half_oct = (view_hi - view_lo) <= 48;
    let mut key_ticks: Vec<(f32, String)> = Vec::new();
    for k in view_lo..=view_hi {
        let pc = k % 12;
        if pc == 0 || (show_half_oct && pc == 6) {
            let pos = f32::from(k - view_lo) / key_span;
            key_ticks.push((pos, note_name(k)));
        }
    }
    let key_ruler = ruler(t, key_ticks).h(t.size.line);

    // 3. 1:1 Aligned Octave Piano Strip directly underneath the Mapping Grid!
    let piano_el = build_aligned_piano(
        ui,
        t,
        &format!("ed-{part}-map-piano"),
        zones,
        selected_zone,
        (view_lo, view_hi),
        keyswitches,
        part_u8,
        grp,
        selection,
        local,
        piano_h,
    );

    // Left Velocity Axis (`127..1`) precisely aligned to `grid_h` between ruler & piano spacers.
    let vel_ticks: Vec<(f32, String)> = [127u8, 96, 64, 32, 1]
        .into_iter()
        .map(|v| (1.0 - f32::from(v) / 127.0, v.to_string()))
        .collect();
    let vel_col = col![
        row![].h(t.size.line).shrink(0),
        axis(t, vel_ticks, true).h(grid_h).shrink(0),
        row![].h(piano_h).shrink(0),
    ]
    .align(Align::End)
    .shrink(0);

    let aligned_map_col = col![key_ruler, grid_stack, piano_el]
        .align(Align::Stretch)
        .grow(1.0)
        .min_w(0);

    region(
        t,
        Plane::Well,
        row![vel_col, aligned_map_col].align(Align::Start),
    )
}

/// Hit-tests `local_ptr` against mapped zones in `rect` (preferring `selected_idx`), classifying
/// edge resize handles (`KeyLo`, `KeyHi`, `VelLo`, `VelHi`) vs interior body move (`Body`).
fn hit_test_map_zone<'a>(
    zones: &[&'a EditorZone],
    selected_idx: Option<usize>,
    (view_lo, view_hi): (u8, u8),
    rect: Rect,
    local_ptr: Point,
    base_edge_px: f32,
) -> Option<(&'a EditorZone, MapDragMode)> {
    let key_span = f32::from(view_hi.saturating_sub(view_lo) + 1).max(1.0);
    let check = |z: &'a EditorZone| -> Option<MapDragMode> {
        let x0 = ((f32::from(z.key_lo) - f32::from(view_lo)) / key_span) * rect.w;
        let x1 = ((f32::from(z.key_hi) + 1.0 - f32::from(view_lo)) / key_span) * rect.w;
        let y0 = (1.0 - f32::from(z.vel_hi) / 127.0) * rect.h;
        let y1 = (1.0 - f32::from(z.vel_lo) / 127.0) * rect.h;
        let edge_x = base_edge_px.min(((x1 - x0) * 0.25).max(2.0));
        let edge_y = base_edge_px.min(((y1 - y0) * 0.25).max(2.0));
        if local_ptr.x < x0 - edge_x
            || local_ptr.x > x1 + edge_x
            || local_ptr.y < y0 - edge_y
            || local_ptr.y > y1 + edge_y
        {
            return None;
        }
        let in_y = local_ptr.y >= y0 - edge_y && local_ptr.y <= y1 + edge_y;
        let in_x = local_ptr.x >= x0 - edge_x && local_ptr.x <= x1 + edge_x;
        if in_y && (local_ptr.x - x0).abs() <= edge_x {
            Some(MapDragMode::KeyLo)
        } else if in_y && (local_ptr.x - x1).abs() <= edge_x {
            Some(MapDragMode::KeyHi)
        } else if in_x && (local_ptr.y - y0).abs() <= edge_y {
            Some(MapDragMode::VelHi)
        } else if in_x && (local_ptr.y - y1).abs() <= edge_y {
            Some(MapDragMode::VelLo)
        } else if local_ptr.x >= x0 && local_ptr.x <= x1 && local_ptr.y >= y0 && local_ptr.y <= y1 {
            Some(MapDragMode::Body)
        } else {
            None
        }
    };
    if let Some(sel) = selected_idx
        && let Some(&z) = zones.iter().find(|z| z.index == sel)
        && let Some(mode) = check(z)
    {
        return Some((z, mode));
    }
    for &z in zones {
        if Some(z.index) != selected_idx
            && let Some(mode) = check(z)
        {
            return Some((z, mode));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn build_aligned_piano(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    zones: &[&EditorZone],
    selected_zone: Option<&EditorZone>,
    (view_lo, view_hi): (u8, u8),
    keyswitches: &[KeyswitchInfo],
    part_u8: u8,
    grp: usize,
    selection: &mut EditorSelection,
    local: &mut MappingWaveLocal,
    height: f32,
) -> El {
    let mut spans: Vec<(Vec<(u8, u8)>, Color)> = Vec::new();
    if let Some(z) = selected_zone {
        spans.push((vec![(z.key_lo, z.key_hi)], t.tone(Tone::Ink)));
    }
    let all_ranges: Vec<(u8, u8)> = zones.iter().map(|z| (z.key_lo, z.key_hi)).collect();
    if !all_ranges.is_empty() {
        spans.push((all_ranges, t.tone(Tone::Accent)));
    }

    let switches: Vec<(u8, Color)> = keyswitches
        .iter()
        .map(|ks| {
            let col = if ks.is_active_group {
                t.tone(Tone::Ink)
            } else {
                t.tone(Tone::Dim)
            };
            (ks.note, col)
        })
        .collect();

    let mut names: Vec<(u8, String)> = keyswitches
        .iter()
        .map(|ks| (ks.note, format!("Keyswitch · {}", ks.group_name)))
        .collect();
    if let Some(z) = selected_zone {
        names.push((
            z.root,
            format!("Root · {}", short_sample_name(&z.sample_name, z.index)),
        ));
    }

    let mut held = Vec::new();
    if let Some(n) = local.piano_playing {
        held.push(n);
    }

    let keys = Keys {
        range: (view_lo, view_hi),
        held,
        spans,
        switches,
        names,
        ..Keys::default()
    };

    let resp = keyboard(ui, id, &keys, &mut local.piano_playing, height);
    for (note, down) in resp.changed {
        if down && let Some(hit) = zones.iter().find(|z| note >= z.key_lo && note <= z.key_hi) {
            local.selected_zones.clear();
            local.selected_zones.insert(hit.index);
            selection.scope = EditScope::Zone {
                part: part_u8,
                group: grp,
                zone: hit.index,
            };
        }
    }
    resp.el.h(height).shrink(0)
}

/// Full-width bottom **Waveform & Sample Editor** (`Plane::Panel` header + recessed `Plane::Well`
/// waveform + `ui::fields` Sample / Loop / Slice footer).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn build_sample_waveform_editor(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    grp: usize,
    selected_zone: Option<&EditorZone>,
    show_canvas: bool,
    plot_h: f32,
    snap_toggled: bool,
    state: &mut WorkbenchUiState,
    local: &mut MappingWaveLocal,
    out: &mut Vec<Action>,
) -> El {
    let Some(zone) = selected_zone else {
        return ui::head(
            t,
            Plane::Panel,
            text(
                t,
                "Sample · No zone selected",
                TextSize::Caption,
                TextTone::Secondary,
            ),
            row![],
        )
        .id(format!("ed-{part}-sample-head"));
    };

    let z = zone.index;
    let frames = zone.end.max(zone.loop_end).max(1);
    let frames_f = f64::from(frames);

    // 1. Sample Header Bar: `"Sample · <filename>"` + metadata + Loop Mode + Rev + Slice triggers.
    if state.wave_loop_zone != Some((grp, z)) {
        state.wave_loop_mode = zone.loop_mode.index();
        state.wave_loop_zone = Some((grp, z));
    }
    let prev_mode = state.wave_loop_mode;
    let mode_seg = segmented(
        ui,
        t,
        &format!("ed-{part}-z-{z}-loop-mode"),
        &mut state.wave_loop_mode,
        &LOOP_MODES,
    )
    .neutral()
    .el();

    let mut reverse = zone.reverse;
    let rev_r = switch(
        ui,
        t,
        format!("ed-{part}-z-{z}-rev"),
        SwitchKind::Plain,
        "Rev",
        &mut reverse,
        true,
    );
    if rev_r.changed {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 14, grp, z),
            EditOp::SetZoneMix {
                group: grp,
                zone: z,
                volume_db: zone.volume_db,
                pan: zone.pan,
                tune_semitones: zone.tune_semitones,
                reverse,
            },
        );
    }

    let (slice_actions, slice_chips) =
        build_slice_controls(ui, t, part, grp, zone, frames, state, out);

    // PanZoom + handle drag on the waveform plot (when visible in Mapping mode).
    let plot_id = format!("ed-{part}-wave-plot-{z}");
    let active_handle = if show_canvas {
        let pan_zoom = PanZoom::timeline(PanSpan::UNIT).min_span(0.02);
        let _ = Cx::new(ui).run(plot_id.as_str(), &pan_zoom, &mut state.wave_view);
        let view_range = wave_window(state);
        drive_wave_handle_drag(
            ui, t, part, grp, &plot_id, zone, view_range, state, local, out,
        )
    } else {
        None
    };

    let [lo, hi] = wave_window(state);
    let zoom = 1.0 / (hi - lo).max(0.02);
    let mut header_end: Vec<El> = Vec::with_capacity(slice_actions.len() + 3);
    if zoom > 1.02 {
        let fit_r = press(
            ui,
            t,
            format!("ed-{part}-wave-fit-{z}"),
            None,
            &format!("Fit {}×", format_zoom(zoom)),
            PressTone::Quiet,
        );
        if fit_r.changed {
            state.wave_view = PanView::default();
        }
        header_end.push(fit_r.el);
    }
    header_end.push(mode_seg);
    header_end.push(rev_r.el.tip("Play the sample in reverse"));
    header_end.extend(slice_actions);

    let short = short_sample_name(&zone.sample_name, z);
    let meta = format_sample_meta(frames);
    let mut header_start: Vec<El> = vec![
        text(
            t,
            format!("Sample · {short}"),
            TextSize::Body,
            TextTone::Primary,
        )
        .shrink(1.0)
        .tip(zone.sample_name.clone()),
    ];
    if !meta.is_empty() {
        header_start.push(
            label(t, meta)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .lines(1)
                .shrink(0),
        );
    }

    let sample_head = ui::head(
        t,
        Plane::Panel,
        strip_nowrap(t, header_start).align(Align::Center),
        strip_nowrap(t, header_end).align(Align::Center),
    )
    .id(format!("ed-{part}-sample-head"));

    // 2. Sample / Loop / Slice numeric fields directly under the waveform.
    let mut s_val = f64::from(zone.start);
    let start_r = param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(format!("ed-{part}-z-{z}-start"), &mut s_val, 0.0..=frames_f)
            .label("Start")
            .default(0.0)
            .widest_text("999999")
            .format(format_int),
        None,
    );

    let mut e_val = f64::from(zone.end);
    let end_r = param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(
            format!("ed-{part}-z-{z}-end"),
            &mut e_val,
            0.0..=frames_f.max(1.0),
        )
        .label("End")
        .default(frames_f.max(1.0))
        .widest_text("999999")
        .format(format_int),
        None,
    );

    if start_r.changed || end_r.changed {
        let s = (s_val.round().max(0.0) as u32).min(frames);
        let e = (e_val.round().max(1.0) as u32).max(s + 1);
        emit_edit(
            out,
            part,
            drag_tx_id(part, 12, grp, z),
            EditOp::SetZoneSampleStart {
                group: grp,
                zone: z,
                start: s,
                end: e,
            },
        );
    }

    let mut ls_val = f64::from(zone.loop_start);
    let ls_r = param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(
            format!("ed-{part}-z-{z}-lstart"),
            &mut ls_val,
            0.0..=frames_f,
        )
        .label("Loop start")
        .default(0.0)
        .widest_text("999999")
        .format(format_int),
        None,
    );

    let mut le_val = f64::from(zone.loop_end);
    let le_r = param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(format!("ed-{part}-z-{z}-lend"), &mut le_val, 0.0..=frames_f)
            .label("Loop end")
            .default(0.0)
            .widest_text("999999")
            .format(format_int),
        None,
    );

    let mut lx_val = f64::from(zone.loop_crossfade);
    let lx_r = param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(
            format!("ed-{part}-z-{z}-lxfade"),
            &mut lx_val,
            0.0..=(frames_f * 0.25).max(16.0),
        )
        .label("Xfade")
        .default(0.0)
        .widest_text("99999")
        .format(format_int),
        None,
    );

    if ls_r.changed
        || le_r.changed
        || lx_r.changed
        || snap_toggled
        || state.wave_loop_mode != prev_mode
    {
        let mode = LoopMode::from_index(state.wave_loop_mode);
        let (mut ls, mut le) = match mode {
            LoopMode::Off | LoopMode::OneShot => (0u32, 0u32),
            LoopMode::Forward | LoopMode::PingPong => {
                let s = (ls_val.round().max(0.0) as u32).min(frames);
                let e = (le_val.round().max(0.0) as u32)
                    .max(if le_val <= 0.0 { frames } else { s })
                    .min(frames);
                (s, e)
            }
        };
        if state.wave_zero_cross_snap && le > ls {
            ls = snap_to_zero_crossing(&zone.peaks, ls, frames);
            le = snap_to_zero_crossing(&zone.peaks, le, frames)
                .max(ls + 1)
                .min(frames);
        }
        emit_edit(
            out,
            part,
            drag_tx_id(part, 13, grp, z),
            EditOp::SetZoneLoop {
                group: grp,
                zone: z,
                start: ls,
                end: le,
                crossfade: lx_val.round().max(0.0) as u32,
                zero_crossing_snap: state.wave_zero_cross_snap,
                mode,
            },
        );
    }

    let mut sp_val = f64::from(state.wave_slice_norm);
    let slice_pos_r = param(
        ui,
        t,
        ParamKind::Bar,
        &mut ScalarValue::new(
            format!("ed-{part}-z-{z}-slice-pos"),
            &mut sp_val,
            0.01..=0.99,
        )
        .label("Slice")
        .default(0.5)
        .widest_text("100%")
        .format(format_pct)
        .parse(parse_percent),
        None,
    );
    if slice_pos_r.changed {
        state.wave_slice_norm = sp_val as f32;
    }

    let sample_footer = ui::fields(
        t,
        CONTROL * 4.5,
        vec![
            start_r.el,
            end_r.el,
            ls_r.el,
            le_r.el,
            lx_r.el,
            slice_pos_r.el,
        ],
    )
    .id(format!("ed-{part}-sample-fields"));

    let mut rows: Vec<El> = vec![sample_head];
    if show_canvas {
        let view_range = wave_window(state);
        let plot_el = build_zone_waveform_plot(
            t,
            &plot_id,
            zone,
            view_range,
            Some(state.wave_slice_norm),
            active_handle,
            plot_h,
        );
        rows.push(region(t, Plane::Well, plot_el));
    }
    if !slice_chips.is_empty() {
        rows.push(region(
            t,
            Plane::Panel,
            strip(t, slice_chips).pad((SPACE, TIGHT)),
        ));
    }
    rows.push(sample_footer);

    region(t, Plane::Panel, down(t, rows)).id(format!("ed-{part}-sample-editor"))
}

fn hit_test_wave_handle(
    zone: &EditorZone,
    view_range: [f32; 2],
    rect: Rect,
    local_ptr: Point,
    hit_px: f32,
) -> Option<WaveHandle> {
    let frames = zone.end.max(zone.loop_end).max(1) as f32;
    let [view_lo, view_hi] = view_range;
    let span = (view_hi - view_lo).max(1e-4);
    let x_of = |fr: u32| (((fr as f32 / frames) - view_lo) / span) * rect.w;

    let mut candidates: Vec<(WaveHandle, f32, u8)> = Vec::with_capacity(4);
    if zone.loop_end > zone.loop_start && !matches!(zone.loop_mode, LoopMode::OneShot) {
        // Loop rails take slight tie-break priority when overlapping sample bounds.
        candidates.push((
            WaveHandle::LoopStart,
            (local_ptr.x - x_of(zone.loop_start)).abs(),
            0,
        ));
        candidates.push((
            WaveHandle::LoopEnd,
            (local_ptr.x - x_of(zone.loop_end)).abs(),
            0,
        ));
    }
    candidates.push((
        WaveHandle::SampleStart,
        (local_ptr.x - x_of(zone.start)).abs(),
        1,
    ));
    candidates.push((
        WaveHandle::SampleEnd,
        (local_ptr.x - x_of(zone.end)).abs(),
        1,
    ));

    candidates
        .into_iter()
        .filter(|(_, dist, _)| *dist <= hit_px)
        .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.cmp(&b.2)))
        .map(|(h, _, _)| h)
}

#[allow(clippy::too_many_arguments)]
fn drive_wave_handle_drag(
    ui: &Ui,
    _t: &Tokens,
    part: usize,
    grp: usize,
    plot_id: &str,
    zone: &EditorZone,
    view_range: [f32; 2],
    state: &WorkbenchUiState,
    local: &mut MappingWaveLocal,
    out: &mut Vec<Action>,
) -> Option<WaveHandle> {
    let rect = ui.rect(plot_id)?;
    if rect.w <= 1.0 || rect.h <= 1.0 {
        return None;
    }
    let local_ptr = ui
        .last_pointer()
        .map(|p| Point::new(p.x - rect.x, p.y - rect.y));
    let dragging_this = ui.active(plot_id) && ui.last_buttons().primary && !ui.mods().alt;
    let hit_px = SPACE;

    if dragging_this {
        let same_zone = local.wave_drag.is_some_and(|s| s.zone == zone.index);
        if !same_zone
            && let Some(ptr) = local_ptr
            && let Some(handle) = hit_test_wave_handle(zone, view_range, rect, ptr, hit_px)
        {
            let total_frames = zone.end.max(zone.loop_end).max(1);
            let init_frame = match handle {
                WaveHandle::SampleStart => zone.start,
                WaveHandle::SampleEnd => zone.end,
                WaveHandle::LoopStart => zone.loop_start,
                WaveHandle::LoopEnd => zone.loop_end,
            };
            local.wave_drag = Some(WaveDragSession {
                zone: zone.index,
                handle,
                total_frames,
                last_frame: init_frame,
            });
        }

        if let (Some(sess), Some(ptr)) = (local.wave_drag.as_mut(), local_ptr)
            && sess.zone == zone.index
        {
            let [view_lo, view_hi] = view_range;
            let span = (view_hi - view_lo).max(1e-4);
            let norm = (view_lo + (ptr.x / rect.w).clamp(0.0, 1.0) * span).clamp(0.0, 1.0);
            let raw_frame = (f64::from(norm) * f64::from(sess.total_frames)).round() as u32;

            match sess.handle {
                WaveHandle::SampleStart => {
                    let max_start = zone.end.max(1).saturating_sub(1);
                    let next = raw_frame.min(max_start);
                    if next != sess.last_frame {
                        sess.last_frame = next;
                        emit_edit(
                            out,
                            part,
                            drag_tx_id(part, 12, grp, zone.index),
                            EditOp::SetZoneSampleStart {
                                group: grp,
                                zone: zone.index,
                                start: next,
                                end: zone.end.max(next + 1),
                            },
                        );
                    }
                }
                WaveHandle::SampleEnd => {
                    let min_end = zone.start.saturating_add(1).min(sess.total_frames);
                    let next = raw_frame.clamp(min_end, sess.total_frames);
                    if next != sess.last_frame {
                        sess.last_frame = next;
                        emit_edit(
                            out,
                            part,
                            drag_tx_id(part, 12, grp, zone.index),
                            EditOp::SetZoneSampleStart {
                                group: grp,
                                zone: zone.index,
                                start: zone.start,
                                end: next,
                            },
                        );
                    }
                }
                WaveHandle::LoopStart => {
                    let max_ls = zone.loop_end.max(1).saturating_sub(1);
                    let mut next = raw_frame.min(max_ls);
                    if state.wave_zero_cross_snap {
                        next =
                            snap_to_zero_crossing(&zone.peaks, next, sess.total_frames).min(max_ls);
                    }
                    if next != sess.last_frame {
                        sess.last_frame = next;
                        let end = zone.loop_end.max(next + 1).min(sess.total_frames);
                        emit_edit(
                            out,
                            part,
                            drag_tx_id(part, 13, grp, zone.index),
                            EditOp::SetZoneLoop {
                                group: grp,
                                zone: zone.index,
                                start: next,
                                end,
                                crossfade: zone.loop_crossfade.min(end.saturating_sub(next)),
                                zero_crossing_snap: state.wave_zero_cross_snap,
                                mode: zone.loop_mode,
                            },
                        );
                    }
                }
                WaveHandle::LoopEnd => {
                    let min_le = zone.loop_start.saturating_add(1).min(sess.total_frames);
                    let mut next = raw_frame.clamp(min_le, sess.total_frames);
                    if state.wave_zero_cross_snap {
                        next = snap_to_zero_crossing(&zone.peaks, next, sess.total_frames)
                            .clamp(min_le, sess.total_frames);
                    }
                    if next != sess.last_frame {
                        sess.last_frame = next;
                        emit_edit(
                            out,
                            part,
                            drag_tx_id(part, 13, grp, zone.index),
                            EditOp::SetZoneLoop {
                                group: grp,
                                zone: zone.index,
                                start: zone.loop_start,
                                end: next,
                                crossfade: zone
                                    .loop_crossfade
                                    .min(next.saturating_sub(zone.loop_start)),
                                zero_crossing_snap: state.wave_zero_cross_snap,
                                mode: zone.loop_mode,
                            },
                        );
                    }
                }
            }
            return Some(sess.handle);
        }
    } else if local.wave_drag.is_some_and(|s| s.zone == zone.index) {
        local.wave_drag = None;
    }

    if ui.hovered(plot_id)
        && let Some(ptr) = local_ptr
    {
        return hit_test_wave_handle(zone, view_range, rect, ptr, hit_px);
    }
    None
}

/// The visible part of the sample, `0..=1`.
fn wave_window(state: &WorkbenchUiState) -> [f32; 2] {
    let lo = state.wave_view.x.lo.clamp(0.0, 1.0);
    let hi = state.wave_view.x.hi.clamp(lo + 1e-4, 1.0);
    [lo as f32, hi as f32]
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn build_lane_edit_stage(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    part_u8: u8,
    grp: usize,
    zones: &[&EditorZone],
    selected_zone: Option<&EditorZone>,
    (view_lo_key, view_hi_key): (u8, u8),
    keyswitches: &[KeyswitchInfo],
    ctx_state_key: &str,
    top_h: f32,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    local: &mut MappingWaveLocal,
    out: &mut Vec<Action>,
) -> El {
    let selected_idx = selected_zone.map(|z| z.index);
    let max_frames = zones
        .iter()
        .map(|z| z.end.max(z.loop_end))
        .max()
        .unwrap_or(48_000)
        .max(1);

    // Synchronized horizontal PanZoom across all zone lanes.
    let pan_zoom = PanZoom::timeline(PanSpan::UNIT).min_span(0.02);
    for z in zones {
        let lid = format!("ed-{part}-wave-plot-{}", z.index);
        let _ = Cx::new(ui).run(lid.as_str(), &pan_zoom, &mut state.wave_view);
    }

    let [view_lo, view_hi] = wave_window(state);
    let track_w = CONTROL * 9.0;

    // Shared DAW Timeline Ruler (ms assuming 48 kHz display units).
    let total_ms = f64::from(max_frames) / 48.0;
    let time_ticks: Vec<(f32, String)> = (0..=6)
        .map(|i| {
            let u = i as f32 / 6.0;
            let norm = view_lo + u * (view_hi - view_lo);
            let ms = (f64::from(norm) * total_ms).round() as u32;
            (u, format!("{ms} ms"))
        })
        .collect();
    let time_ruler = ruler(t, time_ticks).h(t.size.line);

    let ruler_row = region(
        t,
        Plane::Panel,
        across(
            t,
            [spacer().w(track_w).fixed(), time_ruler.grow(1.0).min_w(0)],
        ),
    );

    // Stacked Collapsible Per-Zone DAW Waveform Lanes.
    let mut lane_rows: Vec<El> = Vec::with_capacity(zones.len());
    for z in zones {
        let is_sel = selected_idx == Some(z.index) || local.selected_zones.contains(&z.index);
        let collapsed = local.collapsed_lanes.contains(&z.index);
        let lane_hdr_id = format!("ed-{part}-lane-hdr-{}", z.index);

        if activated(ui, &lane_hdr_id) {
            select_zone_click(ui, part_u8, grp, z.index, selection, local);
        }
        if ui.clicked_with(&lane_hdr_id, Button::Secondary) {
            select_zone_click(ui, part_u8, grp, z.index, selection, local);
            let pos = ui
                .last_pointer()
                .map_or(Point::new(0.0, 0.0), |p| Point::new(p.x, p.y));
            let ctx = ui.local::<ZoneListMenuState>(ctx_state_key);
            ctx.open = true;
            ctx.zone = z.index;
            ctx.pos = pos;
        }

        let fold_r = press(
            ui,
            t,
            format!("ed-{part}-lane-fold-{}", z.index),
            None,
            if collapsed { "+" } else { "-" },
            PressTone::Quiet,
        );
        if fold_r.changed {
            if collapsed {
                local.collapsed_lanes.remove(&z.index);
            } else {
                local.collapsed_lanes.insert(z.index);
            }
        }

        let mut purged = z.purged;
        let purge_r = switch(
            ui,
            t,
            format!("ed-{part}-lane-{}-purge", z.index),
            SwitchKind::Plain,
            "P",
            &mut purged,
            true,
        );
        if purge_r.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetZonePurged {
                    group: grp,
                    zone: z.index,
                    purged,
                },
            );
        }

        let short = short_sample_name(&z.sample_name, z.index);
        let range = format!(
            "{} {}–{} {}–{}",
            note_name(z.root),
            note_name(z.key_lo),
            note_name(z.key_hi),
            z.vel_lo,
            z.vel_hi,
        );
        let name_el = row![
            text(
                t,
                short,
                TextSize::Caption,
                if z.purged {
                    TextTone::Secondary
                } else {
                    TextTone::Primary
                },
            )
            .shrink(1.0)
        ]
        .align(Align::Center)
        .grow(1.0)
        .min_w(0)
        .id(&lane_hdr_id)
        .control(A11y::new(
            format!("Select lane zone {}", z.index + 1),
            "button",
        ))
        .tip(z.sample_name.clone());
        let title_inner = cells(t, [fold_r.el, name_el, purge_r.el]).align(Align::Center);
        let title = if is_sel {
            region(t, Plane::Control, title_inner)
        } else {
            title_inner
        };

        if collapsed {
            let range_el = label(t, range)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .lines(1);
            lane_rows.push(across(
                t,
                [
                    region(t, Plane::Sidebar, title).w(track_w).fixed(),
                    region(
                        t,
                        Plane::Well,
                        strip_nowrap(t, [range_el]).pad((SPACE, 0.0)),
                    )
                    .grow(1.0)
                    .min_w(0),
                ],
            ));
            continue;
        }

        // Collapsible DAW Lane Body: left mix controls (`Vol` as left-to-right `ParamKind::Level`).
        let mut vol_v = f64::from(z.volume_db);
        let vol_r = param(
            ui,
            t,
            ParamKind::Level,
            &mut ScalarValue::new(
                format!("ed-{part}-lane-{}-vol", z.index),
                &mut vol_v,
                -60.0..=12.0,
            )
            .label("Vol")
            .default(0.0)
            .widest_text("-60.0")
            .format(format_vol_short),
            None,
        );

        let mut pan_v = f64::from(z.pan);
        let pan_r = param(
            ui,
            t,
            ParamKind::Bar,
            &mut ScalarValue::new(
                format!("ed-{part}-lane-{}-pan", z.index),
                &mut pan_v,
                -1.0..=1.0,
            )
            .label("Pan")
            .default(0.0)
            .bipolar(true)
            .widest_text("L100")
            .format(format_pan)
            .no_parse(),
            None,
        );

        if vol_r.changed || pan_r.changed {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 14, grp, z.index),
                EditOp::SetZoneMix {
                    group: grp,
                    zone: z.index,
                    volume_db: vol_v as f32,
                    pan: pan_v as f32,
                    tune_semitones: z.tune_semitones,
                    reverse: z.reverse,
                },
            );
        }

        let range_line = label(t, range)
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el()
            .lines(1);
        let track = region(
            t,
            Plane::Sidebar,
            down(
                t,
                [
                    title,
                    strip_nowrap(t, [range_line])
                        .align(Align::Center)
                        .pad((SPACE, 0.0))
                        .h(CONTROL),
                    vol_r.el,
                    pan_r.el,
                ],
            ),
        )
        .w(track_w)
        .fixed();

        let plot_id = format!("ed-{part}-wave-plot-{}", z.index);
        let plot_h = CONTROL * 4.0 + 2.0 * HAIR;
        let active_handle = drive_wave_handle_drag(
            ui,
            t,
            part,
            grp,
            &plot_id,
            z,
            [view_lo, view_hi],
            state,
            local,
            out,
        );
        let plot_el = build_zone_waveform_plot(
            t,
            &plot_id,
            z,
            [view_lo, view_hi],
            is_sel.then_some(state.wave_slice_norm),
            active_handle,
            plot_h,
        )
        .grow(1.0)
        .min_w(0);

        lane_rows.push(across(
            t,
            [track, region(t, Plane::Well, plot_el).grow(1.0).min_w(0)],
        ));
    }

    let piano_h = CONTROL * 2.0;
    let lanes_h = (top_h - t.size.line - piano_h - HAIR * 2.0).max(CONTROL * 6.0);

    let piano_el = build_aligned_piano(
        ui,
        t,
        &format!("ed-{part}-lane-piano"),
        zones,
        selected_zone,
        (view_lo_key, view_hi_key),
        keyswitches,
        part_u8,
        grp,
        selection,
        local,
        piano_h,
    );
    let lanes = beside_thumb(down(t, lane_rows))
        .max_h(lanes_h)
        .scroll_y()
        .id(format!("ed-{part}-lanes-scroll"));

    down(t, [beside_thumb(ruler_row), lanes, piano_el])
}

/// The upper edge of the peak envelope inside `[lo, hi]`, in plot fractions: `x` across, `y` down
/// from `mid` by at most `reach`. Never more than [`ENVELOPE_POINTS`] points, each the loudest of
/// the peaks it covers.
fn envelope(peaks: &[f32], [lo, hi]: [f32; 2], mid: f32, reach: f32) -> Arc<[(f32, f32)]> {
    let Some(last) = peaks.len().checked_sub(1).filter(|&l| l > 0) else {
        return Arc::from([]);
    };
    let first = (lo * last as f32).floor() as usize;
    let end = ((hi * last as f32).ceil() as usize).min(last);
    let step = (end - first).div_ceil(ENVELOPE_POINTS).max(1);
    let span = (hi - lo).max(1e-4);
    (first..=end)
        .step_by(step)
        .map(|i| {
            let loudest = peaks
                .iter()
                .skip(i)
                .take(step)
                .fold(0.0_f32, |a, p| a.max(p.abs()))
                .min(1.0);
            let x = (i as f32 / last as f32 - lo) / span;
            (x.clamp(0.0, 1.0), mid - loudest * reach)
        })
        .collect()
}

/// Builds a live `signal_plot` with `zone.peaks`, Loop Region & Crossfade ramp, draggable
/// Sample Start/End and Loop Start/End rails, and dashed Slice markers.
fn build_zone_waveform_plot(
    t: &Tokens,
    plot_id: &str,
    zone: &EditorZone,
    view_range: [f32; 2],
    head: Option<f32>,
    active_handle: Option<WaveHandle>,
    plot_h: f32,
) -> El {
    let frames = zone.end.max(zone.loop_end).max(1);
    let time_axis = AxisScale::linear(0.0, f64::from(frames));
    let [view_lo, view_hi] = view_range;
    let span = (view_hi - view_lo).max(1e-4);
    let to_screen_x = |norm: f32| (norm - view_lo) / span;

    let start_norm = time_axis.place(f64::from(zone.start)) as f32;
    let end_norm = time_axis.place(f64::from(zone.end)) as f32;
    let loop_s_norm = time_axis.place(f64::from(zone.loop_start)) as f32;
    let loop_e_norm = time_axis.place(f64::from(zone.loop_end)) as f32;

    let mut x_ticks = vec![(start_norm, "S".to_owned()), (end_norm, "E".to_owned())];
    if zone.loop_end > zone.loop_start {
        x_ticks.push((loop_s_norm, "LS".to_owned()));
        x_ticks.push((loop_e_norm, "LE".to_owned()));
    }

    let plot = Plot {
        view: PlotView {
            time: [view_lo, view_hi],
            ..PlotView::default()
        },
        points: Vec::new(),
        evaluate: Box::new(|_| 0.5),
        signal: Some(PlotSignal::Wave {
            samples: Arc::new(Vec::new()),
            side: None,
            duration: 1.0,
            reference: None,
        }),
        x_ticks,
        y_ticks: Vec::new(),
        head,
        ..Plot::default()
    };

    let base_plot = signal_plot(plot_id, plot_style(t, Tone::Accent), plot)
        .min_h(plot_h)
        .h(plot_h)
        .shrink(0);

    // Marks span the plot below its ruler.
    let top_y = (RULER / plot_h).min(0.5);
    let bot_y = 1.0_f32;
    let mut layers = vec![base_plot];
    let mid = f32::midpoint(top_y, bot_y);
    let upper = envelope(&zone.peaks, view_range, mid, (bot_y - top_y) * 0.45);
    if upper.len() > 1 {
        let lower: Arc<[(f32, f32)]> = upper.iter().map(|&(x, y)| (x, 2.0 * mid - y)).collect();
        for half in [upper, lower] {
            layers.push(shade(t, half, mid, Tone::Accent, 0.55));
        }
    }

    let mut handle_dots: Vec<(f32, f32)> = Vec::with_capacity(4);
    let mut lit_dot: Option<usize> = None;

    // 1. Loop Region + Crossfade ramp + crisp top bar & draggable edge handles.
    if zone.loop_end > zone.loop_start && !matches!(zone.loop_mode, LoopMode::OneShot) {
        let lx0 = to_screen_x(loop_s_norm).clamp(0.0, 1.0);
        let lx1 = to_screen_x(loop_e_norm).clamp(0.0, 1.0);
        if lx1 > lx0 + 1e-3 {
            let active_loop = matches!(zone.loop_mode, LoopMode::Forward | LoopMode::PingPong);
            let fill_alpha = if active_loop { 0.12 } else { 0.06 };
            let xfade_alpha = if active_loop { 0.14 } else { 0.08 };
            layers.push(shade(
                t,
                Arc::from([(lx0, top_y), (lx1, top_y)]),
                bot_y,
                Tone::Accent,
                fill_alpha,
            ));
            // Bar along the top of the loop.
            layers.push(
                tiles(
                    t,
                    Arc::from([[lx0, lx1, top_y, top_y + t.space.xxs / plot_h]]),
                    Tone::Accent,
                )
                .pass_through(),
            );
            // Crossfade diagonal ramp wedge when loop crossfade > 0.
            if zone.loop_crossfade > 0 {
                let xf_norm = time_axis.place(f64::from(zone.loop_crossfade)) as f32;
                let xf_w = (xf_norm / span).min(lx1 - lx0);
                if xf_w > 0.005 {
                    let xf_start = (lx1 - xf_w).max(lx0);
                    layers.push(shade(
                        t,
                        Arc::from([(xf_start, bot_y), (lx1, top_y)]),
                        bot_y,
                        Tone::Accent,
                        xfade_alpha,
                    ));
                    layers.push(guide_line(
                        Arc::from([(xf_start, bot_y), (lx1, top_y)]),
                        t.tone(Tone::Accent),
                        HAIR,
                        true,
                    ));
                }
            }
            // Crisp Loop Start & Loop End vertical rails (bold when hovered/dragged).
            let ls_hot = active_handle == Some(WaveHandle::LoopStart);
            let le_hot = active_handle == Some(WaveHandle::LoopEnd);
            layers.push(guide_line(
                Arc::from([(lx0, top_y), (lx0, bot_y)]),
                t.tone(if ls_hot { Tone::Ink } else { Tone::Accent }),
                if ls_hot {
                    t.stroke.bold
                } else {
                    t.stroke.regular
                },
                false,
            ));
            layers.push(guide_line(
                Arc::from([(lx1, top_y), (lx1, bot_y)]),
                t.tone(if le_hot { Tone::Ink } else { Tone::Accent }),
                if le_hot {
                    t.stroke.bold
                } else {
                    t.stroke.regular
                },
                false,
            ));
            if ls_hot {
                lit_dot = Some(handle_dots.len());
            }
            handle_dots.push((lx0, top_y));
            if le_hot {
                lit_dot = Some(handle_dots.len());
            }
            handle_dots.push((lx1, top_y));
        }
    }

    // 2. Sample Start / End vertical markers (bold when hovered/dragged).
    let sx = to_screen_x(start_norm);
    if (0.0..=1.0).contains(&sx) {
        let hot = active_handle == Some(WaveHandle::SampleStart);
        layers.push(guide_line(
            Arc::from([(sx, top_y), (sx, bot_y)]),
            t.tone(Tone::Ink),
            if hot { t.stroke.bold } else { t.stroke.regular },
            false,
        ));
        if hot {
            lit_dot = Some(handle_dots.len());
            handle_dots.push((sx, top_y));
        }
    }
    let ex = to_screen_x(end_norm);
    if (0.0..=1.0).contains(&ex) {
        let hot = active_handle == Some(WaveHandle::SampleEnd);
        layers.push(guide_line(
            Arc::from([(ex, top_y), (ex, bot_y)]),
            t.tone(if hot { Tone::Ink } else { Tone::Dim }),
            if hot { t.stroke.bold } else { HAIR },
            false,
        ));
        if hot {
            lit_dot = Some(handle_dots.len());
            handle_dots.push((ex, top_y));
        }
    }

    if !handle_dots.is_empty() {
        layers.push(nodes(t, handle_dots, Tone::Ink, lit_dot));
    }

    // 3. Slice markers (dashed lines).
    let slice_ink = t.tone(Tone::Ink);
    for &sl in &zone.slices {
        let sl_norm = time_axis.place(f64::from(sl)) as f32;
        let x = to_screen_x(sl_norm);
        if (0.0..=1.0).contains(&x) {
            layers.push(guide_line(
                Arc::from([(x, top_y), (x, bot_y)]),
                slice_ink,
                HAIR,
                true,
            ));
        }
    }

    let cursor = if active_handle.is_some() {
        Cursor::EwResize
    } else {
        Cursor::Default
    };
    stack(layers)
        .min_h(plot_h)
        .h(plot_h)
        .shrink(0)
        .cursor(cursor)
}

#[allow(clippy::too_many_arguments)]
fn build_slice_controls(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    grp: usize,
    zone: &EditorZone,
    frames: u32,
    state: &WorkbenchUiState,
    out: &mut Vec<Action>,
) -> (Vec<El>, Vec<El>) {
    let frames_f = f64::from(frames);
    let z = zone.index;
    let add_slice = press(
        ui,
        t,
        format!("ed-{part}-z-{z}-slice-add"),
        None,
        "+ Slice",
        PressTone::Quiet,
    );
    let auto4 = press(
        ui,
        t,
        format!("ed-{part}-z-{z}-slice-4"),
        None,
        "4",
        PressTone::Quiet,
    );
    let auto8 = press(
        ui,
        t,
        format!("ed-{part}-z-{z}-slice-8"),
        None,
        "8",
        PressTone::Quiet,
    );
    let clr_slice = press(
        ui,
        t,
        format!("ed-{part}-z-{z}-slice-clr"),
        Some(Icon::Close),
        "Clear slices",
        PressTone::Quiet,
    );

    if add_slice.changed {
        let mut next = zone.slices.clone();
        let raw_fr = (f64::from(state.wave_slice_norm) * frames_f).round() as u32;
        let fr = if state.wave_zero_cross_snap {
            snap_to_zero_crossing(&zone.peaks, raw_fr, frames)
        } else {
            raw_fr
        };
        if !next.contains(&fr) {
            next.push(fr);
            next.sort_unstable();
            emit_edit(
                out,
                part,
                0,
                EditOp::SetZoneSlice {
                    group: grp,
                    zone: zone.index,
                    slices: next,
                },
            );
        }
    }
    if auto4.changed || auto8.changed {
        let count = if auto8.changed { 8u32 } else { 4u32 };
        let slices: Vec<u32> = (1..count)
            .map(|i| {
                let raw = frames.saturating_mul(i) / count;
                if state.wave_zero_cross_snap {
                    snap_to_zero_crossing(&zone.peaks, raw, frames)
                } else {
                    raw
                }
            })
            .collect();
        emit_edit(
            out,
            part,
            0,
            EditOp::SetZoneSlice {
                group: grp,
                zone: zone.index,
                slices,
            },
        );
    }
    if clr_slice.changed && !zone.slices.is_empty() {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetZoneSlice {
                group: grp,
                zone: zone.index,
                slices: Vec::new(),
            },
        );
    }

    let mut slice_chips = Vec::with_capacity(zone.slices.len());
    for (si, &fr) in zone.slices.iter().enumerate() {
        let chip = press(
            ui,
            t,
            format!("ed-{part}-z-{}-sl-{si}", zone.index),
            None,
            &format!("{fr} ×"),
            PressTone::Quiet,
        );
        if chip.changed {
            let mut next = zone.slices.clone();
            if si < next.len() {
                next.remove(si);
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetZoneSlice {
                        group: grp,
                        zone: zone.index,
                        slices: next,
                    },
                );
            }
        }
        slice_chips.push(chip.el.tip(format!("Remove slice {}", si + 1)));
    }

    (
        vec![
            add_slice.el.tip("Add slice"),
            auto4.el.tip("Four equal slices"),
            auto8.el.tip("Eight equal slices"),
            clr_slice.el,
        ],
        slice_chips,
    )
}

/// Right-hand **Zone Mapping Inspector** attached exclusively to the 2D Mapping Grid:
/// explicit scope header + breathable `ui::fields` of ONLY Zone Mapping controls + scrollable
/// `Zones in Group` list.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn build_zone_mapping_inspector(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    part_u8: u8,
    grp: usize,
    path_entry_id: &str,
    ctx_state_key: &str,
    zones: &[&EditorZone],
    selected_zone: Option<&EditorZone>,
    top_h: f32,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    local: &mut MappingWaveLocal,
    out: &mut Vec<Action>,
) -> El {
    let mut blocks: Vec<El> = Vec::new();
    let multi_count = local.selected_zones.len();

    if let Some(zone) = selected_zone {
        let z = zone.index;
        let zone_pos = zones
            .iter()
            .position(|item| item.index == z)
            .map_or(1, |pos| pos + 1);
        let short = short_sample_name(&zone.sample_name, z);
        let scope_title = if multi_count > 1 {
            format!("{multi_count} Zones Selected (batch edit)")
        } else {
            format!("Zone {zone_pos} of {} · {short}", zones.len())
        };
        let target_zones: Vec<&EditorZone> = if multi_count > 1 {
            zones
                .iter()
                .copied()
                .filter(|item| local.selected_zones.contains(&item.index))
                .collect()
        } else {
            vec![zone]
        };

        // --- A. Explicit Scope Header ---
        blocks.push(
            ui::head(
                t,
                Plane::Panel,
                text(t, scope_title, TextSize::Body, TextTone::Primary)
                    .shrink(1.0)
                    .tip(zone.sample_name.clone()),
                row![],
            )
            .id(format!("ed-{part}-zone-scope-head")),
        );

        // --- B. Breathable Zone Mapping Fields (`ui::fields` on `Plane::Panel`) ---
        // `Vol` uses `ParamKind::Level` (fills cleanly left-to-right, NEVER bipolar from center!).
        let mut vol_v = f64::from(zone.volume_db);
        let vol_r = param(
            ui,
            t,
            ParamKind::Level,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-vol"), &mut vol_v, -60.0..=12.0)
                .label("Vol")
                .default(0.0)
                .widest_text("-60.0 dB")
                .format(format_db),
            None,
        );

        let mut pan_v = f64::from(zone.pan);
        let pan_r = param(
            ui,
            t,
            ParamKind::Bar,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-pan"), &mut pan_v, -1.0..=1.0)
                .label("Pan")
                .default(0.0)
                .bipolar(true)
                .widest_text("L100")
                .format(format_pan)
                .no_parse(),
            None,
        );

        let mut tune_v = f64::from(zone.tune_semitones);
        let tune_r = param(
            ui,
            t,
            ParamKind::Box,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-tune"), &mut tune_v, -24.0..=24.0)
                .label("Tune")
                .default(0.0)
                .bipolar(true)
                .widest_text("-24.0 st")
                .format(format_st),
            None,
        );

        if vol_r.changed || pan_r.changed || tune_r.changed {
            for tz in &target_zones {
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 14, grp, tz.index),
                    EditOp::SetZoneMix {
                        group: grp,
                        zone: tz.index,
                        volume_db: if vol_r.changed {
                            vol_v as f32
                        } else {
                            tz.volume_db
                        },
                        pan: if pan_r.changed { pan_v as f32 } else { tz.pan },
                        tune_semitones: if tune_r.changed {
                            tune_v as f32
                        } else {
                            tz.tune_semitones
                        },
                        reverse: tz.reverse,
                    },
                );
            }
        }

        let mut root_v = f64::from(zone.root);
        let root_r = param(
            ui,
            t,
            ParamKind::Box,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-root"), &mut root_v, 0.0..=127.0)
                .label("Root")
                .default(60.0)
                .steps(127)
                .widest_text("G#8")
                .format(format_note)
                .parse(parse_typed_note),
            None,
        );

        let mut klo_v = f64::from(zone.key_lo);
        let klo_r = param(
            ui,
            t,
            ParamKind::Box,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-klo"), &mut klo_v, 0.0..=127.0)
                .label("Key lo")
                .default(0.0)
                .steps(127)
                .widest_text("G#8")
                .format(format_note)
                .parse(parse_typed_note),
            None,
        );

        let mut khi_v = f64::from(zone.key_hi);
        let khi_r = param(
            ui,
            t,
            ParamKind::Box,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-khi"), &mut khi_v, 0.0..=127.0)
                .label("Key hi")
                .default(127.0)
                .steps(127)
                .widest_text("G#8")
                .format(format_note)
                .parse(parse_typed_note),
            None,
        );

        if klo_r.changed || khi_r.changed || root_r.changed {
            let new_lo = (klo_v.round() as u8).min(127);
            let new_hi = (khi_v.round() as u8).max(new_lo).min(127);
            let new_root = (root_v.round() as u8).min(127);
            for tz in &target_zones {
                let lo = if klo_r.changed { new_lo } else { tz.key_lo };
                let hi = if khi_r.changed { new_hi } else { tz.key_hi }.max(lo);
                let root = if root_r.changed { new_root } else { tz.root };
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 10, grp, tz.index),
                    EditOp::SetZoneKeyRange {
                        group: grp,
                        zone: tz.index,
                        lo,
                        hi,
                        root,
                    },
                );
            }
        }

        let mut vlo_v = f64::from(zone.vel_lo);
        let vlo_r = param(
            ui,
            t,
            ParamKind::Box,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-vlo"), &mut vlo_v, 1.0..=127.0)
                .label("Vel lo")
                .default(1.0)
                .steps(126)
                .widest_text("127")
                .format(format_int),
            None,
        );

        let mut vhi_v = f64::from(zone.vel_hi);
        let vhi_r = param(
            ui,
            t,
            ParamKind::Box,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-vhi"), &mut vhi_v, 1.0..=127.0)
                .label("Vel hi")
                .default(127.0)
                .steps(126)
                .widest_text("127")
                .format(format_int),
            None,
        );

        if vlo_r.changed || vhi_r.changed {
            let new_lo = (vlo_v.round() as u8).clamp(1, 127);
            let new_hi = (vhi_v.round() as u8).clamp(new_lo, 127);
            for tz in &target_zones {
                let lo = if vlo_r.changed { new_lo } else { tz.vel_lo };
                let hi = if vhi_r.changed { new_hi } else { tz.vel_hi }.max(lo);
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 11, grp, tz.index),
                    EditOp::SetZoneVelRange {
                        group: grp,
                        zone: tz.index,
                        lo,
                        hi,
                    },
                );
            }
        }

        let (xf_ki, xf_ko, xf_vi, xf_vo) = zone.crossfade;
        let mut ki_v = f64::from(xf_ki);
        let ki_r = param(
            ui,
            t,
            ParamKind::Box,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-xfki"), &mut ki_v, 0.0..=24.0)
                .label("Fade key in")
                .default(0.0)
                .steps(24)
                .widest_text("24 st")
                .format(format_st_int),
            None,
        );

        let mut ko_v = f64::from(xf_ko);
        let ko_r = param(
            ui,
            t,
            ParamKind::Box,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-xfko"), &mut ko_v, 0.0..=24.0)
                .label("Fade key out")
                .default(0.0)
                .steps(24)
                .widest_text("24 st")
                .format(format_st_int),
            None,
        );

        let mut vi_v = f64::from(xf_vi);
        let vi_r = param(
            ui,
            t,
            ParamKind::Box,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-xfvi"), &mut vi_v, 0.0..=64.0)
                .label("Fade vel in")
                .default(0.0)
                .steps(64)
                .widest_text("64")
                .format(format_int),
            None,
        );

        let mut vo_v = f64::from(xf_vo);
        let vo_r = param(
            ui,
            t,
            ParamKind::Box,
            &mut ScalarValue::new(format!("ed-{part}-z-{z}-xfvo"), &mut vo_v, 0.0..=64.0)
                .label("Fade vel out")
                .default(0.0)
                .steps(64)
                .widest_text("64")
                .format(format_int),
            None,
        );

        if ki_r.changed || ko_r.changed || vi_r.changed || vo_r.changed {
            let new_ki = ki_v.round().clamp(0.0, 24.0) as u8;
            let new_ko = ko_v.round().clamp(0.0, 24.0) as u8;
            let new_vi = vi_v.round().clamp(0.0, 64.0) as u8;
            let new_vo = vo_v.round().clamp(0.0, 64.0) as u8;
            for tz in &target_zones {
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 15, grp, tz.index),
                    EditOp::SetZoneCrossfade {
                        group: grp,
                        zone: tz.index,
                        key_in: if ki_r.changed { new_ki } else { tz.crossfade.0 },
                        key_out: if ko_r.changed { new_ko } else { tz.crossfade.1 },
                        vel_in: if vi_r.changed { new_vi } else { tz.crossfade.2 },
                        vel_out: if vo_r.changed { new_vo } else { tz.crossfade.3 },
                    },
                );
            }
        }

        blocks.push(
            ui::fields(
                t,
                CONTROL * 5.0,
                vec![
                    vol_r.el, pan_r.el, tune_r.el, root_r.el, klo_r.el, khi_r.el, vlo_r.el,
                    vhi_r.el, ki_r.el, ko_r.el, vi_r.el, vo_r.el,
                ],
            )
            .id(format!("ed-{part}-zone-mapping-fields")),
        );
    } else {
        blocks.push(
            ui::head(
                t,
                Plane::Panel,
                text(t, "No Zone Selected", TextSize::Body, TextTone::Secondary),
                row![],
            )
            .id(format!("ed-{part}-zone-scope-head")),
        );
        blocks.push(region(
            t,
            Plane::Panel,
            row![text(
                t,
                "Drop audio files on the grid or add a sample below",
                TextSize::Caption,
                TextTone::Secondary
            )]
            .pad(SPACE),
        ));
    }

    // --- C. Zones in Group: single clean `[Sample path] [+ Zone]` + scrollable zone list ---
    blocks.push(ui::head(
        t,
        Plane::Sidebar,
        text(
            t,
            format!("Zones in Group ({})", zones.len()),
            TextSize::Caption,
            TextTone::Secondary,
        ),
        row![],
    ));

    let path_entry = entry(
        ui,
        t,
        path_entry_id,
        "Sample path",
        &mut state.add_zone_path,
    );
    if path_entry.changed && !state.add_zone_path.trim().is_empty() {
        state.add_zone_hint = None;
    }
    let add_r = press(
        ui,
        t,
        format!("ed-{part}-zone-add"),
        None,
        "+ Zone",
        PressTone::Quiet,
    );
    if add_r.changed || path_entry.submitted {
        try_add_zone(ui, path_entry_id, part, grp, zones.len(), state, out);
    }

    blocks.push(across(t, [path_entry.el.flex(1.0).min_w(0), add_r.el]).shrink(0));
    if let Some(hint) = &state.add_zone_hint {
        blocks.push(
            row![text(t, hint, TextSize::Caption, TextTone::Danger)]
                .pad((SPACE, TIGHT))
                .id(format!("ed-{part}-zone-add-hint")),
        );
    }

    let selected_idx = selected_zone.map(|z| z.index);
    let mut zone_rows: Vec<El> = Vec::with_capacity(zones.len());
    for z in zones {
        let row_id = format!("ed-{part}-zone-row-{}", z.index);
        if activated(ui, &row_id) {
            select_zone_click(ui, part_u8, grp, z.index, selection, local);
        }
        if ui.clicked_with(&row_id, Button::Secondary) {
            select_zone_click(ui, part_u8, grp, z.index, selection, local);
            let pos = ui
                .last_pointer()
                .map_or(Point::new(0.0, 0.0), |p| Point::new(p.x, p.y));
            let ctx = ui.local::<ZoneListMenuState>(ctx_state_key);
            ctx.open = true;
            ctx.zone = z.index;
            ctx.pos = pos;
        }

        let mut purged = z.purged;
        let purge_r = switch(
            ui,
            t,
            format!("ed-{part}-zone-{}-purge", z.index),
            SwitchKind::Plain,
            "P",
            &mut purged,
            true,
        );
        if purge_r.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetZonePurged {
                    group: grp,
                    zone: z.index,
                    purged,
                },
            );
        }

        let del_r = press(
            ui,
            t,
            format!("ed-{part}-zone-{}-remove", z.index),
            Some(Icon::Close),
            "Remove zone",
            PressTone::Danger,
        );
        if del_r.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::RemoveZone {
                    group: grp,
                    zone: z.index,
                },
            );
        }

        let name = short_sample_name(&z.sample_name, z.index);
        let is_sel = selected_idx == Some(z.index) || local.selected_zones.contains(&z.index);
        let lead = cells(
            t,
            [
                text(
                    t,
                    name,
                    TextSize::Caption,
                    if z.purged {
                        TextTone::Secondary
                    } else {
                        TextTone::Primary
                    },
                )
                .shrink(1.0)
                .grow(1.0),
                num(
                    t,
                    format!("{}–{}", note_name(z.key_lo), note_name(z.key_hi)),
                    "G#2–G#2",
                ),
                num(t, format!("{}–{}", z.vel_lo, z.vel_hi), "127–127"),
            ],
        )
        .align(Align::Center);
        let end = strip_nowrap(t, [purge_r.el, del_r.el]).align(Align::Center);
        zone_rows.push(
            item(t, &row_id, is_sel, None, lead, end)
                .control(A11y::new(format!("Select zone {}", z.index + 1), "button"))
                .tip(z.sample_name.clone()),
        );
    }

    // Reserve exact height above the scrollable list (scope header + fields + list header + add row).
    let fields_h_est = if selected_zone.is_some() {
        CONTROL * 6.0 + TIGHT * 5.0 + SPACE * 2.0 + HAIR
    } else {
        CONTROL + SPACE * 2.0 + HAIR
    };
    let fields_h = ui
        .rect(format!("ed-{part}-zone-mapping-fields"))
        .map_or(fields_h_est, |r| r.h + HAIR);
    let chrome_above = (CONTROL + HAIR) * 3.0 + fields_h;
    let list_max_h = (top_h - chrome_above).max(CONTROL * 2.0);
    blocks.push(
        col(zone_rows)
            .align(Align::Stretch)
            .max_h(list_max_h)
            .scroll_y()
            .id(format!("ed-{part}-zone-list-scroll")),
    );
    down(t, blocks)
}

fn build_zone_context_menu(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    grp: usize,
    ctx_state_key: &str,
    zones: &[&EditorZone],
    out: &mut Vec<Action>,
) -> Option<El> {
    let (mut menu_open, menu_zone, menu_pos) = {
        let ctx = ui.local::<ZoneListMenuState>(ctx_state_key);
        (ctx.open, ctx.zone, ctx.pos)
    };
    let items: Vec<MenuItem<ZoneListCtxAction>> = if menu_open {
        if let Some(z) = zones.iter().copied().find(|z| z.index == menu_zone) {
            let mut items: Vec<MenuItem<ZoneListCtxAction>> = vec![menu_heading(format!(
                "Zone {}: {}",
                z.index + 1,
                z.sample_name
            ))];
            if let Some(path) = existing_sample_path(&z.sample_name) {
                items.push(menu_item(
                    "Open Sample Location",
                    ZoneListCtxAction::RevealSample(path),
                ));
            }
            items.push(
                menu_item(
                    "Purge Sample",
                    ZoneListCtxAction::TogglePurge(z.index, !z.purged),
                )
                .toggle(z.purged),
            );
            items.push(menu_separator());
            items.push(menu_item(
                "Remove Zone",
                ZoneListCtxAction::RemoveZone(z.index),
            ));
            items
        } else {
            menu_open = false;
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let menu_id = format!("ed-{part}-zone-ctx-menu");
    let menu_tokens = menu(t);
    let (el, picked) = context_menu(ui, &menu_tokens, &menu_id, menu_pos, &mut menu_open, items);
    let el = ui::frame_menu(t, el);
    if let Some(act) = picked {
        match act {
            ZoneListCtxAction::RevealSample(path) => out.push(Action::RevealPath(path)),
            ZoneListCtxAction::TogglePurge(zone, purged) => {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetZonePurged {
                        group: grp,
                        zone,
                        purged,
                    },
                );
            }
            ZoneListCtxAction::RemoveZone(zone) => {
                emit_edit(out, part, 0, EditOp::RemoveZone { group: grp, zone });
            }
        }
    }
    ui.local::<ZoneListMenuState>(ctx_state_key).open = menu_open;
    menu_open.then_some(el)
}

fn short_sample_name(raw: &str, zone_index: usize) -> String {
    if raw.is_empty() {
        return format!("Zone {}", zone_index + 1);
    }
    let tail = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let after_container = tail.rsplit("::").next().unwrap_or(tail);
    after_container.to_owned()
}

fn format_zoom(z: f32) -> String {
    if z >= 10.0 {
        format!("{z:.0}")
    } else {
        format!("{z:.1}")
    }
}

fn automap_modal(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    grp: usize,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let draft_r = entry(
        ui,
        t,
        &format!("ed-{part}-automap-draft"),
        "Sample path",
        &mut state.automap_draft,
    );
    let add_r = press(
        ui,
        t,
        format!("ed-{part}-automap-add"),
        None,
        "+ Path",
        PressTone::Quiet,
    );
    if (add_r.changed || draft_r.submitted) && !state.automap_draft.trim().is_empty() {
        state
            .automap_paths
            .push(state.automap_draft.trim().to_owned());
        state.automap_draft.clear();
    }

    let count = state.automap_paths.len();
    let mut preview_rows: Vec<El> = Vec::with_capacity(count);
    for (idx, path) in state.automap_paths.iter().enumerate() {
        let (lo, hi, root) = preview_automap_span(path, idx, count);
        preview_rows.push(
            strip_nowrap(
                t,
                [
                    text(t, path, TextSize::Caption, TextTone::Primary)
                        .shrink(1.0)
                        .min_w(0),
                    spacer(),
                    num(t, note_name(root), "G#2"),
                    num(t, format!("{}–{}", note_name(lo), note_name(hi)), "G#2–G#2"),
                ],
            )
            .align(Align::Center)
            .pad((SPACE, 0.0))
            .h(CONTROL),
        );
    }

    let apply_r = press(
        ui,
        t,
        format!("ed-{part}-automap-apply"),
        None,
        &format!("Map {count}"),
        PressTone::Primary,
    );
    if apply_r.changed && !state.automap_paths.is_empty() {
        emit_edit(
            out,
            part,
            0,
            EditOp::AutoMapZones {
                group: grp,
                paths: state.automap_paths.clone(),
            },
        );
        state.automap_open = false;
    }

    let cancel_r = press(
        ui,
        t,
        format!("ed-{part}-automap-cancel"),
        None,
        "Cancel",
        PressTone::Quiet,
    );
    if cancel_r.changed || ui.keys().iter().any(|k| k.key == Key::Escape) {
        state.automap_open = false;
    }

    let mut rows = vec![
        ui::head(
            t,
            Plane::Shell,
            text(t, "Auto-Map Zones", TextSize::Body, TextTone::Primary),
            strip_nowrap(t, [cancel_r.el, apply_r.el]).align(Align::Center),
        ),
        across(t, [draft_r.el.flex(1.0).min_w(0), add_r.el]),
    ];
    if !preview_rows.is_empty() {
        rows.push(
            region(t, Plane::Well, down(t, preview_rows))
                .max_h(CONTROL * 10.0)
                .scroll_y(),
        );
    }
    framed(t, region(t, Plane::Modal, down(t, rows)))
        .w(clamp_len(CONTROL * 16.0, 62.0, CONTROL * 28.0))
        .id(format!("ed-{part}-automap-pane"))
}

fn preview_automap_span(path: &str, idx: usize, total: usize) -> (u8, u8, u8) {
    if let Some(root) = parse_note_hint(path) {
        return (
            root.saturating_sub(2),
            root.saturating_add(2).min(127),
            root,
        );
    }
    let span = 72u32 / (total.max(1) as u32);
    let lo = (36 + (idx as u32) * span).min(127) as u8;
    let hi = (u32::from(lo) + span.saturating_sub(1)).min(127) as u8;
    (lo, hi, lo.midpoint(hi))
}

fn parse_note_hint(path: &str) -> Option<u8> {
    let upper = path.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    for i in 0..bytes.len() {
        let base = match bytes.get(i).copied() {
            Some(b'C') => 0i32,
            Some(b'D') => 2,
            Some(b'E') => 4,
            Some(b'F') => 5,
            Some(b'G') => 7,
            Some(b'A') => 9,
            Some(b'B') => 11,
            _ => continue,
        };
        let mut cursor = i + 1;
        let sharp = if bytes.get(cursor).copied() == Some(b'#') {
            cursor += 1;
            1
        } else {
            0
        };
        if let Some(&oct_b) = bytes.get(cursor)
            && oct_b.is_ascii_digit()
        {
            let oct = i32::from(oct_b - b'0');
            let midi = (oct + 1) * 12 + base + sharp;
            if (0..=127).contains(&midi) {
                return u8::try_from(midi).ok();
            }
        }
    }
    None
}

/// Snaps `frame` to the nearest local amplitude minimum / zero-crossing in `peaks`.
fn snap_to_zero_crossing(peaks: &[f32], frame: u32, total_frames: u32) -> u32 {
    if peaks.len() < 3 || total_frames == 0 {
        return frame;
    }
    let norm = (f64::from(frame) / f64::from(total_frames)).clamp(0.0, 1.0);
    let center = ((norm * (peaks.len() - 1) as f64).round() as usize).min(peaks.len() - 1);
    let lo = center.saturating_sub(6);
    let hi = (center + 6).min(peaks.len() - 1);
    let mut best_idx = center;
    let mut best_abs = peaks.get(center).copied().unwrap_or(1.0).abs();
    for idx in lo..=hi {
        let cur = peaks.get(idx).copied().unwrap_or(1.0);
        if cur.abs() < best_abs {
            best_abs = cur.abs();
            best_idx = idx;
        }
        if let Some(&prev) = idx.checked_sub(1).and_then(|p| peaks.get(p))
            && (prev <= 0.0 && cur >= 0.0 || prev >= 0.0 && cur <= 0.0)
        {
            best_idx = idx;
            break;
        }
    }
    ((best_idx as f64 / (peaks.len() - 1) as f64) * f64::from(total_frames)).round() as u32
}

/// What the main pane leaves under the toolbar and its seam.
fn stage_height(ui: &Ui, part: usize) -> f32 {
    ui.rect(format!("ed-{part}-main-scroll"))
        .map_or(CONTROL * 22.0, |r| r.h)
        - CONTROL
        - HAIR
}

#[cfg(test)]
mod tests {
    use kontra_design::Look;
    use kontra_protocol::edit::EditorGroup;
    use morf_kit::testing::{Bench, pixel};

    use super::*;

    fn close(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
    }

    #[test]
    fn mapping_grid_and_waveform_both_render_on_exact_recessed_well_plane() {
        let t = Look::GRAPHITE.kit();
        let snap = EditorSnapshot {
            groups: vec![EditorGroup {
                index: 0,
                name: "Strings".into(),
                ..EditorGroup::default()
            }],
            zones: vec![EditorZone {
                index: 0,
                group: 0,
                sample_name: "Violin_C4.wav".into(),
                key_lo: 48,
                key_hi: 72,
                root: 60,
                vel_lo: 1,
                vel_hi: 127,
                start: 0,
                end: 48_000,
                loop_start: 4_000,
                loop_end: 40_000,
                loop_mode: LoopMode::Forward,
                peaks: Arc::from([0.1, 0.4, -0.3, 0.2, -0.1, 0.05]),
                ..EditorZone::default()
            }],
            ..EditorSnapshot::default()
        };
        let mut sel = EditorSelection {
            scope: EditScope::Zone {
                part: 0,
                group: 0,
                zone: 0,
            },
            ..EditorSelection::default()
        };
        let mut state = WorkbenchUiState::default();
        let mut out = Vec::new();
        for size in [(1280.0, 820.0), (1000.0, 700.0)] {
            let mut bench = Bench::new(size);
            Look::GRAPHITE.sync(&mut bench.ui);
            let mut build = |ui: &mut Ui| {
                view(ui, &t, &snap, 0, &mut sel, &mut state, &mut out)
                    .w(size.0)
                    .h(size.1)
            };
            bench.frame(Input::default(), &mut build);
            bench.frame(Input::default(), &mut build);
            let px = bench.render(1.0);
            let well = Plane::Well.color(&t).to_srgb_rgba8();
            let sidebar = Plane::Sidebar.color(&t).to_srgb_rgba8();
            let control = Plane::Control.color(&t).to_srgb_rgba8();
            let grid_r = bench.rect("ed-0-map-grid");
            let wave_r = bench.rect("ed-0-wave-plot-0");
            let list_r = bench.rect("ed-0-zone-list-scroll");
            // Unoccupied right corner of the mapping grid (key 83, past key_hi=72), waveform corner,
            // selected zone row, and inspector sidebar ground below the list.
            let grid_bg = pixel(&px, grid_r.x + grid_r.w - 4.0, grid_r.y + 4.0);
            let wave_bg = pixel(&px, wave_r.x + wave_r.w - 3.0, wave_r.y + wave_r.h - 3.0);
            let sel_row_bg = pixel(&px, list_r.x + 2.0, list_r.y + list_r.h * 0.5);
            let side_bg = pixel(&px, list_r.x + 2.0, list_r.y + list_r.h + 4.0);
            assert!(
                close(grid_bg, well),
                "mapping grid bg {grid_bg:?} != Well {well:?} at {size:?}"
            );
            assert!(
                close(wave_bg, well),
                "waveform plot bg {wave_bg:?} != Well {well:?} at {size:?}"
            );
            assert!(
                close(sel_row_bg, control),
                "selected zone row {sel_row_bg:?} != Control {control:?} at {size:?}"
            );
            assert!(
                close(side_bg, sidebar),
                "inspector bg {side_bg:?} != Sidebar {sidebar:?} at {size:?}"
            );
        }
    }

    #[test]
    fn envelope_keeps_every_transient_and_stays_inside_the_view() {
        let mut peaks = vec![0.1_f32; ENVELOPE_POINTS * 5];
        let spike = peaks.len() / 3;
        peaks[spike] = -0.9;
        let (mid, reach) = (0.6, 0.3);
        let env = envelope(&peaks, [0.0, 1.0], mid, reach);
        assert!(env.len() <= ENVELOPE_POINTS + 1);
        let top = env.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        assert!(
            (top - (mid - 0.9 * reach)).abs() < 1e-5,
            "spike lost: {top}"
        );
        for window in [[0.0, 1.0], [0.3, 0.35], [0.98, 1.0]] {
            let env = envelope(&peaks, window, mid, reach);
            assert!(env.iter().all(|p| (0.0..=1.0).contains(&p.0)));
            assert!(env.windows(2).all(|w| w[0].0 <= w[1].0));
        }
        assert!(envelope(&[], [0.0, 1.0], mid, reach).is_empty());
    }

    #[test]
    fn octave_span_includes_nearby_keyswitches_in_fit_and_excludes_in_tight() {
        let z1 = EditorZone {
            key_lo: 55,
            key_hi: 84,
            ..EditorZone::default()
        };
        let z2 = EditorZone {
            key_lo: 72,
            key_hi: 96,
            ..EditorZone::default()
        };
        let snap = EditorSnapshot {
            groups: vec![EditorGroup {
                index: 0,
                name: "1st Violins Sus".into(),
                start_rule_summary: "KS C1 (Sustained)".into(),
                ..EditorGroup::default()
            }],
            ..EditorSnapshot::default()
        };
        let ks = extract_keyswitches(&snap, 0);
        assert_eq!(ks.len(), 1);
        assert_eq!(ks[0].note, 24);
        assert!(ks[0].is_active_group);

        // Mode 0 (Fit): expands down to C0/C1 octave (24) to show keyswitch on aligned piano.
        assert_eq!(compute_octave_span(&[&z1, &z2], &ks, 0), (24, 107));
        // Mode 1 (Tight): snaps purely to mapped zones (55..=96 -> 48..=107).
        assert_eq!(compute_octave_span(&[&z1, &z2], &ks, 1), (48, 107));
        // Mode 2 (Full): full MIDI range.
        assert_eq!(compute_octave_span(&[&z1, &z2], &ks, 2), (0, 127));
    }

    #[test]
    fn short_sample_name_strips_paths_and_virtual_containers() {
        assert_eq!(
            short_sample_name("/data/Libs/Dolce.nkx::Dolce_Vln1_C4.ncw", 0),
            "Dolce_Vln1_C4.ncw"
        );
        assert_eq!(
            short_sample_name(r"C:\Samples\Piano_C3.wav", 1),
            "Piano_C3.wav"
        );
        assert_eq!(short_sample_name("", 2), "Zone 3");
    }

    #[test]
    fn zero_crossing_snap_picks_sign_flip_over_peak() {
        let peaks = [0.8, 0.5, 0.2, -0.05, -0.6, -0.9, -0.4];
        let snapped = snap_to_zero_crossing(&peaks, 100, 600);
        // Index 3 is the sign flip (0.2 -> -0.05), at frame 300.
        assert_eq!(snapped, 300);
    }

    #[test]
    fn a_note_reads_back_from_its_name_or_number() {
        for n in 0..=127u8 {
            assert_eq!(parse_typed_note(&note_name(n)), Some(f64::from(n)));
            assert_eq!(parse_typed_note(&n.to_string()), Some(f64::from(n)));
        }
        assert_eq!(parse_typed_note("H9"), None);
    }
}
