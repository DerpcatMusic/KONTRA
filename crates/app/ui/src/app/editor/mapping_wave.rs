//! KODA-Style Full-Height Mapping Grid, DAW Multi-Lane Waveform/Loop Editor & Right Zone Inspector.
//!
//! 2-pane studio layout (`Center Visual Canvas [grow] | Right Zone & Loop Inspector`):
//! - Top compact toolbar: `MAPPING | LANE EDIT` segmented switch, Zoom/Expand, Zero-Cross Snap,
//!   `+ Zone`, and primary `Auto-Map` live-preview modal.
//! - `MAPPING` view: full-height 2D Key×Velocity grid (`kontra_design::mapping_grid_ranged` +
//!   velocity `axis` + pitch `ruler` + velocity/keyswitch/root overlays + click/drag editing +
//!   inbound OS file drop), 1:1 octave-aligned piano strip (`kontra_design::keyboard`) highlighting
//!   playable zones and warm amber/red Keyswitch notes, plus a pinned selected-zone waveform/loop
//!   strip (`signal_plot` + `PanZoom` + translucent amber loop/crossfade overlay + slice markers).
//! - `LANE EDIT` view: DAW-style stacked collapsible per-zone waveform & loop lanes sharing
//!   synchronized `PanZoom` navigation, amber loop/crossfade overlays, slice markers, inline mini
//!   mix controls, and aligned bottom octave piano strip.
//! - Right Inspector panel: compact KODA-style `drag_value` Zone Properties (`Vol`, `Pan`, `Tune`,
//!   `Root`, `Key Lo–Hi`, `Vel Lo–Hi`, collapsible `Zone Fade`), `Loop & Sample` (`Loop Mode`,
//!   `Start/End`, `Loop Start/End/Xfade`, `Zero-Cross`, `Slice At`), and scrollable `Zones` list
//!   with zero `.take` truncation and right-click **"Open Sample Location"** (`Action::RevealPath`).

use std::collections::HashSet;
use std::sync::Arc;

use kontra_design::{Keys, ScalarVal as EditorVal, ZoneBox, keyboard, mapping_grid_ranged};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorSelection, EditorSnapshot, EditorZone, LoopMode,
};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::AxisScale;
use morf_kit::behavior::{Cx, PanZoom, Span as PanSpan, View as PanView};
use morf_kit::container::{bar, card, cells, group, inspector, strip, strip_nowrap, well};
use morf_kit::{Face, Role, Skin, Tokens, Tone, Type, activated, dot, label};
use morf_kit_controls::{ToggleStyle, drag_value, segmented};
use morf_kit_data::signal_plot::{Plot, PlotSignal, PlotView, signal_plot};
use morf_kit_data::{axis, guide_line, nodes, ruler, shade, splitter, tiles};
use morf_kit_entry::{EntryOpts, entry};
use morf_kit_overlay::{MenuItem, context_menu, heading, item, separator};

use super::super::Action;
use super::tree::existing_sample_path;
use super::widgets::{
    WorkbenchUiState, drag_tx_id, emit_edit, format_pan, kit_btn_danger, kit_btn_ghost,
    kit_btn_primary, kit_btn_soft, kit_toggle, plot_style, selected_group,
};
use crate::keyboard::note_name;

const MODE_LABELS: [&str; 2] = ["MAPPING", "LANE EDIT"];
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

struct MappingWaveLocal {
    mode: ViewMode,
    inspector_split: f32,
    map_zoom_mode: usize,
    drag_accum_x: f32,
    drag_accum_y: f32,
    collapsed_lanes: HashSet<usize>,
    piano_playing: Option<u8>,
    show_xfade: bool,
}

