//! Interactive Mapping & Wave / Loop / Slice Workbench.
//!
//! Replaces the old stubbed `components.rs` & `kit_editor.rs`:
//! - Interactive Key×Velocity map (`morf_kit_data::tiles` + `AxisScale` + `ruler`)
//! - Inbound OS file drop (`ui.dropped_files`) -> `AddZone` / `AutoMapZones`
//! - Scrollable Zone List (`ed-{part}-zone-list-scroll`, `ed-{part}-zone-row-{zone}`)
//! - Key/Velocity range, root, crossfade (`SetZoneCrossfade`), purge (`SetZonePurged`),
//!   and Auto-Map live-preview modal (`AutoMapZones`)
//! - Real `EditorZone.peaks` waveform visualizer (`morf_kit_data::signal_plot` & `waveform`)
//! - Interactive Sample Start/End (`SetZoneSampleStart`), Loop Start/End/Crossfade/Mode +
//!   Zero-Crossing Snap (`SetZoneLoop`), and Slice markers (`SetZoneSlice`).

use std::sync::Arc;

use kontra_protocol::edit::{
    EditOp, EditScope, EditorSelection, EditorSnapshot, EditorZone, LoopMode,
};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::AxisScale;
use morf_kit::behavior::{Cx, PanZoom, Span as PanSpan, View as PanView};
use morf_kit::container::{bar, card, group, section, strip, strip_nowrap, well};
use morf_kit::{Face, Role, Skin, Tokens, Tone, Type, activated, label};
use morf_kit_controls::{ToggleStyle, segmented};
use morf_kit_data::signal_plot::{Plot, PlotSignal, PlotView, signal_plot};
use morf_kit_data::{Span, reduce, ruler, tiles, waveform};
use morf_kit_entry::{EntryOpts, entry};
use morf_kit_overlay::{MenuItem, context_menu, heading, item, separator};

use super::super::Action;
use super::tree::existing_sample_path;
use super::widgets::{
    WorkbenchUiState, drag_tx_id, emit_edit, kit_btn_danger, kit_btn_ghost, kit_btn_primary,
    kit_btn_soft, kit_mix_knobs, kit_slider_val as zone_slider, kit_toggle, plot_style,
    selected_group,
};
use crate::keyboard::note_name;

