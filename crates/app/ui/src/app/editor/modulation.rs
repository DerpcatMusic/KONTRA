//! Amplifier AHDSR Envelope, LFO Bank, Live Modulation Matrix (interactive
//! bipolar depth sliders, source/target add/remove, bypass), and MPE curve.

use std::cell::RefCell;
use std::collections::HashMap;

use kontra_design::envelope_curve;
use kontra_protocol::edit::{EditOp, EditScope, EditorGroup, EditorSelection, EditorSnapshot};
use morf::prelude::*;

use super::super::Action;
use super::{drag_tx_id, studio_knob};
use crate::kit::{button, edges, latch, section, select, slider, tab};
use crate::theme::{
    CONTROL, HAIR, NOTCH, SPACE, TIGHT, hairline, raised, secondary, surface, well,
};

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
    /// Per-part UI draft for `+ Add Route` dropdown selections `(source_idx, target_idx, active_lfo)`.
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
    let x = (ms.max(0.0) / hi).clamp(0.0, 1.0);
    f64::from(x.sqrt())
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

/// Interactive AHDSR Amplitude Envelope card (curve + A/H/D/S/R rotary knobs).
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

    let mut a_n = ms_to_norm(env.attack_ms, 5000.0);
    let mut h_n = ms_to_norm(env.hold_ms, 2000.0);
    let mut d_n = ms_to_norm(env.decay_ms, 10_000.0);
    let mut s_n = f64::from(sus);
    let mut r_n = ms_to_norm(env.release_ms, 10_000.0);

    let a_txt = format_ms(env.attack_ms);
    let h_txt = format_ms(env.hold_ms);
    let d_txt = format_ms(env.decay_ms);
    let s_txt = format!("{:.0}%", sus * 100.0);
    let r_txt = format_ms(env.release_ms);

    let ar = studio_knob(
        ui,
        format!("{id_prefix}-a"),
        "Attack",
        &a_txt,
        &mut a_n,
        0.0..=1.0,
        0.0,
    );
    let hr = studio_knob(
        ui,
        format!("{id_prefix}-h"),
        "Hold",
        &h_txt,
        &mut h_n,
        0.0..=1.0,
        0.0,
    );
    let dr = studio_knob(
        ui,
        format!("{id_prefix}-d"),
        "Decay",
        &d_txt,
        &mut d_n,
        0.0..=1.0,
        ms_to_norm(250.0, 10_000.0),
    );
    let sr = studio_knob(
        ui,
        format!("{id_prefix}-s"),
        "Sustain",
        &s_txt,
        &mut s_n,
        0.0..=1.0,
        1.0,
    );
    let rr = studio_knob(
        ui,
        format!("{id_prefix}-r"),
        "Release",
        &r_txt,
        &mut r_n,
        0.0..=1.0,
        ms_to_norm(150.0, 10_000.0),
    );

    if ar.changed || hr.changed || dr.changed || sr.changed || rr.changed {
        let attack_ms = norm_to_ms(a_n, 5000.0);
        let hold_ms = norm_to_ms(h_n, 2000.0);
        let decay_ms = norm_to_ms(d_n, 10_000.0);
        let sustain = s_n.clamp(0.0, 1.0) as f32;
        let release_ms = norm_to_ms(r_n, 10_000.0);
        let targets: Vec<usize> = if edit_all_groups {
            snap.groups.iter().map(|g| g.index).collect()
        } else {
            vec![group.index]
        };
        for g_idx in targets {
            out.push(Action::Edit {
                part,
                tx_id: drag_tx_id(part, 20, g_idx, 0),
                op: EditOp::SetGroupEnvelope {
                    group: g_idx,
                    attack_ms,
                    hold_ms,
                    decay_ms,
                    sustain,
                    release_ms,
                },
            });
        }
    }

    col![
        section("Amplifier AHDSR"),
        graph,
        row![ar.el, hr.el, dr.el, sr.el, rr.el]
            .gap(SPACE)
            .wrap()
            .w(Len::Pct(100.)),
    ]
    .gap(TIGHT)
    .pad(SPACE)
    .fill(surface())
    .stroke(hairline(), HAIR)
    .w(Len::Pct(100.))
}

