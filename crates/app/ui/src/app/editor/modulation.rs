//! Dual-Mode Modulation Matrix:
//! - Drag-source-pill -> Target connect flow with live `morf_kit_mod::cable_overlay`
//! - Click-`+` quick Add-Route flow (`EditOp::AddModRoute`)
//! - Live `morf_kit_mod::mod_inspector_row` rows (uni/bipolar toggle, mode toggle,
//!   bypass `SetModRouteBypass`, delete `RemoveModRoute`, depth slider `SetModRouteDepth`,
//!   rate & scope badges)
//! - Inline MPE / Shaper Curve editor via `morf_kit_curve::CurveSurface` (`EditOp::SetMpeCurve`).

use std::sync::Arc;

use kontra_protocol::edit::{EditOp, EditorSelection, EditorSnapshot};
use morf::geometry::{Point, Rect as GeomRect};
use morf::prelude::*;
use morf_kit::container::{bar, card, field_row, group, section, strip, strip_nowrap, well};
use morf_kit::{Face, Role, Skin, Tokens, Tone, Type, activated, label};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, PointSpec, SegmentMode};
use morf_kit_data::curve_filled;
use morf_kit_mod::{
    CablePreview, CableVisual, ModInspectorAction, ModMode, ModPolarity, ModRouteId,
    RouteInspectorRow, cable_overlay, format_depth_percent, mod_inspector_row,
};