impl Default for MappingWaveLocal {
    fn default() -> Self {
        Self {
            mode: ViewMode::Mapping,
            inspector_split: 0.65,
            map_zoom_mode: 0,
            drag_accum_x: 0.0,
            drag_accum_y: 0.0,
            collapsed_lanes: HashSet::new(),
            piano_playing: None,
            show_xfade: false,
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
    let grp = selected_group(selection);
    let group_name = snap
        .groups
        .iter()
        .find(|g| g.index == grp)
        .map_or("Group 1", |g| g.name.as_str());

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

    // --- 1. Top Compact Mode & Action Toolbar ---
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

    let grp_badge = label(
        t,
        format!("G{}: {group_name} · {}z", grp + 1, group_zones.len()),
    )
    .ty(Type::Caption)
    .face(Face::Mono)
    .tone(Tone::Dim)
    .el()
    .lines(1)
    .shrink(0);

    let path_entry_id = format!("ed-{part}-zone-add-path");
    let (add_zone_el, add_zone_hit) = kit_btn_soft(ui, t, format!("ed-{part}-zone-add"), "+ Zone");
    if add_zone_hit {
        try_add_zone(ui, &path_entry_id, part, grp, group_zones.len(), state, out);
    }

    let (automap_el, automap_hit) =
        kit_btn_primary(ui, t, format!("ed-{part}-automap"), "Auto-Map");
    if automap_hit {
        state.automap_open = !state.automap_open;
        if state.automap_open && state.automap_paths.is_empty() {
            state.automap_paths = group_zones
                .iter()
                .filter(|z| !z.sample_name.is_empty())
                .map(|z| z.sample_name.clone())
                .collect();
        }
    }

    let (snap_el, snap_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-mw-snap"),
        "Snap",
        state.wave_zero_cross_snap,
        ToggleStyle::latch(Tone::Accent),
    );
    if snap_hit {
        state.wave_zero_cross_snap = !state.wave_zero_cross_snap;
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
            let (z_el, z_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-mw-zoom"), &zoom_lbl);
            if z_hit {
                local.map_zoom_mode = (local.map_zoom_mode + 1) % ZOOM_MODES.len();
            }
            z_el
        }
        ViewMode::LaneEdit => {
            let all_collapsed = !group_zones.is_empty()
                && group_zones
                    .iter()
                    .all(|z| local.collapsed_lanes.contains(&z.index));
            let lbl = if all_collapsed {
                "Expand Lanes"
            } else {
                "Collapse Lanes"
            };
            let (c_el, c_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-mw-lanes-toggle"), lbl);
            if c_hit {
                if all_collapsed {
                    local.collapsed_lanes.clear();
                } else {
                    for z in &group_zones {
                        local.collapsed_lanes.insert(z.index);
                    }
                }
            }
            c_el
        }
    };

    let toolbar = bar(
        t,
        [mode_seg, grp_badge],
        [mode_aux_el, snap_el, add_zone_el, automap_el],
    );

    // --- 2. Optional Live-Preview Auto-Map Modal ---
    let automap_el_opt = state
        .automap_open
        .then(|| automap_modal(ui, t, part, grp, state, out));

    // --- 3. 2-Pane KODA Split Body: Center Visual Canvas [grow] | Right Zone & Loop Inspector ---
    let split_body_id = format!("ed-{part}-mw-split-body");
    let body_w = ui.rect(&split_body_id).map_or(880.0, |r| r.w.max(360.0));
    let (_, split_handle) = splitter(
        ui,
        t,
        &format!("ed-{part}-mw-split"),
        &mut local.inspector_split,
        body_w,
        0.24,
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
            selection,
            state,
            &mut local,
            out,
        ),
        ViewMode::LaneEdit => build_lane_edit_stage(
            ui,
            t,
            part,
            part_u8,
            grp,
            group_name,
            &group_zones,
            selected_zone,
            (view_lo, view_hi),
            &keyswitches,
            &ctx_state_key,
            selection,
            state,
            &mut local,
            out,
        ),
    };

    let right_inspector = build_right_inspector(
        ui,
        t,
        part,
        part_u8,
        grp,
        &path_entry_id,
        &ctx_state_key,
        &group_zones,
        selected_zone,
        selection,
        state,
        &mut local,
        out,
    );

    // Shared right-click context menu for Zone List & Lane Edit headers ("Open Sample Location").
    let zone_menu_el = build_zone_context_menu(ui, t, part, grp, &ctx_state_key, &group_zones, out);

    let center_pane = center_view.grow(1.0).min_w(0);
    let right_pane = right_inspector
        .w(Len::Pct(
            ((1.0 - local.inspector_split) * 100.0).clamp(24.0, 44.0),
        ))
        .min_w(t.size.control * 10.5)
        .shrink(0);

    let split_body = row![center_pane, split_handle, right_pane]
        .align(Align::Stretch)
        .id(&split_body_id);

    // Persist local workbench state back into `ui.local`.
    *ui.local::<MappingWaveLocal>(local_id) = local;

    let mut page_items: Vec<El> = vec![toolbar];
    if let Some(modal) = automap_el_opt {
        page_items.push(modal);
    }
    page_items.push(split_body);

    match zone_menu_el {
        Some(menu_el) => stack![group(t, page_items), menu_el],
        None => group(t, page_items),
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
        state.add_zone_hint =
            Some("Enter an audio file path (.wav/.flac/.aiff) or drop files onto the grid.".into());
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
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    local: &mut MappingWaveLocal,
    out: &mut Vec<Action>,
) -> El {
    let selected_idx = selected_zone.map(|z| z.index);
    let key_span = f32::from(view_hi.saturating_sub(view_lo) + 1).max(1.0);
    let grid_h = t.size.control * 10.5;
    let piano_h = t.size.control * 2.1;

    // 1. Interactive 2D Key × Velocity Grid (`kontra_design::mapping_grid_ranged`)
    let zone_boxes: Vec<(ZoneBox, Color)> = zones
        .iter()
        .map(|z| {
            let tint = if Some(z.index) == selected_idx {
                t.tone(Tone::Warning)
            } else if z.purged {
                t.tone(Tone::Dim)
            } else {
                t.tone(Tone::Warning)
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
        selection.scope = EditScope::Zone {
            part: part_u8,
            group: grp,
            zone: hit,
        };
    }

    // Live drag-to-reposition selected zone directly on the Mapping Grid.
    if ui.active(grid_id) {
        let delta = ui.drag_delta_px(grid_id);
        if (delta.x != 0.0 || delta.y != 0.0)
            && let (Some(z), Some(rect)) = (selected_zone, ui.rect(grid_id))
            && rect.w > 1.0
            && rect.h > 1.0
        {
            local.drag_accum_x += delta.x;
            local.drag_accum_y += delta.y;
            let px_per_key = rect.w / key_span;
            let px_per_vel = rect.h / 127.0;

            if px_per_key > 0.5 && local.drag_accum_x.abs() >= px_per_key {
                let step = (local.drag_accum_x / px_per_key).trunc() as i16;
                local.drag_accum_x -= f32::from(step) * px_per_key;
                let span_k = z.key_hi.saturating_sub(z.key_lo);
                let next_lo = (i16::from(z.key_lo) + step)
                    .clamp(0, i16::from(127u8.saturating_sub(span_k)))
                    as u8;
                let next_hi = next_lo.saturating_add(span_k).min(127);
                let next_root = (i16::from(z.root) + step).clamp(0, 127) as u8;
                if next_lo != z.key_lo || next_hi != z.key_hi {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 10, grp, z.index),
                        EditOp::SetZoneKeyRange {
                            group: grp,
                            zone: z.index,
                            lo: next_lo,
                            hi: next_hi,
                            root: next_root,
                        },
                    );
                }
            }

            if px_per_vel > 0.25 && local.drag_accum_y.abs() >= px_per_vel * 2.0 {
                let step = -(local.drag_accum_y / px_per_vel).trunc() as i16;
                local.drag_accum_y += f32::from(step) * px_per_vel;
                let span_v = z.vel_hi.saturating_sub(z.vel_lo);
                let next_lo = (i16::from(z.vel_lo) + step)
                    .clamp(1, i16::from(127u8.saturating_sub(span_v)))
                    as u8;
                let next_hi = next_lo.saturating_add(span_v).min(127);
                if next_lo != z.vel_lo || next_hi != z.vel_hi {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 11, grp, z.index),
                        EditOp::SetZoneVelRange {
                            group: grp,
                            zone: z.index,
                            lo: next_lo,
                            hi: next_hi,
                        },
                    );
                }
            }
        }
    } else {
        local.drag_accum_x = 0.0;
        local.drag_accum_y = 0.0;
    }

    // Horizontal velocity gridlines (v=96, 64, 32) + keyswitch strip + selected root-note dot.
    let mut grid_layers: Vec<El> = vec![base_grid];
    let hair_c = t.tone(Tone::Hairline);
    for vel in [96u8, 64, 32] {
        let y = 1.0 - f32::from(vel) / 127.0;
        grid_layers.push(guide_line(
            Arc::from([(0.0, y), (1.0, y)]),
            hair_c,
            t.stroke.hairline,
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
        grid_layers.push(tiles(t, Arc::from(ks_tiles), Tone::Danger).pass_through());
    }

    // Root-note dot on the selected zone (matching KODA's unobstructed mapping canvas).
    if let Some(z) = selected_zone
        && z.root >= view_lo
        && z.root <= view_hi
    {
        let rx = (f32::from(z.root - view_lo) + 0.5) / key_span;
        let ry = (1.0 - f32::from(z.vel_lo).max(4.0) / 127.0).clamp(0.06, 0.94);
        grid_layers.push(nodes(t, vec![(rx, ry)], Tone::Ink, Some(0)));
    }

    let grid_stack = stack(grid_layers).h(grid_h);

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
        &mut local.piano_playing,
        piano_h,
    );

    // Left Velocity Axis (`127..1`) precisely aligned to `grid_h` between ruler & piano spacers.
    let vel_ticks: Vec<(f32, String)> = [127u8, 96, 64, 32, 1]
        .into_iter()
        .map(|v| (1.0 - f32::from(v) / 127.0, v.to_string()))
        .collect();
    let vel_col = col![
        spacer().h(t.size.line),
        axis(t, vel_ticks, true).h(grid_h),
        spacer().h(piano_h),
    ]
    .align(Align::End)
    .shrink(0);

    let aligned_map_col = col![key_ruler, grid_stack, piano_el]
        .align(Align::Stretch)
        .grow(1.0)
        .min_w(0);

    let map_panel = well(t, [row![vel_col, aligned_map_col].align(Align::Start)]);

    // 4. Pinned Selected-Zone Waveform & Loop Strip directly underneath (zero scrolling needed!).
    let wave_strip = if let Some(zone) = selected_zone {
        build_pinned_waveform_strip(ui, t, part, grp, zone, state, local, out)
    } else {
        well(
            t,
            [label(
                t,
                "Drop audio files onto the Key×Velocity grid or click + Zone to author sample zones.",
            )
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el()],
        )
    };

    group(t, [map_panel, wave_strip])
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
    piano_playing: &mut Option<u8>,
    height: f32,
) -> El {
    let mut spans: Vec<(Vec<(u8, u8)>, Color)> = Vec::new();
    if let Some(z) = selected_zone {
        spans.push((vec![(z.key_lo, z.key_hi)], t.tone(Tone::Warning)));
    }
    let all_ranges: Vec<(u8, u8)> = zones.iter().map(|z| (z.key_lo, z.key_hi)).collect();
    if !all_ranges.is_empty() {
        spans.push((all_ranges, t.tone(Tone::Accent)));
    }

    let switches: Vec<(u8, Color)> = keyswitches
        .iter()
        .map(|ks| {
            let col = if ks.is_active_group {
                t.tone(Tone::Danger)
            } else {
                t.tone(Tone::Warning)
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
    if let Some(n) = *piano_playing {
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

    let resp = keyboard(ui, id, &keys, piano_playing, height);
    for (note, down) in resp.changed {
        if down && let Some(hit) = zones.iter().find(|z| note >= z.key_lo && note <= z.key_hi) {
            selection.scope = EditScope::Zone {
                part: part_u8,
                group: grp,
                zone: hit.index,
            };
        }
    }
    resp.el
}

#[allow(clippy::too_many_arguments)]
fn build_pinned_waveform_strip(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    grp: usize,
    zone: &EditorZone,
    state: &mut WorkbenchUiState,
    local: &mut MappingWaveLocal,
    out: &mut Vec<Action>,
) -> El {
    let frames = zone.end.max(zone.loop_end).max(1);
    let plot_id = format!("ed-{part}-wave-plot-{}", zone.index);
    let pan_zoom = PanZoom::timeline(PanSpan::UNIT).min_span(0.02);
    let _ = Cx::new(ui).run(plot_id.as_str(), &pan_zoom, &mut state.wave_view);

    let view_lo = state.wave_view.x.lo.clamp(0.0, 1.0) as f32;
    let view_hi = state.wave_view.x.hi.clamp(f64::from(view_lo) + 1e-4, 1.0) as f32;
    let zoom_factor = (1.0 / (view_hi - view_lo).max(0.02)).max(1.0);

    let (fit_el, fit_hit) =
        kit_btn_ghost(ui, t, format!("ed-{part}-wave-fit-{}", zone.index), "Fit");
    if fit_hit {
        state.wave_view = PanView::default();
    }

    let (slice_btns, slice_chips) =
        build_slice_controls(ui, t, part, grp, zone, frames, state, out);

    let (lane_btn, lane_hit) =
        kit_btn_ghost(ui, t, format!("ed-{part}-wave-open-lanes"), "Lane Edit");
    if lane_hit {
        local.mode = ViewMode::LaneEdit;
    }

    let short = short_sample_name(&zone.sample_name, zone.index);
    let loop_summary = if zone.loop_end > zone.loop_start {
        format!(
            "Loop {}–{} · {}×",
            zone.loop_start,
            zone.loop_end,
            format_zoom(zoom_factor)
        )
    } else {
        format!("{frames} fr · {}×", format_zoom(zoom_factor))
    };

    let mut end_controls = Vec::new();
    if zoom_factor > 1.02 {
        end_controls.push(fit_el);
    }
    end_controls.extend(slice_btns);
    end_controls.push(lane_btn);

    let header = bar(
        t,
        [
            dot(t, Tone::Warning),
            label(t, short)
                .ty(Type::Caption)
                .tone(Tone::Ink)
                .el()
                .lines(1),
            label(t, loop_summary)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .lines(1)
                .shrink(0),
        ],
        end_controls,
    );

    let plot_h = t.size.control * 4.5;
    let plot_el = build_zone_waveform_plot(
        t,
        &plot_id,
        zone,
        [view_lo, view_hi],
        Some(state.wave_slice_norm),
        plot_h,
    );

    let mut items = vec![header, plot_el];
    if !slice_chips.is_empty() {
        items.push(strip(t, slice_chips));
    }
    well(t, items)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn build_lane_edit_stage(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    part_u8: u8,
    grp: usize,
    group_name: &str,
    zones: &[&EditorZone],
    selected_zone: Option<&EditorZone>,
    (view_lo_key, view_hi_key): (u8, u8),
    keyswitches: &[KeyswitchInfo],
    ctx_state_key: &str,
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

    // Synchronized horizontal PanZoom across all zone lanes (anchored on selected lane + any hovered lane).
    let pan_zoom = PanZoom::timeline(PanSpan::UNIT).min_span(0.02);
    for z in zones {
        let lid = format!("ed-{part}-wave-plot-{}", z.index);
        let _ = Cx::new(ui).run(lid.as_str(), &pan_zoom, &mut state.wave_view);
    }

    let view_lo = state.wave_view.x.lo.clamp(0.0, 1.0) as f32;
    let view_hi = state.wave_view.x.hi.clamp(f64::from(view_lo) + 1e-4, 1.0) as f32;
    let zoom_factor = (1.0 / (view_hi - view_lo).max(0.02)).max(1.0);

    let fit_zone_id = selected_idx.unwrap_or(0);
    let (fit_el, fit_hit) =
        kit_btn_ghost(ui, t, format!("ed-{part}-wave-fit-{fit_zone_id}"), "Fit");
    if fit_hit {
        state.wave_view = PanView::default();
    }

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

    let mut hdr_end = vec![
        label(
            t,
            format!(
                "{} / {} ZONES · {}×",
                zones.len(),
                zones.len(),
                format_zoom(zoom_factor)
            ),
        )
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .shrink(0),
    ];
    if zoom_factor > 1.02 {
        hdr_end.push(fit_el);
    }

    let group_header = bar(
        t,
        [
            dot(t, Tone::Warning),
            label(t, format!("GROUP · {group_name}"))
                .ty(Type::Label)
                .tone(Tone::Ink)
                .el()
                .lines(1),
        ],
        hdr_end,
    );

    // Stacked Collapsible Per-Zone DAW Waveform Lanes.
    let mut lane_rows: Vec<El> = Vec::with_capacity(zones.len());
    for z in zones {
        let is_sel = selected_idx == Some(z.index);
        let collapsed = local.collapsed_lanes.contains(&z.index);
        let lane_hdr_id = format!("ed-{part}-lane-hdr-{}", z.index);

        if activated(ui, &lane_hdr_id) {
            selection.scope = EditScope::Zone {
                part: part_u8,
                group: grp,
                zone: z.index,
            };
        }
        if ui.clicked_with(&lane_hdr_id, Button::Secondary) {
            selection.scope = EditScope::Zone {
                part: part_u8,
                group: grp,
                zone: z.index,
            };
            let pos = ui
                .last_pointer()
                .map_or(Point::new(0.0, 0.0), |p| Point::new(p.x, p.y));
            let ctx = ui.local::<ZoneListMenuState>(ctx_state_key);
            ctx.open = true;
            ctx.zone = z.index;
            ctx.pos = pos;
        }

        let (fold_el, fold_hit) = kit_btn_ghost(
            ui,
            t,
            format!("ed-{part}-lane-fold-{}", z.index),
            if collapsed { "+" } else { "-" },
        );
        if fold_hit {
            if collapsed {
                local.collapsed_lanes.remove(&z.index);
            } else {
                local.collapsed_lanes.insert(z.index);
            }
        }

        let (purge_el, purge_hit) = kit_toggle(
            ui,
            t,
            format!("ed-{part}-lane-{}-purge", z.index),
            "P",
            z.purged,
            ToggleStyle::neutral(),
        );
        if purge_hit {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetZonePurged {
                    group: grp,
                    zone: z.index,
                    purged: !z.purged,
                },
            );
        }

        let short = short_sample_name(&z.sample_name, z.index);
        let loop_tag = LOOP_MODES
            .get(z.loop_mode.index())
            .copied()
            .unwrap_or("Off");
        let range_pill = format!(
            "{} · {}–{} · v{}–{}",
            note_name(z.root),
            note_name(z.key_lo),
            note_name(z.key_hi),
            z.vel_lo,
            z.vel_hi,
        );

        let lane_lead = strip_nowrap(
            t,
            [
                dot(
                    t,
                    if is_sel {
                        Tone::Warning
                    } else if z.purged {
                        Tone::Dim
                    } else {
                        Tone::Accent
                    },
                ),
                label(t, short)
                    .ty(Type::Caption)
                    .tone(if z.purged { Tone::Dim } else { Tone::Ink })
                    .el()
                    .lines(1)
                    .grow(1.0),
                label(t, range_pill)
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()
                    .shrink(0),
            ],
        )
        .grow(1.0)
        .id(&lane_hdr_id)
        .control(A11y::new(
            format!("Select lane zone {}", z.index + 1),
            "button",
        ));

        let hdr_bar = bar(
            t,
            [fold_el, lane_lead],
            [
                label(t, format!("{loop_tag} · {}sl", z.slices.len()))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(if z.loop_end > z.loop_start {
                        Tone::Warning
                    } else {
                        Tone::Dim
                    })
                    .el()
                    .shrink(0),
                purge_el,
            ],
        );

        let lane_role = if is_sel { Role::Control } else { Role::Group };
        if collapsed {
            lane_rows.push(Skin::new(lane_role).apply(t, hdr_bar));
            continue;
        }

        // Collapsible DAW Lane Body: left mini mix controls + right live `signal_plot` with loop overlay.
        let (vol_el, vol_v, vol_c) = compact_drag(
            ui,
            t,
            format!("ed-{part}-lane-{}-vol", z.index),
            "Vol",
            f64::from(z.volume_db),
            (-60.0, 12.0, 0.0, 0),
            &format!("{:+.1}", z.volume_db),
        );
        let (pan_el, pan_v, pan_c) = compact_drag(
            ui,
            t,
            format!("ed-{part}-lane-{}-pan", z.index),
            "Pan",
            f64::from(z.pan),
            (-1.0, 1.0, 0.0, 0),
            &format_pan(f64::from(z.pan)),
        );
        if vol_c || pan_c {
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

        let track_strip = group(
            t,
            [
                label(t, format!("Z{}", z.index + 1))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(if is_sel { Tone::Warning } else { Tone::Dim })
                    .el(),
                vol_el,
                pan_el,
            ],
        )
        .w(t.size.control * 4.5)
        .shrink(0);

        let plot_id = format!("ed-{part}-wave-plot-{}", z.index);
        let plot_h = t.size.control * 4.0;
        let plot_el = build_zone_waveform_plot(
            t,
            &plot_id,
            z,
            [view_lo, view_hi],
            is_sel.then_some(state.wave_slice_norm),
            plot_h,
        )
        .grow(1.0)
        .min_w(0);

        let lane_body = row![track_strip, plot_el].align(Align::Stretch);
        lane_rows.push(Skin::new(lane_role).apply(t, group(t, [hdr_bar, lane_body])));
    }

    if lane_rows.is_empty() {
        lane_rows.push(
            label(
                t,
                "No zones in this group — drop audio files or click + Zone to add waveform lanes.",
            )
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el(),
        );
    }

    // Active-zone slice action bar right below the DAW lanes.
    let mut stage_items = vec![group_header, time_ruler, well(t, lane_rows)];
    if let Some(z) = selected_zone {
        let frames = z.end.max(z.loop_end).max(1);
        let (slice_btns, slice_chips) =
            build_slice_controls(ui, t, part, grp, z, frames, state, out);
        stage_items.push(bar(
            t,
            [label(t, format!("Slices · Zone {}", z.index + 1))
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el()],
            slice_btns,
        ));
        if !slice_chips.is_empty() {
            stage_items.push(strip(t, slice_chips));
        }
    }

    // Aligned bottom octave piano strip matching `koda-lane-edit.webp`.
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
        &mut local.piano_playing,
        t.size.control * 2.0,
    );
    stage_items.push(well(t, [piano_el]));

    group(t, stage_items)
}

/// Builds a live `signal_plot` with `zone.peaks`, translucent amber Loop Region & Crossfade ramp,
/// Sample Start/End markers, and dashed Slice markers — preserving explicit height in scroll panes.
fn build_zone_waveform_plot(
    t: &Tokens,
    plot_id: &str,
    zone: &EditorZone,
    view_range: [f32; 2],
    head: Option<f32>,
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

    let mut x_ticks = vec![
        (start_norm, format!("S:{}", zone.start)),
        (end_norm, format!("E:{}", zone.end)),
    ];
    if zone.loop_end > zone.loop_start {
        x_ticks.push((loop_s_norm, format!("LS:{}", zone.loop_start)));
        x_ticks.push((loop_e_norm, format!("LE:{}", zone.loop_end)));
    }

    let samples_vec: Arc<Vec<f32>> = Arc::new(if zone.peaks.is_empty() {
        vec![0.0; 16]
    } else {
        zone.peaks.iter().copied().collect()
    });

    let plot = Plot {
        view: PlotView {
            time: [view_lo, view_hi],
            ..PlotView::default()
        },
        points: Vec::new(),
        evaluate: Box::new(|_| 0.5),
        signal: Some(PlotSignal::Wave {
            samples: samples_vec,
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

    // Overlay coordinates below signal_plot's 24 px top ruler (`y ∈ [0.22, 0.94]`).
    let top_y = 0.22_f32;
    let bot_y = 0.94_f32;
    let mut layers = vec![base_plot];

    // 1. Translucent warm amber Loop Region + Crossfade ramp + crisp top bar & edge handles.
    if zone.loop_end > zone.loop_start && !matches!(zone.loop_mode, LoopMode::OneShot) {
        let lx0 = to_screen_x(loop_s_norm).clamp(0.0, 1.0);
        let lx1 = to_screen_x(loop_e_norm).clamp(0.0, 1.0);
        if lx1 > lx0 + 1e-3 {
            let active_loop = matches!(zone.loop_mode, LoopMode::Forward | LoopMode::PingPong);
            let fill_alpha = if active_loop { 0.22 } else { 0.16 };
            let xfade_alpha = if active_loop { 0.30 } else { 0.24 };
            layers.push(shade(
                t,
                Arc::from([(lx0, top_y), (lx1, top_y)]),
                bot_y,
                Tone::Warning,
                fill_alpha,
            ));
            // Top golden handle bar matching KODA's loop region header.
            layers.push(
                tiles(
                    t,
                    Arc::from([[lx0, lx1, top_y, top_y + 0.045]]),
                    Tone::Warning,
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
                        Tone::Warning,
                        xfade_alpha,
                    ));
                    layers.push(guide_line(
                        Arc::from([(xf_start, bot_y), (lx1, top_y)]),
                        t.tone(Tone::Warning),
                        t.stroke.hairline,
                        true,
                    ));
                }
            }
            // Crisp Loop Start & Loop End vertical rails.
            let warn = t.tone(Tone::Warning);
            layers.push(guide_line(
                Arc::from([(lx0, top_y), (lx0, bot_y)]),
                warn,
                t.stroke.regular,
                false,
            ));
            layers.push(guide_line(
                Arc::from([(lx1, top_y), (lx1, bot_y)]),
                warn,
                t.stroke.regular,
                false,
            ));
        }
    }

    // 2. Sample Start / End vertical markers.
    let sx = to_screen_x(start_norm);
    if (0.0..=1.0).contains(&sx) {
        layers.push(guide_line(
            Arc::from([(sx, top_y), (sx, bot_y)]),
            t.tone(Tone::Success),
            t.stroke.regular,
            false,
        ));
    }
    let ex = to_screen_x(end_norm);
    if (0.0..=1.0).contains(&ex) {
        layers.push(guide_line(
            Arc::from([(ex, top_y), (ex, bot_y)]),
            t.tone(Tone::Dim),
            t.stroke.hairline,
            false,
        ));
    }

    // 3. Slice markers (dashed accent lines).
    let accent = t.tone(Tone::Accent);
    for &sl in &zone.slices {
        let sl_norm = time_axis.place(f64::from(sl)) as f32;
        let x = to_screen_x(sl_norm);
        if (0.0..=1.0).contains(&x) {
            layers.push(guide_line(
                Arc::from([(x, top_y), (x, bot_y)]),
                accent,
                t.stroke.hairline,
                true,
            ));
        }
    }

    stack(layers).min_h(plot_h).h(plot_h).shrink(0)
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
    let (add_slice_el, add_slice_hit) = kit_btn_soft(
        ui,
        t,
        format!("ed-{part}-z-{}-slice-add", zone.index),
        "+ Slice",
    );
    let (auto4_el, auto4_hit) = kit_btn_ghost(
        ui,
        t,
        format!("ed-{part}-z-{}-slice-4", zone.index),
        "4 Slices",
    );
    let (auto8_el, auto8_hit) = kit_btn_ghost(
        ui,
        t,
        format!("ed-{part}-z-{}-slice-8", zone.index),
        "8 Slices",
    );
    let (clr_slice_el, clr_slice_hit) = kit_btn_danger(
        ui,
        t,
        format!("ed-{part}-z-{}-slice-clr", zone.index),
        "Clear",
    );

    if add_slice_hit {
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
    if auto4_hit || auto8_hit {
        let count = if auto8_hit { 8u32 } else { 4u32 };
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
    if clr_slice_hit && !zone.slices.is_empty() {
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
        let (chip_el, chip_hit) = kit_btn_ghost(
            ui,
            t,
            format!("ed-{part}-z-{}-sl-{si}", zone.index),
            &format!("#{}: {} ×", si + 1, fr),
        );
        if chip_hit {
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
        slice_chips.push(chip_el);
    }

    (
        vec![add_slice_el, auto4_el, auto8_el, clr_slice_el],
        slice_chips,
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn build_right_inspector(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    part_u8: u8,
    grp: usize,
    path_entry_id: &str,
    ctx_state_key: &str,
    zones: &[&EditorZone],
    selected_zone: Option<&EditorZone>,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    local: &mut MappingWaveLocal,
    out: &mut Vec<Action>,
) -> El {
    let mut blocks: Vec<El> = Vec::new();

    if let Some(zone) = selected_zone {
        let z = zone.index;
        let frames = zone.end.max(zone.loop_end).max(1);
        let frames_f = f64::from(frames);

        // --- A. Zone Header & Reverse Toggle ---
        let (rev_el, rev_hit) = kit_toggle(
            ui,
            t,
            format!("ed-{part}-z-{z}-rev"),
            "Rev",
            zone.reverse,
            ToggleStyle::latch(Tone::Accent),
        );
        let title_name = short_sample_name(&zone.sample_name, z);
        blocks.push(bar(
            t,
            [
                dot(t, Tone::Warning),
                label(t, format!("Z{} · {title_name}", z + 1))
                    .ty(Type::Label)
                    .tone(Tone::Ink)
                    .el()
                    .lines(1)
                    .tip(zone.sample_name.clone()),
            ],
            [rev_el],
        ));

        // --- B. Zone Properties (KODA compact 2-column `drag_value` grid) ---
        let (vol_el, vol_v, vol_c) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-vol"),
            "Vol",
            f64::from(zone.volume_db),
            (-60.0, 12.0, 0.0, 0),
            &format!("{:+.1} dB", zone.volume_db),
        );
        let (pan_el, pan_v, pan_c) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-pan"),
            "Pan",
            f64::from(zone.pan),
            (-1.0, 1.0, 0.0, 0),
            &format_pan(f64::from(zone.pan)),
        );
        let (tune_el, tune_v, tune_c) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-tune"),
            "Tune",
            f64::from(zone.tune_semitones),
            (-24.0, 24.0, 0.0, 0),
            &format!("{:+.1} st", zone.tune_semitones),
        );
        if vol_c || pan_c || tune_c || rev_hit {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 14, grp, z),
                EditOp::SetZoneMix {
                    group: grp,
                    zone: z,
                    volume_db: vol_v as f32,
                    pan: pan_v as f32,
                    tune_semitones: tune_v as f32,
                    reverse: if rev_hit { !zone.reverse } else { zone.reverse },
                },
            );
        }

        let (root_el, root_v, root_c) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-root"),
            "Root",
            f64::from(zone.root),
            (0.0, 127.0, 60.0, 127),
            &note_name(zone.root),
        );
        let (klo_el, klo_v, klo_c) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-klo"),
            "Key Lo",
            f64::from(zone.key_lo),
            (0.0, 127.0, 0.0, 127),
            &note_name(zone.key_lo),
        );
        let (khi_el, khi_v, khi_c) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-khi"),
            "Key Hi",
            f64::from(zone.key_hi),
            (0.0, 127.0, 127.0, 127),
            &note_name(zone.key_hi),
        );
        if klo_c || khi_c || root_c {
            let lo = (klo_v.round() as u8).min(127);
            let hi = (khi_v.round() as u8).max(lo).min(127);
            emit_edit(
                out,
                part,
                drag_tx_id(part, 10, grp, z),
                EditOp::SetZoneKeyRange {
                    group: grp,
                    zone: z,
                    lo,
                    hi,
                    root: (root_v.round() as u8).min(127),
                },
            );
        }

        let (vlo_el, vlo_v, vlo_c) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-vlo"),
            "Vel Lo",
            f64::from(zone.vel_lo),
            (1.0, 127.0, 1.0, 126),
            &format!("{}", zone.vel_lo),
        );
        let (vhi_el, vhi_v, vhi_c) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-vhi"),
            "Vel Hi",
            f64::from(zone.vel_hi),
            (1.0, 127.0, 127.0, 126),
            &format!("{}", zone.vel_hi),
        );
        if vlo_c || vhi_c {
            let lo = (vlo_v.round() as u8).clamp(1, 127);
            let hi = (vhi_v.round() as u8).clamp(lo, 127);
            emit_edit(
                out,
                part,
                drag_tx_id(part, 11, grp, z),
                EditOp::SetZoneVelRange {
                    group: grp,
                    zone: z,
                    lo,
                    hi,
                },
            );
        }

        let (xf_btn, xf_hit) = kit_btn_ghost(
            ui,
            t,
            format!("ed-{part}-z-{z}-xf-toggle"),
            if local.show_xfade {
                "Zone Fade -"
            } else {
                "Zone Fade +"
            },
        );
        if xf_hit {
            local.show_xfade = !local.show_xfade;
        }

        let mut props_rows = vec![
            label(t, "Zone Properties")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
            cells(t, [vol_el, pan_el]),
            cells(t, [tune_el, root_el]),
            cells(t, [klo_el, khi_el]),
            cells(t, [vlo_el, vhi_el]),
            xf_btn,
        ];

        if local.show_xfade {
            let (xf_ki, xf_ko, xf_vi, xf_vo) = zone.crossfade;
            let (ki_el, ki_v, ki_c) = compact_drag(
                ui,
                t,
                format!("ed-{part}-z-{z}-xfki"),
                "K-In",
                f64::from(xf_ki),
                (0.0, 24.0, 0.0, 24),
                &format!("{xf_ki} st"),
            );
            let (ko_el, ko_v, ko_c) = compact_drag(
                ui,
                t,
                format!("ed-{part}-z-{z}-xfko"),
                "K-Out",
                f64::from(xf_ko),
                (0.0, 24.0, 0.0, 24),
                &format!("{xf_ko} st"),
            );
            let (vi_el, vi_v, vi_c) = compact_drag(
                ui,
                t,
                format!("ed-{part}-z-{z}-xfvi"),
                "V-In",
                f64::from(xf_vi),
                (0.0, 64.0, 0.0, 64),
                &format!("{xf_vi}"),
            );
            let (vo_el, vo_v, vo_c) = compact_drag(
                ui,
                t,
                format!("ed-{part}-z-{z}-xfvo"),
                "V-Out",
                f64::from(xf_vo),
                (0.0, 64.0, 0.0, 64),
                &format!("{xf_vo}"),
            );
            if ki_c || ko_c || vi_c || vo_c {
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 15, grp, z),
                    EditOp::SetZoneCrossfade {
                        group: grp,
                        zone: z,
                        key_in: ki_v.round().clamp(0.0, 24.0) as u8,
                        key_out: ko_v.round().clamp(0.0, 24.0) as u8,
                        vel_in: vi_v.round().clamp(0.0, 64.0) as u8,
                        vel_out: vo_v.round().clamp(0.0, 64.0) as u8,
                    },
                );
            }
            props_rows.push(cells(t, [ki_el, ko_el]));
            props_rows.push(cells(t, [vi_el, vo_el]));
        }
        blocks.push(group(t, props_rows));

        // --- C. Loop & Sample Bounds ---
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

        let (start_el, s_val, s_chg) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-start"),
            "Start",
            f64::from(zone.start),
            (0.0, frames_f, 0.0, 0),
            &format!("{}", zone.start),
        );
        let (end_el, e_val, e_chg) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-end"),
            "End",
            f64::from(zone.end),
            (1.0, frames_f.max(1.0), frames_f.max(1.0), 0),
            &format!("{}", zone.end),
        );
        if s_chg || e_chg {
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

        let (ls_el, ls_val, ls_chg) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-lstart"),
            "Loop S",
            f64::from(zone.loop_start),
            (0.0, frames_f, 0.0, 0),
            &format!("{}", zone.loop_start),
        );
        let (le_el, le_val, le_chg) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-lend"),
            "Loop E",
            f64::from(zone.loop_end),
            (0.0, frames_f, 0.0, 0),
            &format!("{}", zone.loop_end),
        );
        let (lx_el, lx_val, lx_chg) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-lxfade"),
            "Xfade",
            f64::from(zone.loop_crossfade),
            (0.0, (frames_f * 0.25).max(16.0), 0.0, 0),
            &format!("{}", zone.loop_crossfade),
        );
        let (zcross_el, zcross_hit) = kit_toggle(
            ui,
            t,
            format!("ed-{part}-z-{z}-zcross"),
            "0-Cross",
            state.wave_zero_cross_snap,
            ToggleStyle::latch(Tone::Accent),
        );
        if zcross_hit {
            state.wave_zero_cross_snap = !state.wave_zero_cross_snap;
        }

        if ls_chg || le_chg || lx_chg || zcross_hit || state.wave_loop_mode != prev_mode {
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

        let (slice_pos_el, sp_val, sp_chg) = compact_drag(
            ui,
            t,
            format!("ed-{part}-z-{z}-slice-pos"),
            "Slice",
            f64::from(state.wave_slice_norm),
            (0.01, 0.99, 0.5, 0),
            &format!("{:.0}%", state.wave_slice_norm * 100.0),
        );
        if sp_chg {
            state.wave_slice_norm = sp_val as f32;
        }

        blocks.push(group(
            t,
            [
                row![
                    label(t, "Loop & Sample")
                        .ty(Type::Caption)
                        .tone(Tone::Dim)
                        .el()
                        .grow(1.0),
                    zcross_el,
                ]
                .align(Align::Center),
                mode_seg,
                cells(t, [start_el, end_el]),
                cells(t, [ls_el, le_el]),
                cells(t, [lx_el, slice_pos_el]),
            ],
        ));
    } else {
        blocks.push(
            label(
                t,
                "Select or add a zone to inspect properties and loop points.",
            )
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el(),
        );
    }

    // --- D. Compact Zone List & Sample Path Input (zero `.take` cap + right-click Reveal) ---
    let path_opts = EntryOpts {
        placeholder: "Sample path for + Zone".to_owned(),
        ..EntryOpts::default()
    };
    let path_entry = entry(ui, t, path_entry_id, &mut state.add_zone_path, &path_opts);
    if path_entry.changed && !state.add_zone_path.trim().is_empty() {
        state.add_zone_hint = None;
    }
    if path_entry.submitted {
        try_add_zone(ui, path_entry_id, part, grp, zones.len(), state, out);
    }

    let selected_idx = selected_zone.map(|z| z.index);
    let mut zone_rows: Vec<El> = Vec::with_capacity(zones.len());
    for z in zones {
        let row_id = format!("ed-{part}-zone-row-{}", z.index);
        if activated(ui, &row_id) {
            selection.scope = EditScope::Zone {
                part: part_u8,
                group: grp,
                zone: z.index,
            };
        }
        if ui.clicked_with(&row_id, Button::Secondary) {
            selection.scope = EditScope::Zone {
                part: part_u8,
                group: grp,
                zone: z.index,
            };
            let pos = ui
                .last_pointer()
                .map_or(Point::new(0.0, 0.0), |p| Point::new(p.x, p.y));
            let ctx = ui.local::<ZoneListMenuState>(ctx_state_key);
            ctx.open = true;
            ctx.zone = z.index;
            ctx.pos = pos;
        }

        let (purge_el, purge_hit) = kit_toggle(
            ui,
            t,
            format!("ed-{part}-zone-{}-purge", z.index),
            "P",
            z.purged,
            ToggleStyle::neutral(),
        );
        if purge_hit {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetZonePurged {
                    group: grp,
                    zone: z.index,
                    purged: !z.purged,
                },
            );
        }

        let (del_el, del_hit) =
            kit_btn_danger(ui, t, format!("ed-{part}-zone-{}-remove", z.index), "×");
        if del_hit {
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
        let is_sel = selected_idx == Some(z.index);
        let role = if is_sel { Role::Control } else { Role::Group };

        let lead = strip_nowrap(
            t,
            [
                label(t, name)
                    .ty(Type::Caption)
                    .tone(if z.purged { Tone::Dim } else { Tone::Ink })
                    .el()
                    .lines(1)
                    .grow(1.0)
                    .tip(z.sample_name.clone()),
                label(
                    t,
                    format!(
                        "{}–{} v{}-{}",
                        note_name(z.key_lo),
                        note_name(z.key_hi),
                        z.vel_lo,
                        z.vel_hi
                    ),
                )
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .shrink(0),
            ],
        )
        .grow(1.0)
        .id(&row_id)
        .control(A11y::new(format!("Select zone {}", z.index + 1), "button"));

        zone_rows.push(Skin::new(role).apply(t, bar(t, [lead], [purge_el, del_el])));
    }

    let list_body = group(t, zone_rows)
        .max_h(t.size.control * 6.5)
        .scroll_y()
        .id(format!("ed-{part}-zone-list-scroll"));

    let mut zone_sec = vec![
        label(
            t,
            format!("Zones ({}) · right-click to reveal", zones.len()),
        )
        .ty(Type::Caption)
        .tone(Tone::Dim)
        .el(),
        path_entry.el,
    ];
    if let Some(hint) = &state.add_zone_hint {
        zone_sec.push(
            label(t, hint)
                .ty(Type::Caption)
                .tone(Tone::Warning)
                .el()
                .id(format!("ed-{part}-zone-add-hint")),
        );
    }
    zone_sec.push(list_body);
    blocks.push(group(t, zone_sec));

    inspector(t, [group(t, blocks)])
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
            let mut items: Vec<MenuItem<ZoneListCtxAction>> =
                vec![heading(format!("Zone {}: {}", z.index + 1, z.sample_name))];
            if let Some(path) = existing_sample_path(&z.sample_name) {
                items.push(item(
                    "Open Sample Location",
                    ZoneListCtxAction::RevealSample(path),
                ));
            }
            items.push(
                item(
                    "Purge Sample",
                    ZoneListCtxAction::TogglePurge(z.index, !z.purged),
                )
                .toggle(z.purged),
            );
            items.push(separator());
            items.push(item("Remove Zone", ZoneListCtxAction::RemoveZone(z.index)));
            items
        } else {
            menu_open = false;
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let menu_id = format!("ed-{part}-zone-ctx-menu");
    let (el, picked) = context_menu(ui, t, &menu_id, menu_pos, &mut menu_open, items);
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

#[allow(clippy::too_many_arguments)]
fn compact_drag(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    title: &str,
    val: f64,
    (lo, hi, default, steps): (f64, f64, f64, usize),
    readout: &str,
) -> (El, f64, bool) {
    let mut v = EditorVal::new(id, title, val, lo, hi, default, readout).steps(steps);
    let el = drag_value(ui, t, &mut v).labelled().el().grow(1.0).min_w(0);
    (el, v.value, v.changed)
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
    let opts = EntryOpts {
        placeholder: "Add sample path (e.g. Piano_C3_v100.wav)".to_owned(),
        ..EntryOpts::default()
    };
    let draft_r = entry(
        ui,
        t,
        &format!("ed-{part}-automap-draft"),
        &mut state.automap_draft,
        &opts,
    );
    let (add_el, add_hit) = kit_btn_soft(ui, t, format!("ed-{part}-automap-add"), "Add Path");
    if (add_hit || draft_r.submitted) && !state.automap_draft.trim().is_empty() {
        state
            .automap_paths
            .push(state.automap_draft.trim().to_owned());
        state.automap_draft.clear();
    }

    let count = state.automap_paths.len();
    let mut preview_rows: Vec<El> = Vec::with_capacity(count);
    for (idx, path) in state.automap_paths.iter().enumerate() {
        let (lo, hi, root) = preview_automap_span(path, idx, count);
        preview_rows.push(bar(
            t,
            [label(t, path)
                .ty(Type::Caption)
                .tone(Tone::Ink)
                .el()
                .lines(1)],
            [label(
                t,
                format!(
                    "{}–{} (R:{})",
                    note_name(lo),
                    note_name(hi),
                    note_name(root)
                ),
            )
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Accent)
            .el()],
        ));
    }

    let (apply_el, apply_hit) = kit_btn_primary(
        ui,
        t,
        format!("ed-{part}-automap-apply"),
        &format!("Apply Auto-Map ({count})"),
    );
    if apply_hit && !state.automap_paths.is_empty() {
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

    let (cancel_el, cancel_hit) =
        kit_btn_ghost(ui, t, format!("ed-{part}-automap-cancel"), "Cancel");
    if cancel_hit {
        state.automap_open = false;
    }

    let body = if preview_rows.is_empty() {
        label(
            t,
            "Drop audio files or add sample paths above to preview key-range splits.",
        )
        .ty(Type::Caption)
        .tone(Tone::Dim)
        .el()
    } else {
        well(t, preview_rows)
    };

    card(
        t,
        [
            bar(
                t,
                [label(t, "Auto-Map Live Preview")
                    .ty(Type::Label)
                    .tone(Tone::Ink)
                    .el()],
                [cancel_el, apply_el],
            ),
            strip_nowrap(t, [draft_r.el.grow(1.0), add_el]),
            body,
        ],
    )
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

#[cfg(test)]
mod tests {
    use kontra_protocol::edit::EditorGroup;

    use super::*;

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
}