/// Interactive LFO bank editor for the selected group.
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
        return col![
            section("LFO Modulators"),
            caption("This group has no LFOs configured.").fill(secondary()),
        ]
        .gap(TIGHT)
        .pad(SPACE)
        .fill(surface())
        .stroke(hairline(), HAIR)
        .w(Len::Pct(100.));
    }
    lfo_i = lfo_i.min(group.lfos.len().saturating_sub(1));

    let mut lfo_tabs = Vec::new();
    for l in &group.lfos {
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
        lfo_tabs.push(r.el);
    }

    let Some(lfo) = group.lfos.get(lfo_i) else {
        return col![].w(Len::Pct(100.));
    };
    let wave_sel = usize::from(lfo.wave).min(LFO_WAVES.len() - 1);
    let wave_label = LFO_WAVES.get(wave_sel).copied().unwrap_or("Sine");
    let wave_r = select(
        ui,
        menu,
        &format!("{id_prefix}-wave-{lfo_i}"),
        (wave_label, "LFO waveform"),
        &LFO_WAVES,
        Some(wave_sel),
    );
    let new_wave = wave_r.changed.map_or(lfo.wave, |w| w as u8);

    let mut rate_n = ((lfo.rate_hz.clamp(0.05, 25.0) / 0.05).ln() / (25.0_f32 / 0.05).ln()) as f64;
    let mut fade_n = ms_to_norm(lfo.fade_ms, 5000.0);
    let mut phase_n = f64::from(lfo.phase.clamp(0.0, 1.0));

    let rate_txt = format!("{:.2} Hz", lfo.rate_hz);
    let fade_txt = format_ms(lfo.fade_ms);
    let phase_txt = format!("{:.0}°", lfo.phase * 360.0);

    let rate_r = studio_knob(
        ui,
        format!("{id_prefix}-rate-{lfo_i}"),
        "Rate",
        &rate_txt,
        &mut rate_n,
        0.0..=1.0,
        0.5,
    );
    let fade_r = studio_knob(
        ui,
        format!("{id_prefix}-fade-{lfo_i}"),
        "Fade",
        &fade_txt,
        &mut fade_n,
        0.0..=1.0,
        0.0,
    );
    let phase_r = studio_knob(
        ui,
        format!("{id_prefix}-phase-{lfo_i}"),
        "Phase",
        &phase_txt,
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
        let rate_hz = 0.05 * (25.0_f32 / 0.05).powf(rate_n.clamp(0.0, 1.0) as f32);
        let fade_ms = norm_to_ms(fade_n, 5000.0);
        let phase = phase_n.clamp(0.0, 1.0) as f32;
        let free_clock = if clk_r.changed {
            !lfo.free_clock
        } else {
            lfo.free_clock
        };
        out.push(Action::Edit {
            part,
            tx_id: drag_tx_id(part, 21, group.index, lfo.index),
            op: EditOp::SetGroupLfo {
                group: group.index,
                lfo: lfo.index,
                wave: new_wave,
                rate_hz,
                fade_ms,
                phase,
                free_clock,
            },
        });
    }

    col![
        row![
            section("LFO"),
            row(lfo_tabs).gap(TIGHT),
            spacer(),
            wave_r.el.w(kontra_design::EDITOR_WAVE_PICKER_W).shrink(0),
            clk_r.el,
        ]
        .gap(TIGHT)
        .align(Align::Center)
        .w(Len::Pct(100.)),
        row![rate_r.el, fade_r.el, phase_r.el]
            .gap(SPACE)
            .wrap()
            .w(Len::Pct(100.)),
    ]
    .gap(TIGHT)
    .pad(SPACE)
    .fill(surface())
    .stroke(hairline(), HAIR)
    .w(Len::Pct(100.))
}

