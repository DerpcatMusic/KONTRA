//! KODA × Falcon Live Visual Modulation Studio:
//! - 2-Pane layout: Center Visual Modulator Studio (LFO Waveform Cards, MPE/Response Shaper,
//!   High-Contrast Cable Patchbay, Single-Line Active Routes) + Right Global Modulators &
//!   Searchable Targets/Parameters Inspector Sidebar.
//! - Preserves 100% of 16/16 lossless modulation `EditOp` wiring (`AddModRoute`,
//!   `SetModRouteDepth`, `SetModRouteBypass`, `RemoveModRoute`, `SetGroupLfo`, `AddLfo`,
//!   `RemoveLfo`, `SetMpeCurve`).

use std::collections::HashMap;
use std::f32::consts::TAU;
use std::sync::Arc;

use kontra_design::ScalarVal as EditorVal;
use kontra_protocol::edit::{EditOp, EditorLfo, EditorModRoute, EditorSelection, EditorSnapshot};
use morf::geometry::{Point, Rect as GeomRect};
use morf::prelude::*;
use morf_kit::container::{
    bar, block_of, card, cells, field_row, group, inspector, strip, strip_nowrap, well,
};
use morf_kit::{Emphasis, Face, Role, Skin, Tokens, Tone, Type, activated, label, plate, rule};
use morf_kit_controls::{
    KnobStyle, SignalGlyph, Variant, button, knob, segmented, signal_glyph, slider,
};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, PointSpec, SegmentMode};
use morf_kit_data::{ResponsePlotCanvas, guide_line, nodes};
use morf_kit_entry::{EntryOpts, entry};
use morf_kit_mod::{
    CablePreview, CableVisual, ModMode, ModPolarity, ModRouteId, cable_overlay,
    format_depth_percent,
};

use super::super::Action;
use super::widgets::{
    WorkbenchUiState, drag_tx_id, emit_edit, kit_btn_danger, kit_btn_ghost, kit_btn_primary,
    kit_btn_soft, selected_group, target_groups,
};

const MOD_SOURCES: [&str; 8] = [
    "LFO 1",
    "LFO 2",
    "Amp Env",
    "Velocity",
    "Mod Wheel (CC1)",
    "Aftertouch",
    "Key Position",
    "MPE Slide (CC74)",
];

const MOD_TARGETS: [&str; 8] = [
    "Volume",
    "Pan",
    "Pitch",
    "Filter Cutoff",
    "Filter Resonance",
    "Sample Start",
    "Attack Time",
    "LFO Rate",
];

const LFO_WAVE_LABELS: [&str; 5] = ["Sin", "Tri", "Saw", "Sq", "Rnd"];
const LFO_MODE_LABELS: [&str; 2] = ["GLOBAL", "RETRIG"];
const SHAPER_POLARITY_LABELS: [&str; 2] = ["UNI", "BI"];

/// Lane-local transient state stored per part in `ui.local`.
#[derive(Default)]
struct ModStudioState {
    selected_lfo: usize,
    selected_source_idx: usize,
    lfo_depth: HashMap<usize, f32>,
    target_search: String,
    shaper_bipolar: bool,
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
    let grp = selected_group(selection);
    let targets = target_groups(snap, selection.edit_all_groups, grp);
    let group_routes: Vec<&EditorModRoute> =
        snap.mod_routes.iter().filter(|r| r.group == grp).collect();
    let group_lfos: Vec<EditorLfo> = snap
        .groups
        .iter()
        .find(|g| g.index == grp)
        .map(|g| g.lfos.clone())
        .unwrap_or_default();

    let studio_id = format!("kontra-mod-studio-{part}");
    let mut studio = std::mem::take(ui.local::<ModStudioState>(&studio_id));

    // Cancel armed drag/patch on Escape
    if ui.key_down(Key::Escape) {
        state.mod_drag_source = None;
    }

