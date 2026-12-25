//! Amplifier AHDSR Envelope, LFO Bank, Live Modulation Matrix, and MPE curve.

use std::cell::RefCell;
use std::collections::HashMap;

use kontra_design::{envelope_curve, kit};
use kontra_protocol::edit::{EditOp, EditorGroup, EditorSelection, EditorSnapshot};
use morf::prelude::*;
use morf_kit::AxisScale;

use super::super::Action;
use super::{drag_tx_id, emit_edit, selected_group, studio_knob, target_groups};
use crate::kit::{
    button, container, dim, edges, htight, htight_wrap, ink_cap, latch, on_raised, section, select,
    slider, tab, vgroup, vtight,
};
use crate::theme::{CONTROL, NOTCH, SPACE, TIGHT};

/// Hz.
const LFO_RATE: AxisScale = AxisScale::log(0.05, 25.0);
const MOD_SOURCES: [&str; 9] = [
    "Velocity",
    "Mod Wheel (CC1)",
    "Aftertouch",
    "LFO 1",
    "LFO 2",
    "Envelope 1",
    "Key Track",
    "Pitch Bend",
    "Slide (CC74)",
];
const MOD_TARGETS: [&str; 8] = [
    "Volume",
    "Pitch",
    "Pan",
    "Filter Cutoff",
    "Filter Reso",
    "Amp Attack",
    "Amp Decay",
    "Amp Release",
];
const LFO_WAVES: [&str; 6] = ["Sine", "Triangle", "Saw", "Ramp", "Square", "Random"];

thread_local! {
    static MOD_PICK: RefCell<HashMap<usize, (usize, usize, usize)>> = RefCell::new(HashMap::new());
}

fn mod_pick_get(part: usize) -> (usize, usize, usize) {
    MOD_PICK.with(|c| *c.borrow().get(&part).unwrap_or(&(0, 3, 0)))
}

fn mod_pick_set(part: usize, v: (usize, usize, usize)) {
    MOD_PICK.with(|c| {
        c.borrow_mut().insert(part, v);
    });
}

fn ms_to_norm(ms: f32, hi: f32) -> f64 {
    f64::from((ms.max(0.0) / hi).clamp(0.0, 1.0).sqrt())
}

fn norm_to_ms(n: f64, hi: f32) -> f32 {
    let x = n.clamp(0.0, 1.0) as f32;
    x * x * hi
}

fn format_ms(ms: f32) -> String {
    if ms >= 1000.0 {
        format!("{:.2} s", ms / 1000.0)
    } else if ms >= 10.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{ms:.1} ms")
    }
}

pub(super) fn amp_env_module(
    ui: &mut Ui,
    snap: &EditorSnapshot,
    part: usize,
    group: &EditorGroup,
    edit_all_groups: bool,
    id_prefix: &str,
    out: &mut Vec<Action>,
) -> El {
    let env = group.envelope;
    let total = (env.attack_ms + env.hold_ms + env.decay_ms + env.release_ms).max(100.0);
    let ax = (env.attack_ms / total * 0.72).clamp(0.02, 0.35);
    let hx = (ax + env.hold_ms / total * 0.72).clamp(ax + 0.01, 0.50);
    let dx = (hx + env.decay_ms / total * 0.72).clamp(hx + 0.04, 0.76);
    let rx = (dx + 0.08 + env.release_ms / total * 0.24).clamp(dx + 0.08, 1.0);
    let sus = env.sustain.clamp(0.0, 1.0);
    let points = [
        (0.0, 0.0),
        (ax, 1.0),
        (hx, 1.0),
        (dx, sus),
        (dx + 0.08, sus),
        (rx, 0.0),
    ];
    let graph = envelope_curve(ui, &format!("{id_prefix}-curve"), &points, CONTROL * 3.0);

    let mut vals = [
        ms_to_norm(env.attack_ms, 5000.0),
        ms_to_norm(env.hold_ms, 2000.0),
        ms_to_norm(env.decay_ms, 10_000.0),
        f64::from(sus),
        ms_to_norm(env.release_ms, 10_000.0),
    ];
    let defs = [
        0.0,
        0.0,
        ms_to_norm(250.0, 10_000.0),
        1.0,
        ms_to_norm(150.0, 10_000.0),
    ];
    let specs = [
        ("a", "Attack", format_ms(env.attack_ms)),
        ("h", "Hold", format_ms(env.hold_ms)),
        ("d", "Decay", format_ms(env.decay_ms)),
        ("s", "Sustain", format!("{:.0}%", sus * 100.0)),
        ("r", "Release", format_ms(env.release_ms)),
    ];
    let mut changed = false;
    let knobs: Vec<El> = specs
        .iter()
        .enumerate()
        .map(|(i, (slug, lbl, text))| {
            let Some(slot) = vals.get_mut(i) else {
                return spacer();
            };
            let def = defs.get(i).copied().unwrap_or(0.0);
            let r = studio_knob(
                ui,
                format!("{id_prefix}-{slug}"),
                lbl,
                text,
                slot,
                0.0..=1.0,
                def,
            );
            changed |= r.changed;
            r.el
        })
        .collect();

    if changed {
        for g_idx in target_groups(snap, edit_all_groups, group.index) {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 20, g_idx, 0),
                EditOp::SetGroupEnvelope {
                    group: g_idx,
                    attack_ms: norm_to_ms(vals[0], 5000.0),
                    hold_ms: norm_to_ms(vals[1], 2000.0),
                    decay_ms: norm_to_ms(vals[2], 10_000.0),
                    sustain: vals[3].clamp(0.0, 1.0) as f32,
                    release_ms: norm_to_ms(vals[4], 10_000.0),
                },
            );
        }
    }
    let t = kit();
    container::card(
        &t,
        [
            section("Amplifier AHDSR"),
            graph,
            container::strip(&t, knobs),
        ],
    )
}