/// Interactive Modulation Matrix card with Add Route dropdowns and bipolar depth sliders.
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

    let src_label = MOD_SOURCES.get(src_i).copied().unwrap_or("Velocity");
    let src_r = select(
        ui,
        menu,
        &format!("{id_prefix}-add-src"),
        (src_label, "Modulation source"),
        &MOD_SOURCES,
        Some(src_i),
    );
    if let Some(i) = src_r.changed {
        src_i = i;
        mod_pick_set(part, (src_i, tgt_i, lfo_i));
    }
    let tgt_label = MOD_TARGETS.get(tgt_i).copied().unwrap_or("Filter Cutoff");
    let tgt_r = select(
        ui,
        menu,
        &format!("{id_prefix}-add-tgt"),
        (tgt_label, "Modulation destination"),
        &MOD_TARGETS,
        Some(tgt_i),
    );
    if let Some(i) = tgt_r.changed {
        tgt_i = i;
        mod_pick_set(part, (src_i, tgt_i, lfo_i));
    }
    let add_r = button(ui, format!("{id_prefix}-add-btn"), "+ Add", false);
    if add_r.changed {
        let src_name = MOD_SOURCES.get(src_i).copied().unwrap_or("Velocity");
        let tgt_name = MOD_TARGETS.get(tgt_i).copied().unwrap_or("Filter Cutoff");
        out.push(Action::Edit {
            part,
            tx_id: 0,
            op: EditOp::AddModRoute {
                group: selected_group,
                source: src_name.to_owned(),
                target: tgt_name.to_owned(),
                depth: 0.5,
            },
        });
    }

    let mut rows = vec![
        row![
            section("Modulation Matrix"),
            spacer(),
            src_r.el.w(kontra_design::EDITOR_MOD_SOURCE_W).shrink(0),
            caption("->").fill(secondary()).shrink(0),
            tgt_r.el.w(kontra_design::EDITOR_MOD_TARGET_W).shrink(0),
            add_r.el,
        ]
        .gap(TIGHT)
        .align(Align::Center)
        .wrap()
        .w(Len::Pct(100.)),
    ];

    let routes: Vec<_> = snap
        .mod_routes
        .iter()
        .filter(|r| r.group == selected_group)
        .collect();

    if routes.is_empty() {
        rows.push(
            caption("No modulation routes on this group — pick Source -> Target and click + Add.")
                .fill(secondary())
                .pad(TIGHT),
        );
    } else {
        let mut route_rows = Vec::with_capacity(routes.len());
        for r in &routes {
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
                out.push(Action::Edit {
                    part,
                    tx_id: drag_tx_id(part, 30, r.group, r.index),
                    op: EditOp::SetModRouteDepth {
                        group: r.group,
                        route: r.index,
                        depth: depth as f32,
                    },
                });
            }
            let inv_r = button(ui, format!("{id_prefix}-r-{}-inv", r.index), "±", false);
            if inv_r.changed {
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::SetModRouteDepth {
                        group: r.group,
                        route: r.index,
                        depth: -r.depth,
                    },
                });
            }
            let byp_r = latch(
                ui,
                format!("{id_prefix}-r-{}-byp", r.index),
                if r.bypassed { "Off" } else { "On" },
                "Bypass modulation route",
                !r.bypassed,
            );
            if byp_r.changed {
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::SetModRouteBypass {
                        group: r.group,
                        route: r.index,
                        bypassed: !r.bypassed,
                    },
                });
            }
            let rm_r = button(ui, format!("{id_prefix}-r-{}-rm", r.index), "×", false);
            if rm_r.changed {
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::RemoveModRoute {
                        group: r.group,
                        route: r.index,
                    },
                });
            }
            let pct_txt = format!("{:+.0}%", r.depth * 100.0);
            let origin = if r.script_driven { " · Script" } else { "" };
            route_rows.push(
                row![
                    caption(format!("{} -> {}{origin}", r.source, r.target))
                        .lines(1)
                        .min_w(0)
                        .grow(1.),
                    sld.el,
                    caption(pct_txt)
                        .fill(secondary())
                        .w(kontra_design::EDITOR_PCT_READOUT_W)
                        .shrink(0),
                    inv_r.el,
                    byp_r.el,
                    rm_r.el,
                ]
                .gap(TIGHT)
                .align(Align::Center)
                .pad(edges(NOTCH, SPACE, NOTCH, SPACE))
                .fill(raised())
                .stroke(hairline(), HAIR)
                .w(Len::Pct(100.)),
            );
        }
        let max_list_h = if max_rows <= 6 { 240.0 } else { 420.0 };
        rows.push(
            col(route_rows)
                .gap(TIGHT)
                .w(Len::Pct(100.))
                .max_h(max_list_h)
                .scroll_y()
                .scroll_key((part, selected_group))
                .id(format!("{id_prefix}-routes-scroll")),
        );
    }

    col(rows)
        .gap(TIGHT)
        .pad(SPACE)
        .fill(surface())
        .stroke(hairline(), HAIR)
        .w(Len::Pct(100.))
}