use super::super::Action;
use super::widgets::{
    EditorVal, WorkbenchUiState, drag_tx_id, emit_edit, kit_btn_ghost, kit_btn_primary, kit_slider,
    selected_group, target_groups,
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
    let group_routes: Vec<_> = snap.mod_routes.iter().filter(|r| r.group == grp).collect();

    // --- 1. Dual-Mode Routing Header (+ Add Route panel + Drag-Source -> Target Patchbay) ---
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

    let mut top_items: Vec<El> = vec![bar(
        t,
        [label(
            t,
            format!(
                "Modulation Matrix · Group {} ({} routes)",
                grp + 1,
                group_routes.len()
            ),
        )
        .ty(Type::Title)
        .tone(Tone::Ink)
        .el()],
        [toggle_add_el],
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
        top_items.push(card(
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

    // --- 2. Drag-Source-Pill Patchbay + Live `morf_kit_mod::cable_overlay` ---
    let patchbay_id = format!("ed-{part}-mod-patchbay");
    let patch_origin = ui.rect(&patchbay_id);
    let mut source_pills: Vec<El> = Vec::with_capacity(MOD_SOURCES.len());
    for (si, &src) in MOD_SOURCES.iter().enumerate() {
        let sid = format!("ed-{part}-mod-src-pill-{si}");
        if ui.active(&sid) || activated(ui, &sid) {
            state.mod_drag_source = Some(src.to_owned());
        }
        let is_armed = state.mod_drag_source.as_deref() == Some(src);
        let pill = Skin::new(if is_armed { Role::Control } else { Role::Group })
            .apply(
                t,
                strip_nowrap(
                    t,
                    [
                        label(t, src)
                            .ty(Type::Caption)
                            .tone(if is_armed { Tone::Accent } else { Tone::Ink })
                            .el(),
                        label(t, source_rate_badge(src))
                            .ty(Type::Caption)
                            .face(Face::Mono)
                            .tone(Tone::Dim)
                            .el(),
                    ],
                ),
            )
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
            for &gid in &targets {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::AddModRoute {
                        group: gid,
                        source: src.clone(),
                        target: tgt.to_owned(),
                        depth: 0.5,
                    },
                );
            }
        }
        let pill = Skin::new(if is_hov && state.mod_drag_source.is_some() {
            Role::Control
        } else {
            Role::Group
        })
        .apply(
            t,
            label(t, tgt)
                .ty(Type::Caption)
                .tone(if is_hov && state.mod_drag_source.is_some() {
                    Tone::Accent
                } else {
                    Tone::Ink
                })
                .el(),
        )
        .id(&tid)
        .control(A11y::new(format!("Modulation target {tgt}"), "button"));
        target_pills.push(pill);
    }

    // Cancel armed drag on Escape
    if ui.key_down(Key::Escape) {
        state.mod_drag_source = None;
    }

    // Compute live cables + in-flight preview cable inside patchbay coordinates
    let mut cables: Vec<CableVisual> = Vec::new();
    if let Some(origin) = patch_origin {
        for r in &group_routes {
            let src_i = MOD_SOURCES
                .iter()
                .position(|&s| r.source.eq_ignore_ascii_case(s) || r.source.contains(s));
            let tgt_i = MOD_TARGETS
                .iter()
                .position(|&tg| r.target.eq_ignore_ascii_case(tg) || r.target.contains(tg));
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
        Some(src) => format!("Routing {src} — click or release over any target pill (Esc cancels)"),
        None => "Click or drag any source pill onto a target pill to patch a live route".to_owned(),
    };

    let patchbay = section(
        t,
        patch_hint,
        [stack![
            card(
                t,
                [
                    group(
                        t,
                        [
                            label(t, "Sources").ty(Type::Caption).tone(Tone::Dim).el(),
                            strip(t, source_pills),
                        ],
                    ),
                    group(
                        t,
                        [
                            label(t, "Targets").ty(Type::Caption).tone(Tone::Dim).el(),
                            strip(t, target_pills),
                        ],
                    ),
                ],
            ),
            cable_overlay(t, &cables, preview),
        ]
        .id(&patchbay_id)],
    );
    top_items.push(patchbay);

    // --- 3. Live `morf_kit_mod::mod_inspector_row` Route List ---
    let mut route_rows: Vec<El> = Vec::with_capacity(group_routes.len());
    for r in &group_routes {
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
        let route_id = ModRouteId(r.index as u64);
        let spec = RouteInspectorRow {
            id: route_id,
            source_label: r.source.clone(),
            target_label: r.target.clone(),
            depth: r.depth,
            depth_text: depth_text.clone(),
            polarity: pol,
            mode,
            has_remap: state.mod_selected_route == Some(r.index),
            solo: false,
            bypassed: r.bypassed,
            audible: !r.bypassed,
            selected: state.mod_selected_route == Some(r.index),
            auditioning: false,
            accent_slot: Some(u8::try_from(r.index % 6).unwrap_or(0)),
        };

        let (insp_el, actions) = mod_inspector_row(ui, t, &spec);
        for act in actions {
            match act {
                ModInspectorAction::Select(_) | ModInspectorAction::EditRemap(_) => {
                    state.mod_selected_route = Some(r.index);
                }
                ModInspectorAction::TogglePolarity(_) => {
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
                ModInspectorAction::ToggleMode(_) => {
                    let next = match mode {
                        ModMode::Add => ModMode::Multiply,
                        ModMode::Multiply => ModMode::Add,
                    };
                    state.mod_route_mode.insert(r.index, next);
                }
                ModInspectorAction::ToggleBypass(_) => {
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
                ModInspectorAction::Delete(_) => {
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
                ModInspectorAction::ToggleSolo(_) => {}
                _ => {}
            }
        }

        let (min_d, max_d) = match pol {
            ModPolarity::Bipolar => (-1.0, 1.0),
            ModPolarity::Unipolar => (0.0, 1.0),
        };
        let mut depth_v = EditorVal::new(
            format!("ed-{part}-mod-r-{}-depth", r.index),
            format!("{} to {} depth", r.source, r.target),
            f64::from(r.depth),
            min_d,
            max_d,
            0.0,
            &depth_text,
        )
        .bipolar(pol == ModPolarity::Bipolar);
        let depth_el = kit_slider(ui, t, &mut depth_v, "Depth", &depth_text, None);
        if depth_v.changed {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 31, grp, r.index),
                EditOp::SetModRouteDepth {
                    group: grp,
                    route: r.index,
                    depth: depth_v.value as f32,
                },
            );
        }

        let scope_badge = if r.script_driven {
            "Script · Voice"
        } else {
            source_scope_badge(&r.source)
        };
        let badges = strip_nowrap(
            t,
            [
                label(t, source_rate_badge(&r.source))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el(),
                label(t, scope_badge)
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(if r.script_driven {
                        Tone::Warning
                    } else {
                        Tone::Dim
                    })
                    .el(),
            ],
        );

        route_rows.push(card(t, [insp_el, bar(t, [depth_el], [badges])]));
    }

    let routes_section = if route_rows.is_empty() {
        section(
            t,
            "Active Routes (0)",
            [well(
                t,
                [label(
                    t,
                    "No routes yet — drag a source pill onto a target pill or click + Add Route.",
                )
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el()],
            )],
        )
    } else {
        section(
            t,
            format!("Active Routes ({})", route_rows.len()),
            [group(t, route_rows)
                .max_h(t.size.control * 10.0)
                .scroll_y()
                .id(format!("ed-{part}-mod-routes-scroll"))],
        )
    };
    top_items.push(routes_section);

    // --- 4. Inline Modulation / MPE Shaper Curve (`morf_kit_curve::CurveSurface`) ---
    top_items.push(shaper_curve_section(ui, t, snap, part, state, out));

    group(t, top_items)
}

fn shaper_curve_section(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    if !state.mod_shaper_init && !state.mod_shaper_surface.state.is_dragging() {
        state.mod_shaper_model = mpe_to_curve(snap.mpe_curve);
        state.mod_shaper_init = true;
    }

    let curve_id = format!("ed-{part}-mod-shaper-curve");
    let place = ui.rect(&curve_id).and_then(|rect| {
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

    let pts: Arc<[(f32, f32)]> = Arc::from(
        (0..=64)
            .map(|i| {
                let x = i as f32 / 64.0;
                (x, state.mod_shaper_model.eval(x).clamp(0.0, 1.0))
            })
            .collect::<Vec<_>>(),
    );

    section(
        t,
        "Response Shaper & MPE Expression Curve",
        [card(
            t,
            [
                bar(
                    t,
                    [
                        label(t, "Drag curve points to shape modulation / MPE transfer")
                            .ty(Type::Caption)
                            .tone(Tone::Dim)
                            .el(),
                    ],
                    [lin_el, exp_el, scurve_el],
                ),
                well(
                    t,
                    [curve_filled(t, pts, Tone::Accent, t.stroke.regular, 0.22)
                        .h(t.size.control * 4.0)
                        .id(&curve_id)
                        .control(A11y::new("Modulation transfer shaper curve", "slider"))],
                ),
            ],
        )],
    )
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

fn source_rate_badge(source: &str) -> &'static str {
    let lower = source.to_ascii_lowercase();
    if lower.contains("lfo") || lower.contains("env") {
        "Audio"
    } else if lower.contains("vel") || lower.contains("key") {
        "Note"
    } else {
        "Control"
    }
}

fn source_scope_badge(source: &str) -> &'static str {
    let lower = source.to_ascii_lowercase();
    if lower.contains("cc") || lower.contains("wheel") || lower.contains("aftertouch") {
        "Global"
    } else {
        "Per-Voice"
    }
}