pub(super) fn lfo_module(
    ui: &mut Ui,
    menu: &mut Option<String>,
    part: usize,
    group: &EditorGroup,
    id_prefix: &str,
    out: &mut Vec<Action>,
) -> El {
    let (src_i, tgt_i, mut lfo_i) = mod_pick_get(part);
    if group.lfos.is_empty() {
        return container::card(
            &kit(),
            [
                section("LFO Modulators"),
                dim("This group has no LFOs configured."),
            ],
        );
    }
    lfo_i = lfo_i.min(group.lfos.len().saturating_sub(1));
    let lfo_tabs: Vec<El> = group
        .lfos
        .iter()
        .map(|l| {
            let r = tab(
                ui,
                format!("{id_prefix}-tab-{}", l.index),
                &format!("LFO {}", l.index + 1),
                l.index == lfo_i,
            );
            if r.changed {
                lfo_i = l.index;
                mod_pick_set(part, (src_i, tgt_i, lfo_i));
            }
            r.el
        })
        .collect();

    let Some(lfo) = group.lfos.get(lfo_i) else {
        return col![].w(Len::Pct(100.));
    };
    let wave_sel = usize::from(lfo.wave).min(LFO_WAVES.len() - 1);
    let wave_r = select(
        ui,
        menu,
        &format!("{id_prefix}-wave-{lfo_i}"),
        (
            LFO_WAVES.get(wave_sel).copied().unwrap_or("Sine"),
            "LFO waveform",
        ),
        &LFO_WAVES,
        Some(wave_sel),
    );
    let (mut rate_n, mut fade_n, mut phase_n) = (
        LFO_RATE.place_in(lfo.rate_hz),
        ms_to_norm(lfo.fade_ms, 5000.0),
        f64::from(lfo.phase.clamp(0.0, 1.0)),
    );
    let (rt, ft, pt) = (
        format!("{:.2} Hz", lfo.rate_hz),
        format_ms(lfo.fade_ms),
        format!("{:.0}°", lfo.phase * 360.0),
    );
    let rate_r = studio_knob(
        ui,
        format!("{id_prefix}-rate-{lfo_i}"),
        "Rate",
        &rt,
        &mut rate_n,
        0.0..=1.0,
        0.5,
    );
    let fade_r = studio_knob(
        ui,
        format!("{id_prefix}-fade-{lfo_i}"),
        "Fade",
        &ft,
        &mut fade_n,
        0.0..=1.0,
        0.0,
    );
    let phase_r = studio_knob(
        ui,
        format!("{id_prefix}-phase-{lfo_i}"),
        "Phase",
        &pt,
        &mut phase_n,
        0.0..=1.0,
        0.0,
    );
    let clk_r = latch(
        ui,
        format!("{id_prefix}-clk-{lfo_i}"),
        if lfo.free_clock { "Free" } else { "Voice" },
        "Toggle Free vs Voice-retriggered LFO clock",
        lfo.free_clock,
    );

    if wave_r.changed.is_some()
        || rate_r.changed
        || fade_r.changed
        || phase_r.changed
        || clk_r.changed
    {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 21, group.index, lfo.index),
            EditOp::SetGroupLfo {
                group: group.index,
                lfo: lfo.index,
                wave: wave_r.changed.map_or(lfo.wave, |w| w as u8),
                rate_hz: LFO_RATE.value_in(rate_n) as f32,
                fade_ms: norm_to_ms(fade_n, 5000.0),
                phase: phase_n.clamp(0.0, 1.0) as f32,
                free_clock: lfo.free_clock ^ clk_r.changed,
            },
        );
    }
    let t = kit();
    container::card(
        &t,
        [
            htight([
                section("LFO"),
                htight(lfo_tabs),
                spacer(),
                wave_r.el.w(kontra_design::EDITOR_WAVE_PICKER_W).shrink(0),
                clk_r.el,
            ])
            .w(Len::Pct(100.)),
            container::strip(&t, [rate_r.el, fade_r.el, phase_r.el]),
        ],
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn mod_matrix_module(
    ui: &mut Ui,
    menu: &mut Option<String>,
    snap: &EditorSnapshot,
    part: usize,
    selected_group: usize,
    max_rows: usize,
    id_prefix: &str,
    out: &mut Vec<Action>,
) -> El {
    let (mut src_i, mut tgt_i, lfo_i) = mod_pick_get(part);
    src_i = src_i.min(MOD_SOURCES.len() - 1);
    tgt_i = tgt_i.min(MOD_TARGETS.len() - 1);

    let src_r = select(
        ui,
        menu,
        &format!("{id_prefix}-add-src"),
        (
            MOD_SOURCES.get(src_i).copied().unwrap_or("Velocity"),
            "Modulation source",
        ),
        &MOD_SOURCES,
        Some(src_i),
    );
    if let Some(i) = src_r.changed {
        src_i = i;
        mod_pick_set(part, (src_i, tgt_i, lfo_i));
    }
    let tgt_r = select(
        ui,
        menu,
        &format!("{id_prefix}-add-tgt"),
        (
            MOD_TARGETS.get(tgt_i).copied().unwrap_or("Filter Cutoff"),
            "Modulation destination",
        ),
        &MOD_TARGETS,
        Some(tgt_i),
    );
    if let Some(i) = tgt_r.changed {
        tgt_i = i;
        mod_pick_set(part, (src_i, tgt_i, lfo_i));
    }
    let add_r = button(ui, format!("{id_prefix}-add-btn"), "+ Add", false);
    if add_r.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::AddModRoute {
                group: selected_group,
                source: MOD_SOURCES
                    .get(src_i)
                    .copied()
                    .unwrap_or("Velocity")
                    .to_owned(),
                target: MOD_TARGETS
                    .get(tgt_i)
                    .copied()
                    .unwrap_or("Filter Cutoff")
                    .to_owned(),
                depth: 0.5,
            },
        );
    }

    let mut rows = vec![
        htight_wrap([
            section("Modulation Matrix"),
            spacer(),
            src_r.el.w(kontra_design::EDITOR_MOD_SOURCE_W).shrink(0),
            dim("->").shrink(0),
            tgt_r.el.w(kontra_design::EDITOR_MOD_TARGET_W).shrink(0),
            add_r.el,
        ])
        .w(Len::Pct(100.)),
    ];

    let routes: Vec<_> = snap
        .mod_routes
        .iter()
        .filter(|r| r.group == selected_group)
        .collect();
    if routes.is_empty() {
        rows.push(
            dim("No modulation routes on this group — pick Source -> Target and click + Add.")
                .pad(TIGHT),
        );
    } else {
        let route_rows: Vec<El> = routes
            .iter()
            .map(|r| {
                let mut depth = f64::from(r.depth.clamp(-1.0, 1.0));
                let sld = slider(
                    ui,
                    format!("{id_prefix}-r-{}-depth", r.index),
                    "Modulation depth",
                    &mut depth,
                    -1.0..=1.0,
                    0.0,
                    (110.0, CONTROL * 0.72),
                );
                if sld.changed {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 30, r.group, r.index),
                        EditOp::SetModRouteDepth {
                            group: r.group,
                            route: r.index,
                            depth: depth as f32,
                        },
                    );
                }
                let inv_r = button(ui, format!("{id_prefix}-r-{}-inv", r.index), "±", false);
                if inv_r.changed {
                    emit_edit(
                        out,
                        part,
                        0,
                        EditOp::SetModRouteDepth {
                            group: r.group,
                            route: r.index,
                            depth: -r.depth,
                        },
                    );
                }
                let byp_r = latch(
                    ui,
                    format!("{id_prefix}-r-{}-byp", r.index),
                    if r.bypassed { "Off" } else { "On" },
                    "Bypass modulation route",
                    !r.bypassed,
                );
                if byp_r.changed {
                    emit_edit(
                        out,
                        part,
                        0,
                        EditOp::SetModRouteBypass {
                            group: r.group,
                            route: r.index,
                            bypassed: !r.bypassed,
                        },
                    );
                }
                let rm_r = button(ui, format!("{id_prefix}-r-{}-rm", r.index), "×", false);
                if rm_r.changed {
                    emit_edit(
                        out,
                        part,
                        0,
                        EditOp::RemoveModRoute {
                            group: r.group,
                            route: r.index,
                        },
                    );
                }
                let origin = if r.script_driven { " · Script" } else { "" };
                on_raised(
                    htight([
                        ink_cap(format!("{} -> {}{origin}", r.source, r.target))
                            .lines(1)
                            .min_w(0)
                            .grow(1.),
                        sld.el,
                        dim(format!("{:+.0}%", r.depth * 100.0))
                            .w(kontra_design::EDITOR_PCT_READOUT_W)
                            .shrink(0),
                        inv_r.el,
                        byp_r.el,
                        rm_r.el,
                    ])
                    .pad(edges(NOTCH, SPACE, NOTCH, SPACE)),
                )
            })
            .collect();
        rows.push(
            vtight(route_rows)
                .w(Len::Pct(100.))
                .max_h(if max_rows <= 6 { 240.0 } else { 420.0 })
                .scroll_y()
                .scroll_key((part, selected_group))
                .id(format!("{id_prefix}-routes-scroll")),
        );
    }
    container::card(&kit(), rows)
}