/// Full `Modulation` pillar: Amp AHDSR + LFO Bank + Full Modulation Matrix + MPE Curve.
pub(super) fn view(
    ui: &mut Ui,
    menu: &mut Option<String>,
    snap: &EditorSnapshot,
    part: usize,
    selection: &EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let selected_group = match selection.scope {
        EditScope::Group { group, .. } | EditScope::Zone { group, .. } => group,
        _ => 0,
    };
    let Some(group) = snap
        .groups
        .get(selected_group)
        .or_else(|| snap.groups.first())
    else {
        return col![
            section("Modulation"),
            caption(
                "Load an instrument with groups to edit envelopes, LFOs, and modulation routes."
            )
            .fill(secondary()),
        ]
        .gap(SPACE)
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

    let lin_r = button(ui, format!("ed-{part}-mpe-lin"), "Linear", false);
    if lin_r.changed {
        out.push(Action::Edit {
            part,
            tx_id: 0,
            op: EditOp::SetMpeCurve {
                points: [0.0, 0.25, 0.5, 0.75, 1.0],
            },
        });
    }
    let exp_r = button(ui, format!("ed-{part}-mpe-exp"), "Expressive", false);
    if exp_r.changed {
        out.push(Action::Edit {
            part,
            tx_id: 0,
            op: EditOp::SetMpeCurve {
                points: [0.0, 0.08, 0.25, 0.62, 1.0],
            },
        });
    }
    let soft_r = button(ui, format!("ed-{part}-mpe-soft"), "Soft", false);
    if soft_r.changed {
        out.push(Action::Edit {
            part,
            tx_id: 0,
            op: EditOp::SetMpeCurve {
                points: [0.0, 0.42, 0.70, 0.88, 1.0],
            },
        });
    }
    let mpe_card = row![
        section("MPE Expression Curve"),
        caption(format!(
            "[{:.2}, {:.2}, {:.2}, {:.2}, {:.2}]",
            snap.mpe_curve[0],
            snap.mpe_curve[1],
            snap.mpe_curve[2],
            snap.mpe_curve[3],
            snap.mpe_curve[4],
        ))
        .fill(secondary()),
        spacer(),
        lin_r.el,
        exp_r.el,
        soft_r.el,
    ]
    .gap(TIGHT)
    .align(Align::Center)
    .pad(SPACE)
    .fill(well())
    .stroke(hairline(), HAIR)
    .w(Len::Pct(100.));

    col![env_card, lfo_card, matrix_card, mpe_card]
        .gap(SPACE)
        .w(Len::Pct(100.))
}