const LOOP_MODES: [&str; 4] = ["Off", "Forward", "Ping-Pong", "One-Shot"];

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

    // --- Top Mapping Header & CRUD Actions ---
    let path_entry_id = format!("ed-{part}-zone-add-path");
    let path_opts = EntryOpts {
        placeholder: "Sample path for + Zone (or drop audio files onto grid)".to_owned(),
        ..EntryOpts::default()
    };
    let path_entry = entry(ui, t, &path_entry_id, &mut state.add_zone_path, &path_opts);
    if path_entry.changed && !state.add_zone_path.trim().is_empty() {
        state.add_zone_hint = None;
    }

    let (add_zone_el, add_zone_hit) = kit_btn_soft(ui, t, format!("ed-{part}-zone-add"), "+ Zone");
    if add_zone_hit || path_entry.submitted {
        let trimmed = state.add_zone_path.trim();
        if trimmed.is_empty() {
            ui.focus(&path_entry_id);
            state.add_zone_hint = Some(
                "Enter an audio file path (.wav/.flac/.aiff) or drop files onto the grid."
                    .to_owned(),
            );
        } else {
            let next_key = u8::try_from((36 + group_zones.len() * 4).min(115)).unwrap_or(60);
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

    let header = bar(
        t,
        [label(
            t,
            format!(
                "Mapping & Wave · Group {}: {group_name} ({} zones)",
                grp + 1,
                group_zones.len()
            ),
        )
        .ty(Type::Title)
        .tone(Tone::Ink)
        .el()],
        [add_zone_el, automap_el],
    );

    let mut page_items: Vec<El> = vec![header, path_entry.el];
    if let Some(hint) = &state.add_zone_hint {
        page_items.push(
            label(t, hint)
                .ty(Type::Caption)
                .tone(Tone::Warning)
                .el()
                .id(format!("ed-{part}-zone-add-hint")),
        );
    }

    // --- Live-Preview Auto-Map Modal ---
    if state.automap_open {
        page_items.push(automap_modal(ui, t, part, grp, state, out));
    }

    // --- Interactive Key × Velocity Mapping Grid ---
    let map_section = build_mapping_grid(
        ui,
        t,
        &drop_id,
        &group_zones,
        selected_zone_idx,
        part_u8,
        grp,
        selection,
    );
    page_items.push(map_section);

    // --- Scrollable Zone List Table (zero .take caps) ---
    let (zone_list_el, zone_menu_el) = build_zone_list(
        ui,
        t,
        part,
        part_u8,
        grp,
        &group_zones,
        selected_zone_idx,
        selection,
        out,
    );
    page_items.push(zone_list_el);

    // --- Selected Zone Inspector + Wave / Loop / Slice Editor ---
    if let Some(zone) =
        selected_zone_idx.and_then(|zi| group_zones.iter().copied().find(|z| z.index == zi))
    {
        page_items.push(build_wave_loop_slice_editor(
            ui, t, part, grp, zone, state, out,
        ));
        page_items.push(build_zone_inspector(ui, t, part, grp, zone, out));
    } else {
        page_items.push(card(
            t,
            [label(
                t,
                "Drop audio files onto the Key×Velocity grid or click + Zone to author sample zones.",
            )
            .ty(Type::Body)
            .tone(Tone::Dim)
            .el()],
        ));
    }

    match zone_menu_el {
        Some(menu_el) => stack![group(t, page_items), menu_el],
        None => group(t, page_items),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_mapping_grid(
    ui: &mut Ui,
    t: &Tokens,
    grid_id: &str,
    zones: &[&EditorZone],
    selected_zone: Option<usize>,
    part_u8: u8,
    grp: usize,
    selection: &mut EditorSelection,
) -> El {
    let key_axis = AxisScale::linear(0.0, 127.0);
    let vel_axis = AxisScale::linear(127.0, 0.0);

    // Handle pointer click on grid to pick zone via AxisScale
    if ui.clicked(grid_id)
        && let (Some(rect), Some(ptr)) = (ui.rect(grid_id), ui.last_pointer())
        && rect.w > 1.0
        && rect.h > 1.0
    {
        let nx = ((ptr.x - rect.x) / rect.w).clamp(0.0, 1.0);
        let ny = ((ptr.y - rect.y) / rect.h).clamp(0.0, 1.0);
        let key = (f64::from(nx) * 127.0).round().clamp(0.0, 127.0) as u8;
        let vel = ((1.0 - f64::from(ny)) * 127.0).round().clamp(1.0, 127.0) as u8;
        if let Some(hit) = zones
            .iter()
            .find(|z| key >= z.key_lo && key <= z.key_hi && vel >= z.vel_lo && vel <= z.vel_hi)
        {
            selection.scope = EditScope::Zone {
                part: part_u8,
                group: grp,
                zone: hit.index,
            };
        }
    }

    let mut unselected_rects: Vec<[f32; 4]> = Vec::new();
    let mut selected_rects: Vec<[f32; 4]> = Vec::new();
    for z in zones {
        let x0 = key_axis.place(f64::from(z.key_lo)) as f32;
        let x1 = key_axis.place(f64::from(z.key_hi).max(f64::from(z.key_lo) + 1.0)) as f32;
        let y0 = vel_axis.place(f64::from(z.vel_hi)) as f32;
        let y1 = vel_axis.place(f64::from(z.vel_lo).min(f64::from(z.vel_hi))) as f32;
        let rect = [x0, x1.max(x0 + 0.01), y0, y1.max(y0 + 0.04)];
        if Some(z.index) == selected_zone {
            selected_rects.push(rect);
        } else {
            unselected_rects.push(rect);
        }
    }

    let key_ticks: Vec<(f32, String)> = [12u8, 24, 36, 48, 60, 72, 84, 96, 108, 120]
        .into_iter()
        .map(|k| (key_axis.place(f64::from(k)) as f32, note_name(k)))
        .collect();

    let grid_canvas = stack![
        tiles(t, Arc::from(unselected_rects), Tone::Dim),
        tiles(t, Arc::from(selected_rects), Tone::Accent),
    ]
    .h(t.size.control * 6.0)
    .id(grid_id)
    .control(A11y::new("Key and velocity mapping grid", "region"));

    let key_ruler = ruler(t, key_ticks).h(t.size.line);

    section(
        t,
        "Key × Velocity Map (click zone or drop audio files)",
        [well(t, [grid_canvas, key_ruler])],
    )
}

#[allow(clippy::too_many_arguments)]
fn build_zone_list(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    part_u8: u8,
    grp: usize,
    zones: &[&EditorZone],
    selected_zone: Option<usize>,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> (El, Option<El>) {
    let ctx_state_key = format!("ed-{part}-zone-ctx-state");
    let mut rows: Vec<El> = Vec::with_capacity(zones.len());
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
            let ctx = ui.local::<ZoneListMenuState>(ctx_state_key.as_str());
            ctx.open = true;
            ctx.zone = z.index;
            ctx.pos = pos;
        }

        let (purge_el, purge_hit) = kit_toggle(
            ui,
            t,
            format!("ed-{part}-zone-{}-purge", z.index),
            "Purge",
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

        let name = if z.sample_name.is_empty() {
            format!("Zone {}", z.index + 1)
        } else {
            z.sample_name.clone()
        };
        let is_sel = selected_zone == Some(z.index);
        let role = if is_sel { Role::Control } else { Role::Group };

        let lead = strip_nowrap(
            t,
            [
                label(t, name)
                    .ty(Type::Caption)
                    .tone(if z.purged { Tone::Dim } else { Tone::Ink })
                    .el()
                    .lines(1)
                    .grow(1.0),
                label(
                    t,
                    format!(
                        "{}–{} (R:{}) · v{}–{}",
                        note_name(z.key_lo),
                        note_name(z.key_hi),
                        note_name(z.root),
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

        rows.push(Skin::new(role).apply(t, bar(t, [lead], [purge_el, del_el])));
    }

    let list_body = group(t, rows)
        .max_h(t.size.control * 8.0)
        .scroll_y()
        .id(format!("ed-{part}-zone-list-scroll"));

    let (mut menu_open, menu_zone, menu_pos) = {
        let ctx = ui.local::<ZoneListMenuState>(ctx_state_key.as_str());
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
    ui.local::<ZoneListMenuState>(ctx_state_key.as_str()).open = menu_open;
    let menu_el = menu_open.then_some(el);

    (
        section(t, format!("Zones ({})", zones.len()), [list_body]),
        menu_el,
    )
}

#[allow(clippy::too_many_lines)]
fn build_wave_loop_slice_editor(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    grp: usize,
    zone: &EditorZone,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let frames = zone.end.max(zone.loop_end).max(1);
    let frames_f = f64::from(frames);
    let time_axis = AxisScale::linear(0.0, frames_f);
    let plot_id = format!("ed-{part}-wave-plot-{}", zone.index);

    // Reset horizontal viewport when switching to a different group/zone.
    let zone_key = (grp, zone.index);
    if state.wave_view_zone != Some(zone_key) {
        state.wave_view = PanView::default();
        state.wave_view_zone = Some(zone_key);
    }

    // Interactive horizontal zoom/pan via `morf_kit::behavior::PanZoom` (Ctrl/Cmd+wheel
    // pointer-anchored zoom, wheel / Shift+wheel pan, middle/Alt-drag pan, double-click fit).
    let pan_zoom = PanZoom::timeline(PanSpan::UNIT).min_span(0.02);
    let _ = Cx::new(ui).run(plot_id.as_str(), &pan_zoom, &mut state.wave_view);

    let (fit_el, fit_hit) =
        kit_btn_ghost(ui, t, format!("ed-{part}-wave-fit-{}", zone.index), "Fit");
    if fit_hit {
        state.wave_view = PanView::default();
    }

    let view_lo = state.wave_view.x.lo.clamp(0.0, 1.0) as f32;
    let view_hi = state.wave_view.x.hi.clamp(f64::from(view_lo) + 1e-4, 1.0) as f32;
    let zoom_factor = (1.0 / (view_hi - view_lo).max(0.02)).max(1.0);

    // 1. Real waveform display from cached `EditorZone.peaks: Arc<[f32]>` via `morf_kit_data`
    let spans: Arc<[Span]> = if zone.peaks.is_empty() {
        Arc::from([[0.0, 0.0, 0.0, 0.0]])
    } else {
        let len = zone.peaks.len();
        let i0 = ((f64::from(view_lo) * len as f64).floor() as usize).min(len.saturating_sub(1));
        let i1 = ((f64::from(view_hi) * len as f64).ceil() as usize).clamp(i0 + 1, len);
        let slice = zone.peaks.get(i0..i1).unwrap_or(&zone.peaks);
        reduce(slice, slice.len().clamp(32, 256))
    };
    let wave_el = waveform(t, spans)
        .peak(Tone::Accent)
        .rms(Tone::Ink)
        .el()
        .h(t.size.control * 3.0);

    // 2. Signal plot with real `zone.peaks` + Start/End/Loop/Slice markers
    let start_norm = time_axis.place(f64::from(zone.start)) as f32;
    let end_norm = time_axis.place(f64::from(zone.end)) as f32;
    let loop_s_norm = time_axis.place(f64::from(zone.loop_start)) as f32;
    let loop_e_norm = time_axis.place(f64::from(zone.loop_end)) as f32;

    let mut marker_points: Vec<[f32; 2]> = vec![[start_norm, 0.9], [end_norm, 0.9]];
    if zone.loop_end > zone.loop_start {
        marker_points.push([loop_s_norm, 0.5]);
        marker_points.push([loop_e_norm, 0.5]);
    }
    for &sl in &zone.slices {
        let sx = time_axis.place(f64::from(sl)) as f32;
        marker_points.push([sx, 0.25]);
    }
    marker_points.sort_by(|a, b| a[0].total_cmp(&b[0]));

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
        points: marker_points,
        evaluate: Box::new(|_| 0.5),
        signal: Some(PlotSignal::Wave {
            samples: samples_vec,
            side: None,
            duration: 1.0,
            reference: None,
        }),
        x_ticks,
        y_ticks: Vec::new(),
        head: Some(state.wave_slice_norm),
        ..Plot::default()
    };
    let plot_h = t.size.control * 5.0;
    let plot_el = signal_plot(&plot_id, plot_style(t, Tone::Accent), plot)
        .min_h(plot_h)
        .h(plot_h)
        .shrink(0);
    let zoom_bar = bar(
        t,
        [label(
            t,
            format!("Zoom {zoom_factor:.1}× · Ctrl+wheel zoom · wheel pan · double-click fit"),
        )
        .ty(Type::Caption)
        .tone(Tone::Dim)
        .el()],
        if zoom_factor > 1.02 {
            vec![fit_el]
        } else {
            Vec::new()
        },
    );

    // 3. Interactive Sample Start / End sliders -> `SetZoneSampleStart`
    let z = zone.index;
    let (start_el, s_val, s_chg) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-start"),
        "Start",
        f64::from(zone.start),
        (0.0, frames_f, 0.0, 0),
        &format!("{}", zone.start),
    );
    let (end_el, e_val, e_chg) = zone_slider(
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

    // 4. Loop Mode + Zero-Crossing Snap + Loop Start / End / Crossfade -> `SetZoneLoop`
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

    let (zcross_el, zcross_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-z-{z}-zcross"),
        "Zero-Cross Snap",
        state.wave_zero_cross_snap,
        ToggleStyle::latch(Tone::Accent),
    );
    if zcross_hit {
        state.wave_zero_cross_snap = !state.wave_zero_cross_snap;
    }

    let (ls_el, ls_val, ls_chg) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-lstart"),
        "Loop Start",
        f64::from(zone.loop_start),
        (0.0, frames_f, 0.0, 0),
        &format!("{}", zone.loop_start),
    );
    let (le_el, le_val, le_chg) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-lend"),
        "Loop End",
        f64::from(zone.loop_end),
        (0.0, frames_f, 0.0, 0),
        &format!("{}", zone.loop_end),
    );
    let (lx_el, lx_val, lx_chg) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-lxfade"),
        "Loop Xfade",
        f64::from(zone.loop_crossfade),
        (0.0, (frames_f * 0.25).max(16.0), 0.0, 0),
        &format!("{}", zone.loop_crossfade),
    );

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

    // 5. Slice Markers -> `SetZoneSlice`
    let (slice_pos_el, sp_val, sp_chg) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-slice-pos"),
        "Slice At",
        f64::from(state.wave_slice_norm),
        (0.01, 0.99, 0.5, 0),
        &format!("{:.0}%", state.wave_slice_norm * 100.0),
    );
    if sp_chg {
        state.wave_slice_norm = sp_val as f32;
    }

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

    let mut slice_chips: Vec<El> = Vec::new();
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

    let title = format!(
        "Wave / Loop / Slice · {} ({} fr · {} peaks · {} slices)",
        if zone.sample_name.is_empty() {
            "Untitled"
        } else {
            zone.sample_name.as_str()
        },
        frames,
        zone.peaks.len(),
        zone.slices.len(),
    );

    let mut body = vec![
        well(t, [plot_el, wave_el, zoom_bar]),
        strip(t, [start_el, end_el]),
        bar(t, [mode_seg], [zcross_el]),
        strip(t, [ls_el, le_el, lx_el]),
        bar(
            t,
            [slice_pos_el],
            [add_slice_el, auto4_el, auto8_el, clr_slice_el],
        ),
    ];
    if !slice_chips.is_empty() {
        body.push(strip(t, slice_chips));
    }

    section(t, title, [card(t, body)])
}

#[allow(clippy::too_many_lines)]
fn build_zone_inspector(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    grp: usize,
    zone: &EditorZone,
    out: &mut Vec<Action>,
) -> El {
    let z = zone.index;
    // Key Range & Root -> `SetZoneKeyRange`
    let (klo_el, klo_v, klo_c) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-klo"),
        "Key Lo",
        f64::from(zone.key_lo),
        (0.0, 127.0, 0.0, 127),
        &note_name(zone.key_lo),
    );
    let (khi_el, khi_v, khi_c) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-khi"),
        "Key Hi",
        f64::from(zone.key_hi),
        (0.0, 127.0, 127.0, 127),
        &note_name(zone.key_hi),
    );
    let (root_el, root_v, root_c) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-root"),
        "Root",
        f64::from(zone.root),
        (0.0, 127.0, 60.0, 127),
        &note_name(zone.root),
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

    // Velocity Range -> `SetZoneVelRange`
    let (vlo_el, vlo_v, vlo_c) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-vlo"),
        "Vel Lo",
        f64::from(zone.vel_lo),
        (1.0, 127.0, 1.0, 126),
        &format!("{}", zone.vel_lo),
    );
    let (vhi_el, vhi_v, vhi_c) = zone_slider(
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

    // Key & Velocity Crossfades -> `SetZoneCrossfade`
    let (xf_ki, xf_ko, xf_vi, xf_vo) = zone.crossfade;
    let (ki_el, ki_v, ki_c) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-xfki"),
        "Key XF In",
        f64::from(xf_ki),
        (0.0, 24.0, 0.0, 24),
        &format!("{xf_ki} st"),
    );
    let (ko_el, ko_v, ko_c) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-xfko"),
        "Key XF Out",
        f64::from(xf_ko),
        (0.0, 24.0, 0.0, 24),
        &format!("{xf_ko} st"),
    );
    let (vi_el, vi_v, vi_c) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-xfvi"),
        "Vel XF In",
        f64::from(xf_vi),
        (0.0, 64.0, 0.0, 64),
        &format!("{xf_vi}"),
    );
    let (vo_el, vo_v, vo_c) = zone_slider(
        ui,
        t,
        format!("ed-{part}-z-{z}-xfvo"),
        "Vel XF Out",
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

    // Zone Mix (Vol/Pan/Tune) + Reverse + Purge
    let mut mix = [
        f64::from(zone.volume_db),
        f64::from(zone.pan),
        f64::from(zone.tune_semitones),
    ];
    let (mix_changed, mix_el) = kit_mix_knobs(
        ui,
        t,
        &format!("ed-{part}-z-{}", zone.index),
        ["Zone Vol", "Zone Pan", "Zone Tune"],
        &mut mix,
        [None, None, None],
    );
    let (rev_el, rev_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-z-{}-rev", zone.index),
        "Reverse",
        zone.reverse,
        ToggleStyle::latch(Tone::Accent),
    );
    if mix_changed || rev_hit {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 14, grp, zone.index),
            EditOp::SetZoneMix {
                group: grp,
                zone: zone.index,
                volume_db: mix[0] as f32,
                pan: mix[1] as f32,
                tune_semitones: mix[2] as f32,
                reverse: if rev_hit { !zone.reverse } else { zone.reverse },
            },
        );
    }

    section(
        t,
        format!("Zone {} Inspector", zone.index + 1),
        [card(
            t,
            [
                strip(t, [klo_el, khi_el, root_el]),
                strip(t, [vlo_el, vhi_el]),
                strip(t, [ki_el, ko_el, vi_el, vo_el]),
                bar(t, [mix_el], [rev_el]),
            ],
        )],
    )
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