    // --- 1. Studio Header Bar (+ Add LFO / + Add Route) ---
    let (add_lfo_el, add_lfo_hit) = kit_btn_soft(ui, t, format!("ed-{part}-mod-lfo-add"), "+ LFO");
    if add_lfo_hit {
        let next_idx = group_lfos.len();
        for &gid in &targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::AddLfo {
                    group: gid,
                    wave: u8::try_from(next_idx % LFO_WAVE_LABELS.len()).unwrap_or(0),
                    rate_hz: 1.2,
                },
            );
        }
        studio.selected_lfo = next_idx;
    }

    let (toggle_add_el, toggle_add_hit) = kit_btn_primary(
        ui,
        t,
        format!("ed-{part}-mod-add-toggle"),
        if state.mod_add_open {
            "Close +"
        } else {
            "+ Add Route"
        },
    );
    if toggle_add_hit {
        state.mod_add_open = !state.mod_add_open;
    }

    let mut center_items: Vec<El> = vec![bar(
        t,
        [strip_nowrap(
            t,
            [
                label(t, format!("Modulation Studio · Group {}", grp + 1))
                    .ty(Type::Label)
                    .tone(Tone::Ink)
                    .el(),
                label(
                    t,
                    format!("{} routes · {} LFOs", group_routes.len(), group_lfos.len()),
                )
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el(),
            ],
        )],
        [add_lfo_el, toggle_add_el],
    )];

    // Click-+ quick add drawer
    if state.mod_add_open {
        let src_r = morf_kit_overlay::select(
            ui,
            t,
            &format!("ed-{part}-mod-add-src"),
            &mut state.mod_add_src_idx,
            &MOD_SOURCES,
        );
        let tgt_r = morf_kit_overlay::select(
            ui,
            t,
            &format!("ed-{part}-mod-add-tgt"),
            &mut state.mod_add_tgt_idx,
            &MOD_TARGETS,
        );
        let (commit_el, commit_hit) =
            kit_btn_primary(ui, t, format!("ed-{part}-mod-add-commit"), "Connect");
        if commit_hit {
            let source = MOD_SOURCES
                .get(state.mod_add_src_idx)
                .copied()
                .unwrap_or("LFO 1")
                .to_owned();
            let target = MOD_TARGETS
                .get(state.mod_add_tgt_idx)
                .copied()
                .unwrap_or("Volume")
                .to_owned();
            for &gid in &targets {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::AddModRoute {
                        group: gid,
                        source: source.clone(),
                        target: target.clone(),
                        depth: 0.5,
                    },
                );
            }
            state.mod_add_open = false;
        }
        center_items.push(card(
            t,
            [strip(
                t,
                [
                    field_row(t, "Source", src_r.el),
                    field_row(t, "Target", tgt_r.el),
                    commit_el,
                ],
            )],
        ));
    }

    // --- 2. Center Top — Visual Modulator Generator Cards (LFO Card | Response Shaper & MPE) ---
    let lfo_card = lfo_generator_card(
        ui,
        t,
        part,
        grp,
        &targets,
        &group_lfos,
        &group_routes,
        state,
        &mut studio,
        out,
    );
    let shaper_card = shaper_curve_card(ui, t, snap, part, state, &mut studio, out);
    center_items.push(
        strip_nowrap(
            t,
            [lfo_card.grow(1.65).min_w(0), shaper_card.grow(1.0).min_w(0)],
        )
        .align(Align::Stretch),
    );

    // --- 3. Center Middle — High-Contrast Visual Cable Patchbay ---
    center_items.push(patchbay_card(
        ui,
        t,
        part,
        &targets,
        &group_routes,
        state,
        &mut studio,
        out,
    ));

    // --- 4. Center Bottom — Crisp Single-Line Active Routes Matrix ---
    center_items.push(active_routes_card(
        ui,
        t,
        part,
        grp,
        &group_routes,
        state,
        out,
    ));

    // --- 5. Right Inspector Sidebar (GLOBAL MODULATORS + Searchable TARGETS / PARAMETERS) ---
    let sidebar = right_inspector_sidebar(
        ui,
        t,
        part,
        &targets,
        &group_routes,
        &group_lfos,
        state,
        &mut studio,
        out,
    );

    *ui.local::<ModStudioState>(&studio_id) = studio;

    let center_col = group(t, center_items).grow(1.0).min_w(0);
    strip_nowrap(t, [center_col, sidebar]).align(Align::Start)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn lfo_generator_card(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    grp: usize,
    targets: &[usize],
    group_lfos: &[EditorLfo],
    group_routes: &[&EditorModRoute],
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    out: &mut Vec<Action>,
) -> El {
    let slot_count = group_lfos.len().clamp(2, 4);
    studio.selected_lfo = studio.selected_lfo.min(slot_count.saturating_sub(1));
    let lfo_idx = studio.selected_lfo;
    let lfo_source_name = format!("LFO {}", lfo_idx + 1);
    let accent_slot = u8::try_from(lfo_idx % 6).unwrap_or(0);
    let accent = t.color.series(accent_slot);

    let active_lfo = group_lfos
        .get(lfo_idx)
        .cloned()
        .unwrap_or_else(|| EditorLfo {
            index: lfo_idx,
            wave: u8::try_from(lfo_idx % 2).unwrap_or(0),
            wave_name: if lfo_idx == 1 { "Triangle" } else { "Sine" }.to_owned(),
            rate_hz: if lfo_idx == 1 { 0.35 } else { 4.8 },
            fade_ms: 0.0,
            phase: if lfo_idx == 1 { 0.25 } else { 0.0 },
            free_clock: lfo_idx == 1,
            synced: false,
        });
    let lfo_exists = lfo_idx < group_lfos.len();

    // LFO generator depth defaults to 0.71 (KODA signature swing) and scales active LFO routes on drag.
    let lfo_routes: Vec<&EditorModRoute> = group_routes
        .iter()
        .copied()
        .filter(|r| !r.bypassed && source_matches(&r.source, &lfo_source_name))
        .collect();
    let cur_depth = *studio.lfo_depth.entry(lfo_idx).or_insert(0.71);

    // LFO tab switcher
    let lfo_tab_labels: Vec<&str> = match slot_count {
        2 => vec!["LFO 1", "LFO 2"],
        3 => vec!["LFO 1", "LFO 2", "LFO 3"],
        _ => vec!["LFO 1", "LFO 2", "LFO 3", "LFO 4"],
    };
    let mut tab_idx = lfo_idx;
    let lfo_tabs = segmented(
        ui,
        t,
        &format!("ed-{part}-mod-lfo-select"),
        &mut tab_idx,
        &lfo_tab_labels,
    )
    .neutral();
    if lfo_tabs.changed() {
        studio.selected_lfo = tab_idx;
        if tab_idx < 2 {
            studio.selected_source_idx = tab_idx;
        }
    }

    let is_armed = state.mod_drag_source.as_deref() == Some(lfo_source_name.as_str());
    let (assign_el, assign_hit) = if is_armed {
        kit_btn_primary(
            ui,
            t,
            format!("ed-{part}-mod-lfo-{lfo_idx}-assign"),
            "Pick Target...",
        )
    } else {
        kit_btn_soft(
            ui,
            t,
            format!("ed-{part}-mod-lfo-{lfo_idx}-assign"),
            "Assign to Target",
        )
    };
    if assign_hit {
        if is_armed {
            state.mod_drag_source = None;
        } else {
            state.mod_drag_source = Some(lfo_source_name.clone());
            if lfo_idx < 2 {
                studio.selected_source_idx = lfo_idx;
            }
        }
    }

    let mut header_end = vec![assign_el];
    if lfo_exists && group_lfos.len() > 1 {
        let (del_el, del_hit) =
            kit_btn_danger(ui, t, format!("ed-{part}-mod-lfo-{lfo_idx}-del"), "x");
        if del_hit {
            for &gid in targets {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::RemoveLfo {
                        group: gid,
                        lfo: active_lfo.index,
                    },
                );
            }
            studio.selected_lfo = lfo_idx.saturating_sub(1);
        }
        header_end.push(del_el);
    }

    let mut header_items = vec![
        color_dot(t, accent),
        signal_glyph(t, SignalGlyph::Wave, cur_depth, !lfo_routes.is_empty()),
        lfo_tabs.el(),
        spacer(),
    ];
    header_items.extend(header_end);
    let header = strip_nowrap(t, header_items);

    // Live LFO waveform plot (2 cycles, shaded bipolar fill around 50%, dashed phase marker)
    let wave_idx_cur = usize::from(active_lfo.wave).min(LFO_WAVE_LABELS.len() - 1);
    let wave_pts = sample_lfo_plot(wave_idx_cur, active_lfo.phase, cur_depth);
    let phase_x = lfo_phase_marker_x(active_lfo.phase);
    let plot_canvas = ResponsePlotCanvas::from_tokens(t)
        .curve(wave_pts)
        .grid(vec![0.25, 0.5, 0.75], vec![0.25, 0.5, 0.75])
        .zero(0.5)
        .diverging(accent, accent)
        .plot_ink(accent)
        .el()
        .w(Len::Fill)
        .h(t.size.control * 3.0);
    let phase_line = guide_line(
        Arc::from([(phase_x, 0.0), (phase_x, 1.0)]),
        t.tone(Tone::Ink),
        t.stroke.hairline,
        true,
    );
    let plot_well = well(t, [stack![plot_canvas, phase_line].w(Len::Fill)]);

    // Time ticks + phase angle readout below waveform plot
    let total_s = 2.0 / active_lfo.rate_hz.max(0.05);
    let phase_deg = (active_lfo.phase.rem_euclid(1.0) * 360.0).round() as i32;
    let ticks_bar = strip_nowrap(
        t,
        [
            mono_dim(t, format_time_tick(0.0)),
            spacer(),
            mono_dim(t, format_time_tick(total_s * 0.25)),
            spacer(),
            mono_dim(
                t,
                format!("{} · PHASE {phase_deg}°", format_time_tick(total_s * 0.5)),
            ),
            spacer(),
            mono_dim(t, format_time_tick(total_s * 0.75)),
            spacer(),
            mono_dim(t, format_time_tick(total_s)),
        ],
    );

    // Single-label FREQ | DEPTH | PHASE knobs (zero duplicate captions!)
    let (freq_el, freq_val, freq_chg) = single_label_knob(
        ui,
        t,
        format!("ed-{part}-mod-lfo-{lfo_idx}-freq"),
        "FREQ",
        f64::from(active_lfo.rate_hz),
        (0.05, 20.0, 2.0),
        &format!("{:.2} Hz", active_lfo.rate_hz),
        "20.00 Hz",
    );
    let (depth_el, depth_val, depth_chg) = single_label_knob(
        ui,
        t,
        format!("ed-{part}-mod-lfo-{lfo_idx}-depth"),
        "DEPTH",
        f64::from(cur_depth),
        (0.0, 1.0, 0.71),
        &format!("{:.0}%", cur_depth * 100.0),
        "100%",
    );
    let (phase_el, phase_val, phase_chg) = single_label_knob(
        ui,
        t,
        format!("ed-{part}-mod-lfo-{lfo_idx}-phase"),
        "PHASE",
        f64::from(active_lfo.phase),
        (0.0, 1.0, 0.0),
        &format!("{phase_deg}°"),
        "360°",
    );

    if depth_chg {
        let next_d = (depth_val as f32).clamp(0.0, 1.0);
        studio.lfo_depth.insert(lfo_idx, next_d);
        for r in &lfo_routes {
            let signed = if r.depth < 0.0 { -next_d } else { next_d };
            emit_edit(
                out,
                part,
                drag_tx_id(part, 33, grp, r.index),
                EditOp::SetModRouteDepth {
                    group: grp,
                    route: r.index,
                    depth: signed,
                },
            );
        }
    }

    // Waveform selector + GLOBAL / RETRIG mode switch
    let mut wave_idx = wave_idx_cur;
    let wave_seg = segmented(
        ui,
        t,
        &format!("ed-{part}-mod-lfo-{lfo_idx}-wave"),
        &mut wave_idx,
        &LFO_WAVE_LABELS,
    )
    .neutral();
    let wave_chg = wave_seg.changed();

    let mut mode_idx = usize::from(!active_lfo.free_clock);
    let mode_seg = segmented(
        ui,
        t,
        &format!("ed-{part}-mod-lfo-{lfo_idx}-mode"),
        &mut mode_idx,
        &LFO_MODE_LABELS,
    )
    .neutral();
    let mode_chg = mode_seg.changed();

    if freq_chg || phase_chg || wave_chg || mode_chg {
        let next_free = mode_idx == 0;
        let next_wave = u8::try_from(wave_idx).unwrap_or(0);
        let next_rate = freq_val as f32;
        let next_phase = phase_val as f32;
        for &gid in targets {
            if lfo_exists {
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 34, gid, active_lfo.index),
                    EditOp::SetGroupLfo {
                        group: gid,
                        lfo: active_lfo.index,
                        wave: next_wave,
                        rate_hz: next_rate,
                        fade_ms: active_lfo.fade_ms,
                        phase: next_phase,
                        free_clock: next_free,
                    },
                );
            } else {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::AddLfo {
                        group: gid,
                        wave: next_wave,
                        rate_hz: next_rate,
                    },
                );
            }
        }
    }

    let knobs_row = strip(t, [freq_el, depth_el, phase_el]);
    let shape_mode_row = strip_nowrap(
        t,
        [
            label(t, "WAVE").ty(Type::Caption).tone(Tone::Dim).el(),
            wave_seg.el(),
            spacer(),
            mode_seg.el(),
        ],
    );

    card(t, [header, plot_well, ticks_bar, knobs_row, shape_mode_row])
}