pub(super) fn view(
    ui: &mut Ui,
    menu: &mut Option<String>,
    snap: &EditorSnapshot,
    part: usize,
    selection: &EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let grp = selected_group(selection);
    let Some(group) = snap.groups.get(grp).or_else(|| snap.groups.first()) else {
        return vgroup([
            section("Modulation"),
            dim("Load an instrument with groups to edit envelopes, LFOs, and modulation routes."),
        ])
        .pad(SPACE)
        .w(Len::Pct(100.));
    };

    let env_card = amp_env_module(
        ui,
        snap,
        part,
        group,
        selection.edit_all_groups,
        &format!("ed-{part}-mod-env-{}", group.index),
        out,
    );
    let lfo_card = lfo_module(
        ui,
        menu,
        part,
        group,
        &format!("ed-{part}-mod-lfo-{}", group.index),
        out,
    );
    let matrix_card = mod_matrix_module(
        ui,
        menu,
        snap,
        part,
        group.index,
        24,
        &format!("ed-{part}-mod-mtx-{}", group.index),
        out,
    );

    let mpe_btns: Vec<El> = [
        ("lin", "Linear", [0.0, 0.25, 0.5, 0.75, 1.0]),
        ("exp", "Expressive", [0.0, 0.08, 0.25, 0.62, 1.0]),
        ("soft", "Soft", [0.0, 0.42, 0.70, 0.88, 1.0]),
    ]
    .into_iter()
    .map(|(slug, lbl, points)| {
        let r = button(ui, format!("ed-{part}-mpe-{slug}"), lbl, false);
        if r.changed {
            emit_edit(out, part, 0, EditOp::SetMpeCurve { points });
        }
        r.el
    })
    .collect();
    let mut mpe_row = vec![
        section("MPE Expression Curve"),
        dim(format!(
            "[{:.2}, {:.2}, {:.2}, {:.2}, {:.2}]",
            snap.mpe_curve[0],
            snap.mpe_curve[1],
            snap.mpe_curve[2],
            snap.mpe_curve[3],
            snap.mpe_curve[4],
        )),
        spacer(),
    ];
    mpe_row.extend(mpe_btns);
    vgroup([
        env_card,
        lfo_card,
        matrix_card,
        container::well(&kit(), [htight(mpe_row)]),
    ])
}