#[allow(clippy::too_many_lines)]
fn shaper_curve_card(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    out: &mut Vec<Action>,
) -> El {
    if !state.mod_shaper_init && !state.mod_shaper_surface.state.is_dragging() {
        state.mod_shaper_model = mpe_to_curve(snap.mpe_curve);
        state.mod_shaper_init = true;
    }

    let mut pol_idx = usize::from(studio.shaper_bipolar);
    let pol_seg = segmented(
        ui,
        t,
        &format!("ed-{part}-mod-shaper-pol"),
        &mut pol_idx,
        &SHAPER_POLARITY_LABELS,
    )
    .neutral();
    if pol_seg.changed() {
        studio.shaper_bipolar = pol_idx == 1;
    }

    let curve_id = format!("ed-{part}-mod-shaper-curve");
    let curve_rect = ui.rect(&curve_id);
    let place = curve_rect.and_then(|rect| {
        ui.last_pointer().map(|p| {
            (
                Point::new(p.x - rect.x, p.y - rect.y),
                GeomRect::new(0.0, 0.0, rect.w, rect.h),
            )
        })
    });
    let edited = state.mod_shaper_surface.points(
        ui,
        &curve_id,
        &mut state.mod_shaper_model,
        place,
        PointSpec {
            mode: SegmentMode::Smooth,
            step: [0.02, 0.02],
            next_mode: None,
        },
    );
    if edited.changed {
        let points = sample_mpe_5(&state.mod_shaper_model);
        emit_edit(
            out,
            part,
            drag_tx_id(part, 32, 0, 0),
            EditOp::SetMpeCurve { points },
        );
    }

    let (lin_el, lin_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-mod-curve-lin"), "Linear");
    let (exp_el, exp_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-mod-curve-exp"), "Soft Exp");
    let (scurve_el, scurve_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-mod-curve-s"), "S-Curve");

    let preset = if lin_hit {
        Some([0.0, 0.25, 0.5, 0.75, 1.0])
    } else if exp_hit {
        Some([0.0, 0.12, 0.34, 0.68, 1.0])
    } else if scurve_hit {
        Some([0.0, 0.14, 0.5, 0.86, 1.0])
    } else {
        None
    };
    if let Some(points) = preset {
        state.mod_shaper_model = mpe_to_curve(points);
        emit_edit(out, part, 0, EditOp::SetMpeCurve { points });
    }

    // Bottom-up Y mapping (y=0 bottom, y=1 top) aligned 1:1 with `CurveSurface` hit testing!
    let pts: Vec<(f64, f64)> = (0..=64)
        .map(|i| {
            let x = i as f32 / 64.0;
            let y = state.mod_shaper_model.eval(x).clamp(0.0, 1.0);
            (f64::from(x), f64::from(1.0 - y))
        })
        .collect();

    let accent = t.color.series(2);
    let zero_frac = if studio.shaper_bipolar { 0.5 } else { 1.0 };
    let shaper_plot = ResponsePlotCanvas::from_tokens(t)
        .curve(pts)
        .grid(vec![0.25, 0.5, 0.75], vec![0.25, 0.5, 0.75])
        .zero(zero_frac)
        .diverging(accent, accent)
        .plot_ink(accent)
        .el()
        .w(Len::Fill)
        .h(t.size.control * 3.0)
        .id(&curve_id)
        .control(A11y::new("Modulation transfer shaper curve", "slider"));

    let knot_pts: Vec<(f32, f32)> = state
        .mod_shaper_model
        .knots()
        .iter()
        .map(|k| (k.x.clamp(0.0, 1.0), (1.0 - k.y).clamp(0.0, 1.0)))
        .collect();
    let lit_knot = state.mod_shaper_surface.state.selected.first().copied();
    let knot_handles = nodes(t, knot_pts, Tone::Warning, lit_knot);

    let mid_y = state.mod_shaper_model.eval(0.5).clamp(0.0, 1.0);
    let transfer_text = if studio.shaper_bipolar {
        format!("0.50 to {:+.2}", mid_y * 2.0 - 1.0)
    } else {
        format!("0.50 to {mid_y:.2}")
    };

    card(
        t,
        [
            strip_nowrap(
                t,
                [
                    label(t, "Response Shaper · MPE")
                        .ty(Type::Label)
                        .tone(Tone::Ink)
                        .el(),
                    spacer(),
                    pol_seg.el(),
                ],
            ),
            well(t, [stack![shaper_plot, knot_handles].w(Len::Fill)]),
            strip_nowrap(
                t,
                [
                    mono_dim(t, transfer_text).reserve("0.50 to +1.00"),
                    spacer(),
                    label(t, "Drag knots")
                        .ty(Type::Caption)
                        .tone(Tone::Dim)
                        .el(),
                ],
            ),
            strip(t, [lin_el, exp_el, scurve_el]),
        ],
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn patchbay_card(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    targets: &[usize],
    group_routes: &[&EditorModRoute],
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    out: &mut Vec<Action>,
) -> El {
    let patchbay_id = format!("ed-{part}-mod-patchbay");
    let patch_origin = ui.rect(&patchbay_id);

    let mut source_pills: Vec<El> = Vec::with_capacity(MOD_SOURCES.len());
    for (si, &src) in MOD_SOURCES.iter().enumerate() {
        let sid = format!("ed-{part}-mod-src-pill-{si}");
        if ui.active(&sid) || activated(ui, &sid) {
            state.mod_drag_source = Some(src.to_owned());
            studio.selected_source_idx = si;
            if si < 2 {
                studio.selected_lfo = si;
            }
        }
        let is_armed = state.mod_drag_source.as_deref() == Some(src);
        let accent = t.color.series(u8::try_from(si % 6).unwrap_or(0));
        let pill_body = strip_nowrap(
            t,
            [
                color_dot(t, accent),
                label(t, src)
                    .ty(Type::Caption)
                    .tone(if is_armed { Tone::OnAccent } else { Tone::Ink })
                    .el()
                    .lines(1),
            ],
        )
        .pad((t.space.xxs, t.space.xs));
        let pill = Skin::control(if is_armed {
            Emphasis::Ink
        } else {
            Emphasis::Tonal
        })
        .apply(t, pill_body)
        .id(&sid)
        .control(A11y::new(format!("Modulation source {src}"), "button"));
        source_pills.push(pill);
    }

    let mut target_pills: Vec<El> = Vec::with_capacity(MOD_TARGETS.len());
    let mut hovered_target_rect: Option<Rect> = None;
    for (ti, &tgt) in MOD_TARGETS.iter().enumerate() {
        let tid = format!("ed-{part}-mod-tgt-pill-{ti}");
        let is_hov = ui.hovered(&tid);
        if is_hov {
            hovered_target_rect = ui.rect(&tid);
        }
        let dropped = state.mod_drag_source.is_some()
            && (activated(ui, &tid) || (is_hov && ui.last_buttons().is_empty()));
        if dropped && let Some(src) = state.mod_drag_source.take() {
            let depth = initial_depth_for_source(&src, studio);
            for &gid in targets {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::AddModRoute {
                        group: gid,
                        source: src.clone(),
                        target: tgt.to_owned(),
                        depth,
                    },
                );
            }
        }

        let active_dots: Vec<El> = group_routes
            .iter()
            .filter(|r| !r.bypassed && target_matches(&r.target, tgt))
            .take(3)
            .map(|r| color_dot(t, source_color(t, &r.source)))
            .collect();
        let highlight = is_hov && state.mod_drag_source.is_some();
        let mut pill_children = vec![
            label(t, tgt)
                .ty(Type::Caption)
                .tone(if highlight { Tone::OnAccent } else { Tone::Ink })
                .el()
                .lines(1),
        ];
        pill_children.extend(active_dots);
        // Wrap label inside a row container so `Skin::apply` paints the pill surface
        // (never overwriting text ink color).
        let pill = Skin::control(if highlight {
            Emphasis::Ink
        } else {
            Emphasis::Tonal
        })
        .apply(
            t,
            cells(t, pill_children)
                .align(Align::Center)
                .pad((t.space.xxs, t.space.xs)),
        )
        .id(&tid)
        .control(A11y::new(format!("Modulation target {tgt}"), "button"));
        target_pills.push(pill);
    }

    // Live Bézier cables + in-flight preview cable inside patchbay coordinates
    let mut cables: Vec<CableVisual> = Vec::new();
    if let Some(origin) = patch_origin {
        for r in group_routes {
            let src_i = MOD_SOURCES
                .iter()
                .position(|&s| source_matches(&r.source, s));
            let tgt_i = MOD_TARGETS
                .iter()
                .position(|&tg| target_matches(&r.target, tg));
            if let (Some(si), Some(ti)) = (src_i, tgt_i)
                && let (Some(sr), Some(tr)) = (
                    ui.rect(format!("ed-{part}-mod-src-pill-{si}")),
                    ui.rect(format!("ed-{part}-mod-tgt-pill-{ti}")),
                )
            {
                let from = Point::new(sr.x + sr.w * 0.5 - origin.x, sr.y + sr.h - origin.y);
                let to = Point::new(tr.x + tr.w * 0.5 - origin.x, tr.y - origin.y);
                cables.push(CableVisual {
                    id: ModRouteId(r.index as u64),
                    from,
                    to,
                    accent_slot: Some(u8::try_from(si % 6).unwrap_or(0)),
                    selected: state.mod_selected_route == Some(r.index),
                    auditioning: false,
                    audible: !r.bypassed,
                });
            }
        }
    }

    let preview = state.mod_drag_source.as_deref().and_then(|src| {
        let origin = patch_origin?;
        let si = MOD_SOURCES.iter().position(|&s| s == src)?;
        let sr = ui.rect(format!("ed-{part}-mod-src-pill-{si}"))?;
        let from = Point::new(sr.x + sr.w * 0.5 - origin.x, sr.y + sr.h - origin.y);
        let (to, snapped) = if let Some(tr) = hovered_target_rect {
            (
                Point::new(tr.x + tr.w * 0.5 - origin.x, tr.y - origin.y),
                true,
            )
        } else {
            let ptr = ui.last_pointer()?;
            (Point::new(ptr.x - origin.x, ptr.y - origin.y), false)
        };
        Some(CablePreview {
            from,
            to,
            compatible: true,
            snapped,
            accent_slot: Some(u8::try_from(si % 6).unwrap_or(0)),
        })
    });

    let patch_hint = match &state.mod_drag_source {
        Some(src) => format!("Patching {src} -> click or release on any Target (Esc cancels)"),
        None => "Click or drag any Source pill onto a Target pill to patch a live route".to_owned(),
    };

    stack![
        card(
            t,
            [
                strip_nowrap(
                    t,
                    [
                        label(t, "Sources").ty(Type::Caption).tone(Tone::Dim).el(),
                        spacer(),
                        label(t, patch_hint)
                            .ty(Type::Caption)
                            .tone(if state.mod_drag_source.is_some() {
                                Tone::Accent
                            } else {
                                Tone::Dim
                            })
                            .el(),
                    ],
                ),
                strip(t, source_pills),
                // Dedicated unobstructed cable channel separating Sources and Targets
                strip_nowrap(
                    t,
                    [
                        spacer(),
                        label(t, format!("{} active cables", cables.len()))
                            .ty(Type::Caption)
                            .face(Face::Mono)
                            .tone(Tone::Dim)
                            .el(),
                    ],
                )
                .h(t.size.control * 0.85),
                label(t, "Targets").ty(Type::Caption).tone(Tone::Dim).el(),
                strip(t, target_pills),
            ],
        ),
        cable_overlay(t, &cables, preview),
    ]
    .id(&patchbay_id)
}

#[allow(clippy::too_many_lines)]
fn active_routes_card(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    grp: usize,
    group_routes: &[&EditorModRoute],
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let mut rows: Vec<El> = Vec::with_capacity(group_routes.len());
    for r in group_routes {
        let pol = state
            .mod_route_polarity
            .get(&r.index)
            .copied()
            .unwrap_or(ModPolarity::Bipolar);
        let mode = state
            .mod_route_mode
            .get(&r.index)
            .copied()
            .unwrap_or(ModMode::Add);
        let depth_text = format_depth_percent(r.depth, pol);
        let src_color = source_color(t, &r.source);
        let is_selected = state.mod_selected_route == Some(r.index);

        let (min_d, max_d) = match pol {
            ModPolarity::Bipolar => (-1.0, 1.0),
            ModPolarity::Unipolar => (0.0, 1.0),
        };
        let mut depth_val = EditorVal::new(
            format!("ed-{part}-mod-r-{}-depth", r.index),
            format!("{} to {} depth", r.source, r.target),
            f64::from(r.depth),
            min_d,
            max_d,
            0.0,
            &depth_text,
        );
        let depth_slider = slider(ui, t, &mut depth_val)
            .bipolar(pol == ModPolarity::Bipolar)
            .el()
            .grow(1.0)
            .min_w(t.size.control * 3.5);
        if depth_val.changed {
            state.mod_selected_route = Some(r.index);
            emit_edit(
                out,
                part,
                drag_tx_id(part, 31, grp, r.index),
                EditOp::SetModRouteDepth {
                    group: grp,
                    route: r.index,
                    depth: depth_val.value as f32,
                },
            );
        }

        let mode_label = match mode {
            ModMode::Add => "Add",
            ModMode::Multiply => "Mult",
        };
        let (mode_el, mode_hit) = compact_chip(
            ui,
            t,
            format!("ed-{part}-mod-r-{}-mode", r.index),
            mode_label,
            mode == ModMode::Multiply,
        );
        if mode_hit {
            let next = match mode {
                ModMode::Add => ModMode::Multiply,
                ModMode::Multiply => ModMode::Add,
            };
            state.mod_route_mode.insert(r.index, next);
        }

        let (pol_el, pol_hit) = compact_chip(
            ui,
            t,
            format!("ed-{part}-mod-r-{}-pol", r.index),
            pol.short_label(),
            pol == ModPolarity::Bipolar,
        );
        if pol_hit {
            let next = match pol {
                ModPolarity::Bipolar => ModPolarity::Unipolar,
                ModPolarity::Unipolar => ModPolarity::Bipolar,
            };
            state.mod_route_polarity.insert(r.index, next);
            let clamped = next.clamp_depth(r.depth);
            if (clamped - r.depth).abs() > 1e-4 {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetModRouteDepth {
                        group: grp,
                        route: r.index,
                        depth: clamped,
                    },
                );
            }
        }

        let (inv_el, inv_hit) = compact_chip(
            ui,
            t,
            format!("ed-{part}-mod-r-{}-inv", r.index),
            "Inv",
            r.depth < 0.0,
        );
        if inv_hit {
            let next_depth = if r.depth.abs() < 1e-4 {
                -0.25
            } else {
                -r.depth
            };
            state
                .mod_route_polarity
                .insert(r.index, ModPolarity::Bipolar);
            emit_edit(
                out,
                part,
                0,
                EditOp::SetModRouteDepth {
                    group: grp,
                    route: r.index,
                    depth: next_depth,
                },
            );
        }

        let (byp_el, byp_hit) = compact_chip(
            ui,
            t,
            format!("ed-{part}-mod-r-{}-byp", r.index),
            if r.bypassed { "Off" } else { "On" },
            !r.bypassed,
        );
        if byp_hit {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetModRouteBypass {
                    group: grp,
                    route: r.index,
                    bypassed: !r.bypassed,
                },
            );
        }

        let (del_el, del_hit) =
            kit_btn_danger(ui, t, format!("ed-{part}-mod-r-{}-del", r.index), "x");
        if del_hit {
            emit_edit(
                out,
                part,
                0,
                EditOp::RemoveModRoute {
                    group: grp,
                    route: r.index,
                },
            );
        }

        let target_badge = Skin::control(Emphasis::Tonal).apply(
            t,
            strip_nowrap(
                t,
                [label(t, &r.target)
                    .ty(Type::Caption)
                    .tone(if r.bypassed { Tone::Dim } else { Tone::Ink })
                    .el()
                    .lines(1)],
            )
            .pad((t.space.xxs, t.space.xs)),
        );

        let readout = label(t, depth_text)
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(if r.bypassed {
                Tone::Dim
            } else if r.depth < 0.0 {
                Tone::Warning
            } else {
                Tone::Accent
            })
            .el()
            .reserve("+100%")
            .shrink(0);

        let row_body = strip_nowrap(
            t,
            [
                color_dot(t, src_color),
                label(t, &r.source)
                    .ty(Type::Caption)
                    .tone(if r.bypassed { Tone::Dim } else { Tone::Ink })
                    .el()
                    .lines(1)
                    .reserve("Mod Wheel")
                    .shrink(0),
                label(t, "->")
                    .ty(Type::Caption)
                    .tone(Tone::Dim)
                    .el()
                    .shrink(0),
                target_badge.shrink(0),
                depth_slider,
                readout,
                pol_el.shrink(0),
                mode_el.shrink(0),
                inv_el.shrink(0),
                byp_el.shrink(0),
                del_el.shrink(0),
            ],
        )
        .pad((t.space.xxs, t.space.xs));

        let row_surface = Skin::new(if is_selected {
            Role::Control
        } else {
            Role::Inset
        })
        .apply(t, row_body);
        rows.push(row_surface);
    }

    let header = strip_nowrap(
        t,
        [
            label(t, format!("Active Routes ({})", rows.len()))
                .ty(Type::Label)
                .tone(Tone::Ink)
                .el(),
            spacer(),
            label(t, "Drag Depth · Add/Mult · Inv")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
        ],
    );

    if rows.is_empty() {
        card(
            t,
            [
                header,
                well(
                    t,
                    [label(
                        t,
                        "No routes yet — select a Global Modulator on the right or drag a Source onto a Target.",
                    )
                    .ty(Type::Caption)
                    .tone(Tone::Dim)
                    .el()],
                ),
            ],
        )
    } else {
        card(
            t,
            [
                header,
                group(t, rows)
                    .max_h(t.size.control * 10.0)
                    .scroll_y()
                    .id(format!("ed-{part}-mod-routes-scroll")),
            ],
        )
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn right_inspector_sidebar(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    targets: &[usize],
    group_routes: &[&EditorModRoute],
    group_lfos: &[EditorLfo],
    state: &mut WorkbenchUiState,
    studio: &mut ModStudioState,
    out: &mut Vec<Action>,
) -> El {
    // --- Section A: GLOBAL MODULATORS ---
    let mut mod_rows: Vec<El> = Vec::with_capacity(MOD_SOURCES.len());
    for (si, &src) in MOD_SOURCES.iter().enumerate() {
        let row_id = format!("ed-{part}-mod-global-src-{si}");
        if activated(ui, &row_id) {
            if state.mod_drag_source.as_deref() == Some(src) {
                state.mod_drag_source = None;
            } else {
                state.mod_drag_source = Some(src.to_owned());
            }
            studio.selected_source_idx = si;
            if si < 2 {
                studio.selected_lfo = si;
            }
        }

        let is_armed = state.mod_drag_source.as_deref() == Some(src);
        let is_selected = studio.selected_source_idx == si;
        let accent = t.color.series(u8::try_from(si % 6).unwrap_or(0));

        let matching_routes: Vec<&EditorModRoute> = group_routes
            .iter()
            .copied()
            .filter(|r| !r.bypassed && source_matches(&r.source, src))
            .collect();
        let route_count = matching_routes.len();
        let activity = source_activity_level(si, &matching_routes, group_lfos, studio);

        let count_text = if route_count > 0 {
            format!("{route_count}")
        } else {
            "-".to_owned()
        };

        let top_line = strip_nowrap(
            t,
            [
                color_dot(t, accent),
                label(t, src)
                    .ty(Type::Caption)
                    .tone(if is_armed { Tone::OnAccent } else { Tone::Ink })
                    .el()
                    .lines(1)
                    .grow(1.0)
                    .min_w(0),
                label(t, count_text)
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(if is_armed {
                        Tone::OnAccent
                    } else if route_count > 0 {
                        Tone::Accent
                    } else {
                        Tone::Dim
                    })
                    .el()
                    .shrink(0),
            ],
        );

        let activity_bar = stack![
            guide_line(
                Arc::from([(0.0, 0.5), (1.0, 0.5)]),
                t.tone(Tone::Well),
                t.stroke.bold,
                false,
            ),
            guide_line(
                Arc::from([(0.0, 0.5), (activity.clamp(0.08, 1.0), 0.5)]),
                accent,
                t.stroke.bold,
                false,
            ),
        ]
        .h(t.stroke.bold);

        let item_body = block_of(t, [top_line, activity_bar])
            .align(Align::Stretch)
            .pad((t.space.xxs, t.space.xs));
        let item_skin = if is_armed {
            Skin::control(Emphasis::Ink)
        } else if is_selected {
            Skin::control(Emphasis::Tonal)
        } else {
            Skin::new(Role::Inset)
        };
        mod_rows.push(
            item_skin
                .apply(t, item_body)
                .id(&row_id)
                .control(A11y::new(format!("Global modulator {src}"), "button")),
        );
    }

    let global_section = group(
        t,
        [
            strip_nowrap(
                t,
                [
                    label(t, "GLOBAL MODULATORS")
                        .ty(Type::Caption)
                        .face(Face::Mono)
                        .tone(Tone::Ink)
                        .el(),
                    spacer(),
                    label(t, format!("{}", MOD_SOURCES.len()))
                        .ty(Type::Caption)
                        .face(Face::Mono)
                        .tone(Tone::Dim)
                        .el(),
                ],
            ),
            block_of(t, mod_rows).align(Align::Stretch),
        ],
    );

    // --- Section B: Searchable TARGETS / PARAMETERS ---
    let search_opts = EntryOpts {
        placeholder: "Filter targets...".to_owned(),
        ty: Type::Caption,
        ..EntryOpts::default()
    };
    let search_resp = entry(
        ui,
        t,
        &format!("ed-{part}-mod-tgt-search"),
        &mut studio.target_search,
        &search_opts,
    );
    let query = studio.target_search.trim().to_ascii_lowercase();

    let mut tgt_rows: Vec<El> = Vec::with_capacity(MOD_TARGETS.len());
    for (ti, &tgt) in MOD_TARGETS.iter().enumerate() {
        if !query.is_empty() && !tgt.to_ascii_lowercase().contains(&query) {
            continue;
        }
        let row_id = format!("ed-{part}-mod-sidebar-tgt-{ti}");
        let clicked = activated(ui, &row_id);
        if clicked {
            if let Some(src) = state.mod_drag_source.clone() {
                let depth = initial_depth_for_source(&src, studio);
                for &gid in targets {
                    emit_edit(
                        out,
                        part,
                        0,
                        EditOp::AddModRoute {
                            group: gid,
                            source: src.clone(),
                            target: tgt.to_owned(),
                            depth,
                        },
                    );
                }
                state.mod_drag_source = None;
            } else {
                state.mod_add_tgt_idx = ti;
                state.mod_add_open = true;
            }
        }

        let armed_hover = state.mod_drag_source.is_some() && ui.hovered(&row_id);
        let active_dots: Vec<El> = group_routes
            .iter()
            .filter(|r| !r.bypassed && target_matches(&r.target, tgt))
            .take(4)
            .map(|r| color_dot(t, source_color(t, &r.source)))
            .collect();

        let mut row_items = vec![
            label(t, tgt)
                .ty(Type::Caption)
                .tone(if armed_hover {
                    Tone::OnAccent
                } else {
                    Tone::Ink
                })
                .el()
                .lines(1)
                .grow(1.0)
                .min_w(0),
        ];
        if armed_hover {
            row_items.push(
                label(t, "+ Patch")
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::OnAccent)
                    .el()
                    .shrink(0),
            );
        } else if !active_dots.is_empty() {
            row_items.push(cells(t, active_dots).align(Align::Center).shrink(0));
        } else {
            row_items.push(
                label(t, "mod")
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()
                    .shrink(0),
            );
        }

        let row_el = Skin::control(if armed_hover {
            Emphasis::Ink
        } else {
            Emphasis::Tonal
        })
        .apply(t, strip_nowrap(t, row_items).pad((t.space.xxs, t.space.xs)))
        .id(&row_id)
        .control(A11y::new(format!("Modulation parameter {tgt}"), "button"));
        tgt_rows.push(row_el);
    }

    let targets_hint = if let Some(src) = &state.mod_drag_source {
        format!("Click target to patch {src}")
    } else {
        "Click a modulator above to arm".to_owned()
    };

    let targets_section = group(
        t,
        [
            strip_nowrap(
                t,
                [
                    label(t, "TARGETS / PARAMETERS")
                        .ty(Type::Caption)
                        .face(Face::Mono)
                        .tone(Tone::Ink)
                        .el(),
                    spacer(),
                    label(t, format!("{}", tgt_rows.len()))
                        .ty(Type::Caption)
                        .face(Face::Mono)
                        .tone(Tone::Dim)
                        .el(),
                ],
            ),
            search_resp.el,
            label(t, targets_hint)
                .ty(Type::Caption)
                .tone(if state.mod_drag_source.is_some() {
                    Tone::Accent
                } else {
                    Tone::Dim
                })
                .el(),
            block_of(t, tgt_rows).align(Align::Stretch),
        ],
    );

    inspector(t, [group(t, [global_section, rule(t), targets_section])]).w(t.size.control * 10.5)
}

#[allow(clippy::too_many_arguments)]
fn single_label_knob(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    title: &str,
    val: f64,
    (lo, hi, default): (f64, f64, f64),
    readout: &str,
    reserve_str: &str,
) -> (El, f64, bool) {
    let mut v = EditorVal::new(id, title, val, lo, hi, default, readout);
    let dial_style = KnobStyle {
        captions: false,
        ..KnobStyle::from_tokens(t)
    };
    let dial_el = knob(ui, t, &mut v).style(dial_style).el();
    let meta = block_of(
        t,
        [
            label(t, title).ty(Type::Caption).tone(Tone::Dim).el(),
            label(t, readout)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el()
                .reserve(reserve_str),
        ],
    );
    let el = cells(t, [dial_el, meta]).align(Align::Center);
    (el, v.value, v.changed)
}

fn compact_chip(
    ui: &mut Ui,
    t: &Tokens,
    id: impl Into<Id>,
    text: &str,
    active: bool,
) -> (El, bool) {
    let b = button(ui, t, id, text)
        .label(text)
        .variant(if active {
            Variant::Soft
        } else {
            Variant::Ghost
        })
        .tone(if active { Tone::Accent } else { Tone::Ink });
    let hit = b.clicked();
    (b.el(), hit)
}

fn color_dot(t: &Tokens, color: Color) -> El {
    plate(color, [])
        .size(t.size.dot, t.size.dot)
        .pill()
        .shrink(0)
}

fn mono_dim(t: &Tokens, text: impl Into<String>) -> El {
    label(t, text)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
}

fn source_color(t: &Tokens, source: &str) -> Color {
    let idx = MOD_SOURCES
        .iter()
        .position(|&s| source_matches(source, s))
        .unwrap_or(0);
    t.color.series(u8::try_from(idx % 6).unwrap_or(0))
}

fn source_matches(actual: &str, canonical: &str) -> bool {
    actual.eq_ignore_ascii_case(canonical)
        || actual
            .to_ascii_lowercase()
            .contains(&canonical.to_ascii_lowercase())
}

fn target_matches(actual: &str, canonical: &str) -> bool {
    actual.eq_ignore_ascii_case(canonical)
        || actual
            .to_ascii_lowercase()
            .contains(&canonical.to_ascii_lowercase())
        || canonical
            .to_ascii_lowercase()
            .contains(&actual.to_ascii_lowercase())
}

fn initial_depth_for_source(source: &str, studio: &ModStudioState) -> f32 {
    if source.eq_ignore_ascii_case("LFO 1") {
        studio.lfo_depth.get(&0).copied().unwrap_or(0.5)
    } else if source.eq_ignore_ascii_case("LFO 2") {
        studio.lfo_depth.get(&1).copied().unwrap_or(0.5)
    } else {
        0.5
    }
}

fn source_activity_level(
    source_idx: usize,
    routes: &[&EditorModRoute],
    group_lfos: &[EditorLfo],
    studio: &ModStudioState,
) -> f32 {
    let route_peak = routes.iter().map(|r| r.depth.abs()).fold(0.0f32, f32::max);
    if route_peak > 0.01 {
        return route_peak.clamp(0.12, 1.0);
    }
    if source_idx < group_lfos.len() {
        return studio
            .lfo_depth
            .get(&source_idx)
            .copied()
            .unwrap_or(0.45)
            .clamp(0.12, 1.0);
    }
    0.12
}

/// Evaluates one LFO waveform sample in `[-1.0, 1.0]` for phase `p` in `0.0..1.0`.
fn eval_lfo_wave(wave: usize, p: f32) -> f32 {
    let p = p.rem_euclid(1.0);
    match wave {
        0 => (p * TAU).sin(),
        1 => {
            let q = (p + 0.25).rem_euclid(1.0);
            1.0 - 4.0 * (q - 0.5).abs()
        }
        2 => 2.0 * p - 1.0,
        3 => {
            if p < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        _ => {
            const SH: [f32; 8] = [0.68, -0.44, 0.92, 0.16, -0.82, 0.52, -0.26, 0.76];
            let step = ((p * SH.len() as f32).floor() as usize) % SH.len();
            SH.get(step).copied().unwrap_or(0.0)
        }
    }
}

/// Samples 2 full LFO cycles as `(x, y)` pairs for `ResponsePlotCanvas` (`y=0` top, `y=1` bottom).
fn sample_lfo_plot(wave: usize, phase: f32, depth: f32) -> Vec<(f64, f64)> {
    const N: usize = 96;
    let d = depth.clamp(0.0, 1.0);
    (0..=N)
        .map(|i| {
            let x = i as f32 / N as f32;
            let w = eval_lfo_wave(wave, x * 2.0 + phase);
            let y = (0.5 - 0.42 * d * w).clamp(0.04, 0.96);
            (f64::from(x), f64::from(y))
        })
        .collect()
}

fn lfo_phase_marker_x(phase: f32) -> f32 {
    (0.5 + phase.rem_euclid(1.0) * 0.5).clamp(0.02, 0.98)
}

fn format_time_tick(seconds: f32) -> String {
    if seconds <= 0.0005 {
        "0 ms".to_owned()
    } else if seconds < 1.0 {
        format!("{:.0} ms", seconds * 1000.0)
    } else {
        format!("{seconds:.1} s")
    }
}

fn mpe_to_curve(points: [f32; 5]) -> CurveModel {
    let knots = points
        .into_iter()
        .enumerate()
        .map(|(i, y)| Knot::new(i as f32 * 0.25, y.clamp(0.0, 1.0), SegmentMode::Smooth))
        .collect();
    CurveModel::new(knots, CurveConstraints::envelope())
}

fn sample_mpe_5(model: &CurveModel) -> [f32; 5] {
    [
        model.eval(0.0).clamp(0.0, 1.0),
        model.eval(0.25).clamp(0.0, 1.0),
        model.eval(0.5).clamp(0.0, 1.0),
        model.eval(0.75).clamp(0.0, 1.0),
        model.eval(1.0).clamp(0.0, 1.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfo_waveforms_stay_bounded_and_distinct() {
        for wave in 0..LFO_WAVE_LABELS.len() {
            let pts = sample_lfo_plot(wave, 0.0, 0.75);
            assert_eq!(pts.len(), 97);
            for &(x, y) in &pts {
                assert!((0.0..=1.0).contains(&x), "x out of bounds: {x}");
                assert!((0.04..=0.96).contains(&y), "y out of bounds: {y}");
            }
        }
        // Sine vs Square diverge at x = 1/16 cycle
        let sine_v = eval_lfo_wave(0, 0.0625);
        let sq_v = eval_lfo_wave(3, 0.0625);
        assert!((sq_v - sine_v).abs() > 0.5);
    }

    #[test]
    fn time_ticks_format_ms_and_seconds() {
        assert_eq!(format_time_tick(0.0), "0 ms");
        assert_eq!(format_time_tick(0.25), "250 ms");
        assert_eq!(format_time_tick(2.5), "2.5 s");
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
}
