//! Signal Flow Workbench:
//! - Instrument Master Mix (`SetInstrumentMix`)
//! - Group / Source controls (`SetGroupGainPanTune`, `SetGroupSource`, bus selector, M/S/Purge)
//! - Amp AHDSR + interactive `morf_kit_curve::CurveSurface` envelope editor (`SetGroupEnvelope`)
//! - LFO modulator panel (`AddLfo`, `RemoveLfo`, `SetGroupLfo` with rate/shape/sync/fade)
//! - Embedded Group Insert FX strip + compact Modulation summary (preserving regression IDs).

use std::sync::Arc;

use kontra_protocol::edit::{EditOp, EditorEnvelope, EditorGroup, EditorSelection, EditorSnapshot};
use morf::geometry::{Point, Rect as GeomRect};
use morf::prelude::*;
use morf_kit::container::{bar, card, field_row, group, section, strip, strip_nowrap, well};
use morf_kit::{Face, Tokens, Tone, Type, label};
use morf_kit_controls::{ToggleStyle, segmented};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, PointSpec, SegmentMode};
use morf_kit_data::{curve, curve_filled};

use super::super::Action;
use super::fx_chain;
use super::widgets::{
    EditorVal, WorkbenchUiState, drag_tx_id, emit_edit, hash_val, kit_btn_danger, kit_btn_soft,
    kit_knob, kit_mix_knobs, kit_slider, kit_toggle, mod_delta_for_target, selected_group,
    target_groups,
};

const LFO_WAVES: [&str; 5] = ["Sine", "Triangle", "Saw", "Square", "Random"];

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
    let grp_idx = selected_group(selection);
    let active_group = snap
        .groups
        .iter()
        .find(|g| g.index == grp_idx)
        .or_else(|| snap.groups.first());

    let mut sections: Vec<El> = Vec::new();

    // --- 1. Instrument Master Strip ---
    let mut inst_mix = [
        f64::from(snap.instrument_volume_db),
        f64::from(snap.instrument_pan),
        f64::from(snap.instrument_tune_semitones),
    ];
    let (inst_changed, inst_knobs) = kit_mix_knobs(
        ui,
        t,
        &format!("ed-{part}-sf-inst"),
        ["Master Vol", "Master Pan", "Master Tune"],
        &mut inst_mix,
        [None, None, None],
    );
    if inst_changed {
        emit_edit(
            out,
            part,
            drag_tx_id(part, 1, 0, 0),
            EditOp::SetInstrumentMix {
                volume_db: inst_mix[0] as f32,
                pan: inst_mix[1] as f32,
                tune_semitones: inst_mix[2] as f32,
            },
        );
    }
    sections.push(section(
        t,
        format!(
            "Instrument Master · {} ({} voices)",
            if snap.library_name.is_empty() {
                "Patch"
            } else {
                snap.library_name.as_str()
            },
            snap.active_voices
        ),
        [card(t, [inst_knobs])],
    ));

    // --- 2. Group & Source Module ---
    let Some(g) = active_group else {
        sections.push(card(
            t,
            [label(
                t,
                "No groups in patch — click + Group in the Structure Tree.",
            )
            .ty(Type::Body)
            .tone(Tone::Dim)
            .el()],
        ));
        return group(t, sections);
    };

    let targets = target_groups(snap, selection.edit_all_groups, g.index);
    sections.push(group_source_section(ui, t, snap, part, g, &targets, out));

    // --- 3. Amp AHDSR + Interactive CurveSurface ---
    sections.push(amp_envelope_section(
        ui, t, snap, part, g, &targets, state, out,
    ));

    // --- 4. LFO Modulators ---
    sections.push(lfo_section(ui, t, part, g, &targets, out));

    // --- 5. Group Insert FX Strip (preserves `ed-{part}-sf-grpfx-{grp}-slot-{slot}`) ---
    let fx_el = fx_chain::group_fx_strip(
        ui,
        t,
        snap,
        part,
        g.index,
        &mut selection.group_fx_slot,
        state,
        out,
    );
    sections.push(section(
        t,
        format!("Group {} Insert FX", g.index + 1),
        [fx_el],
    ));

    // --- 6. Compact Modulation Matrix Summary (preserves `ed-{part}-sf-mtx-{grp}-r-{idx}-depth`) ---
    sections.push(compact_mod_summary(ui, t, snap, part, g.index, out));

    group(t, sections)
}

fn group_source_section(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    g: &EditorGroup,
    targets: &[usize],
    out: &mut Vec<Action>,
) -> El {
    let mut mix = [
        f64::from(g.volume_db),
        f64::from(g.pan),
        f64::from(g.tune_semitones),
    ];
    let (mix_changed, mix_el) = kit_mix_knobs(
        ui,
        t,
        &format!("ed-{part}-sf-grp-{}", g.index),
        ["Group Vol", "Group Pan", "Group Tune"],
        &mut mix,
        [
            mod_delta_for_target(snap, g.index, "vol"),
            mod_delta_for_target(snap, g.index, "pan"),
            mod_delta_for_target(snap, g.index, "pitch")
                .or_else(|| mod_delta_for_target(snap, g.index, "tune")),
        ],
    );
    if mix_changed {
        for &gid in targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 2, gid, 0),
                EditOp::SetGroupGainPanTune {
                    group: gid,
                    volume_db: mix[0] as f32,
                    pan: mix[1] as f32,
                    tune_semitones: mix[2] as f32,
                },
            );
        }
    }

    let mut kt_v = EditorVal::new(
        format!("ed-{part}-sf-grp-{}-kt", g.index),
        "Keytrack",
        f64::from(g.keytrack),
        0.0,
        2.0,
        1.0,
        format!("{:.0}%", g.keytrack * 100.0),
    );
    let mut spd_v = EditorVal::new(
        format!("ed-{part}-sf-grp-{}-spd", g.index),
        "Speed",
        f64::from(g.speed),
        0.25,
        4.0,
        1.0,
        format!("{:.2}×", g.speed),
    );
    let kt_el = kit_knob(
        ui,
        t,
        &mut kt_v,
        "Keytrack",
        &format!("{:.0}%", g.keytrack * 100.0),
        None,
    );
    let spd_el = kit_knob(
        ui,
        t,
        &mut spd_v,
        "Speed",
        &format!("{:.2}×", g.speed),
        mod_delta_for_target(snap, g.index, "speed"),
    );

    let bus_names: Vec<String> = if snap.buses.is_empty() {
        vec!["Main Bus".to_owned()]
    } else {
        snap.buses.iter().map(|b| b.name.clone()).collect()
    };
    let bus_refs: Vec<&str> = bus_names.iter().map(String::as_str).collect();
    let mut bus_sel = g.bus.min(bus_refs.len().saturating_sub(1));
    let bus_r = morf_kit_overlay::select(
        ui,
        t,
        &format!("ed-{part}-sf-grp-{}-bus", g.index),
        &mut bus_sel,
        &bus_refs,
    );

    if kt_v.changed || spd_v.changed || bus_r.changed {
        for &gid in targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 3, gid, 0),
                EditOp::SetGroupSource {
                    group: gid,
                    keytrack: kt_v.value as f32,
                    speed: spd_v.value as f32,
                    bus: bus_sel,
                },
            );
        }
    }

    let (mute_el, mute_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-sf-grp-{}-m", g.index),
        "Mute",
        g.muted,
        ToggleStyle::latch(Tone::Warning),
    );
    if mute_hit {
        for &gid in targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupMute {
                    group: gid,
                    muted: !g.muted,
                },
            );
        }
    }
    let (solo_el, solo_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-sf-grp-{}-s", g.index),
        "Solo",
        g.solo,
        ToggleStyle::latch(Tone::Accent),
    );
    if solo_hit {
        for &gid in targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupSolo {
                    group: gid,
                    solo: !g.solo,
                },
            );
        }
    }
    let (purge_el, purge_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-sf-grp-{}-p", g.index),
        "Purge",
        g.purged,
        ToggleStyle::neutral(),
    );
    if purge_hit {
        for &gid in targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupPurged {
                    group: gid,
                    purged: !g.purged,
                },
            );
        }
    }

    let title = format!(
        "Group {} · {} ({} · {}z · {})",
        g.index + 1,
        g.name,
        if g.source_mode.is_empty() {
            "Sampler"
        } else {
            g.source_mode.as_str()
        },
        g.zone_count,
        if g.start_rule_summary.is_empty() {
            "Always"
        } else {
            g.start_rule_summary.as_str()
        }
    );

    section(
        t,
        title,
        [card(
            t,
            [bar(
                t,
                [strip(t, [mix_el, kt_el, spd_el])],
                [group(
                    t,
                    [
                        field_row(t, "Bus", bus_r.el),
                        strip_nowrap(t, [mute_el, solo_el, purge_el]),
                    ],
                )],
            )],
        )],
    )
}

#[allow(clippy::too_many_arguments)]
fn amp_envelope_section(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    g: &EditorGroup,
    targets: &[usize],
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let env = g.envelope;
    let env_key = hash_val(&(
        g.index,
        env.attack_ms.to_bits(),
        env.hold_ms.to_bits(),
        env.decay_ms.to_bits(),
        env.sustain.to_bits(),
        env.release_ms.to_bits(),
    ));
    if state.amp_env_hash != env_key && !state.amp_env_surface.state.is_dragging() {
        state.amp_env_model = env_to_curve(env);
        state.amp_env_hash = env_key;
    }

    let curve_id = format!("ed-{part}-sf-env-curve-{}", g.index);
    let place = ui.rect(&curve_id).and_then(|rect| {
        ui.last_pointer().map(|p| {
            (
                Point::new(p.x - rect.x, p.y - rect.y),
                GeomRect::new(0.0, 0.0, rect.w, rect.h),
            )
        })
    });
    let edited = state.amp_env_surface.points(
        ui,
        &curve_id,
        &mut state.amp_env_model,
        place,
        PointSpec {
            mode: SegmentMode::Smooth,
            step: [0.02, 0.02],
            next_mode: None,
        },
    );

    let pts: Arc<[(f32, f32)]> = Arc::from(
        (0..=64)
            .map(|i| {
                let x = i as f32 / 64.0;
                (x, state.amp_env_model.eval(x).clamp(0.0, 1.0))
            })
            .collect::<Vec<_>>(),
    );
    let env_plot = well(
        t,
        [curve_filled(t, pts, Tone::Accent, t.stroke.regular, 0.24)
            .h(t.size.control * 4.0)
            .id(&curve_id)
            .control(A11y::new("Amplitude AHDSR envelope curve", "slider"))],
    );

    let mut a_v = EditorVal::new(
        format!("ed-{part}-sf-env-{}-a", g.index),
        "Attack",
        f64::from(env.attack_ms),
        0.0,
        5000.0,
        5.0,
        format!("{:.0} ms", env.attack_ms),
    );
    let mut h_v = EditorVal::new(
        format!("ed-{part}-sf-env-{}-h", g.index),
        "Hold",
        f64::from(env.hold_ms),
        0.0,
        2000.0,
        0.0,
        format!("{:.0} ms", env.hold_ms),
    );
    let mut d_v = EditorVal::new(
        format!("ed-{part}-sf-env-{}-d", g.index),
        "Decay",
        f64::from(env.decay_ms),
        1.0,
        5000.0,
        250.0,
        format!("{:.0} ms", env.decay_ms),
    );
    let mut s_v = EditorVal::new(
        format!("ed-{part}-sf-env-{}-s", g.index),
        "Sustain",
        f64::from(env.sustain),
        0.0,
        1.0,
        1.0,
        format!("{:.0}%", env.sustain * 100.0),
    );
    let mut r_v = EditorVal::new(
        format!("ed-{part}-sf-env-{}-r", g.index),
        "Release",
        f64::from(env.release_ms),
        1.0,
        8000.0,
        150.0,
        format!("{:.0} ms", env.release_ms),
    );

    let a_el = kit_knob(
        ui,
        t,
        &mut a_v,
        "Attack",
        &format!("{:.0} ms", env.attack_ms),
        mod_delta_for_target(snap, g.index, "attack"),
    );
    let h_el = kit_knob(
        ui,
        t,
        &mut h_v,
        "Hold",
        &format!("{:.0} ms", env.hold_ms),
        None,
    );
    let d_el = kit_knob(
        ui,
        t,
        &mut d_v,
        "Decay",
        &format!("{:.0} ms", env.decay_ms),
        mod_delta_for_target(snap, g.index, "decay"),
    );
    let s_el = kit_knob(
        ui,
        t,
        &mut s_v,
        "Sustain",
        &format!("{:.0}%", env.sustain * 100.0),
        None,
    );
    let r_el = kit_knob(
        ui,
        t,
        &mut r_v,
        "Release",
        &format!("{:.0} ms", env.release_ms),
        mod_delta_for_target(snap, g.index, "release"),
    );

    if edited.changed {
        let next = curve_to_env(&state.amp_env_model, env);
        for &gid in targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 4, gid, 1),
                EditOp::SetGroupEnvelope {
                    group: gid,
                    attack_ms: next.attack_ms,
                    hold_ms: next.hold_ms,
                    decay_ms: next.decay_ms,
                    sustain: next.sustain,
                    release_ms: next.release_ms,
                },
            );
        }
    } else if a_v.changed || h_v.changed || d_v.changed || s_v.changed || r_v.changed {
        for &gid in targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 4, gid, 0),
                EditOp::SetGroupEnvelope {
                    group: gid,
                    attack_ms: a_v.value as f32,
                    hold_ms: h_v.value as f32,
                    decay_ms: d_v.value as f32,
                    sustain: s_v.value as f32,
                    release_ms: r_v.value as f32,
                },
            );
        }
    }

    section(
        t,
        "Amp AHDSR Envelope",
        [card(
            t,
            [env_plot, strip(t, [a_el, h_el, d_el, s_el, r_el])],
        )],
    )
}

fn env_to_curve(env: EditorEnvelope) -> CurveModel {
    let a = (env.attack_ms / 5000.0).clamp(0.01, 0.25);
    let h = (env.hold_ms / 2000.0).clamp(0.0, 0.18);
    let d = (env.decay_ms / 5000.0).clamp(0.02, 0.25);
    let r = (env.release_ms / 8000.0).clamp(0.05, 0.30);
    let x1 = a;
    let x2 = (x1 + h).min(0.45);
    let x3 = (x2 + d).min(0.70);
    let x4 = (1.0 - r).max(x3 + 0.05);
    CurveModel::new(
        vec![
            Knot::new(0.0, 0.0, SegmentMode::Smooth),
            Knot::new(x1, 1.0, SegmentMode::Smooth),
            Knot::new(x2, 1.0, SegmentMode::Smooth),
            Knot::new(x3, env.sustain.clamp(0.0, 1.0), SegmentMode::Smooth),
            Knot::new(x4, env.sustain.clamp(0.0, 1.0), SegmentMode::Smooth),
            Knot::new(1.0, 0.0, SegmentMode::Smooth),
        ],
        CurveConstraints::envelope(),
    )
}

fn curve_to_env(model: &CurveModel, fallback: EditorEnvelope) -> EditorEnvelope {
    let ks = model.knots();
    if ks.len() < 4 {
        return fallback;
    }
    let x1 = ks.get(1).map_or(0.05, |k| k.x);
    let x2 = ks.get(2).map_or(x1, |k| k.x);
    let k3 = ks.get(3);
    let x3 = k3.map_or(x2 + 0.1, |k| k.x);
    let sustain = k3.map_or(fallback.sustain, |k| k.y.clamp(0.0, 1.0));
    let x4 = ks.get(ks.len().saturating_sub(2)).map_or(0.85, |k| k.x);
    EditorEnvelope {
        attack_ms: (x1 * 5000.0).clamp(0.0, 5000.0),
        hold_ms: ((x2 - x1).max(0.0) * 2000.0).clamp(0.0, 2000.0),
        decay_ms: ((x3 - x2).max(0.001) * 5000.0).clamp(1.0, 5000.0),
        sustain,
        release_ms: ((1.0 - x4).max(0.001) * 8000.0).clamp(1.0, 8000.0),
    }
}

fn lfo_section(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    g: &EditorGroup,
    targets: &[usize],
    out: &mut Vec<Action>,
) -> El {
    let (add_el, add_hit) = kit_btn_soft(
        ui,
        t,
        format!("ed-{part}-sf-lfo-add-{}", g.index),
        "+ Add LFO",
    );
    if add_hit {
        for &gid in targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::AddLfo {
                    group: gid,
                    wave: 0,
                    rate_hz: 2.0,
                },
            );
        }
    }

    let mut rows: Vec<El> = vec![bar(
        t,
        [label(t, format!("LFO Modulators ({})", g.lfos.len()))
            .ty(Type::Label)
            .tone(Tone::Ink)
            .el()],
        [add_el],
    )];

    if g.lfos.is_empty() {
        rows.push(
            label(t, "No LFOs on this group — click + Add LFO to create one.")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
        );
    } else {
        for lfo in &g.lfos {
            let mut wave_idx = usize::from(lfo.wave).min(LFO_WAVES.len() - 1);
            let wave_seg = segmented(
                ui,
                t,
                &format!("ed-{part}-sf-lfo-{}-{}-wave", g.index, lfo.index),
                &mut wave_idx,
                &LFO_WAVES,
            )
            .neutral();
            let wave_changed = wave_seg.changed();

            let mut rate_v = EditorVal::new(
                format!("ed-{part}-sf-lfo-{}-{}-rate", g.index, lfo.index),
                "Rate",
                f64::from(lfo.rate_hz),
                0.05,
                20.0,
                2.0,
                format!("{:.2} Hz", lfo.rate_hz),
            );
            let mut fade_v = EditorVal::new(
                format!("ed-{part}-sf-lfo-{}-{}-fade", g.index, lfo.index),
                "Fade",
                f64::from(lfo.fade_ms),
                0.0,
                3000.0,
                0.0,
                format!("{:.0} ms", lfo.fade_ms),
            );
            let mut phase_v = EditorVal::new(
                format!("ed-{part}-sf-lfo-{}-{}-phase", g.index, lfo.index),
                "Phase",
                f64::from(lfo.phase),
                0.0,
                1.0,
                0.0,
                format!("{:.0}°", lfo.phase * 360.0),
            );
            let rate_el = kit_knob(
                ui,
                t,
                &mut rate_v,
                "Rate",
                &format!("{:.2} Hz", lfo.rate_hz),
                None,
            );
            let fade_el = kit_knob(
                ui,
                t,
                &mut fade_v,
                "Fade",
                &format!("{:.0} ms", lfo.fade_ms),
                None,
            );
            let phase_el = kit_knob(
                ui,
                t,
                &mut phase_v,
                "Phase",
                &format!("{:.0}°", lfo.phase * 360.0),
                None,
            );

            let (free_el, free_hit) = kit_toggle(
                ui,
                t,
                format!("ed-{part}-sf-lfo-{}-{}-free", g.index, lfo.index),
                if lfo.free_clock { "Free" } else { "Sync" },
                lfo.free_clock,
                ToggleStyle::neutral(),
            );
            let (del_el, del_hit) = kit_btn_danger(
                ui,
                t,
                format!("ed-{part}-sf-lfo-{}-{}-del", g.index, lfo.index),
                "×",
            );
            if del_hit {
                for &gid in targets {
                    emit_edit(
                        out,
                        part,
                        0,
                        EditOp::RemoveLfo {
                            group: gid,
                            lfo: lfo.index,
                        },
                    );
                }
            }

            if wave_changed || rate_v.changed || fade_v.changed || phase_v.changed || free_hit {
                let next_free = if free_hit {
                    !lfo.free_clock
                } else {
                    lfo.free_clock
                };
                for &gid in targets {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 5, gid, lfo.index),
                        EditOp::SetGroupLfo {
                            group: gid,
                            lfo: lfo.index,
                            wave: u8::try_from(wave_idx).unwrap_or(0),
                            rate_hz: rate_v.value as f32,
                            fade_ms: fade_v.value as f32,
                            phase: phase_v.value as f32,
                            free_clock: next_free,
                        },
                    );
                }
            }

            let preview_pts = lfo_preview_points(wave_idx, lfo.phase);
            let preview_el = well(t, [curve(t, preview_pts, Tone::Accent, t.stroke.regular)])
                .h(t.size.control * 2.0);

            rows.push(card(
                t,
                [
                    bar(
                        t,
                        [
                            label(t, format!("LFO {}", lfo.index + 1))
                                .ty(Type::Caption)
                                .face(Face::Mono)
                                .tone(Tone::Ink)
                                .el(),
                            wave_seg.el(),
                        ],
                        [free_el, del_el],
                    ),
                    preview_el,
                    strip(t, [rate_el, fade_el, phase_el]),
                ],
            ));
        }
    }

    section(t, "LFO Panel", [group(t, rows)])
}

fn lfo_preview_points(wave: usize, phase: f32) -> Arc<[(f32, f32)]> {
    let mut pts = Vec::with_capacity(49);
    for i in 0..=48 {
        let x = i as f32 / 48.0;
        let p = (x * 2.0 + phase).rem_euclid(1.0);
        let y = match wave {
            0 => 0.5 + 0.45 * (p * std::f32::consts::TAU).sin(),
            1 => 0.05 + 0.9 * (1.0 - (2.0 * p - 1.0).abs()),
            2 => 0.05 + 0.9 * p,
            3 => {
                if p < 0.5 {
                    0.92
                } else {
                    0.08
                }
            }
            _ => {
                let step = (p * 6.0).floor() as u32;
                let hash = step.wrapping_mul(2_654_435_761) >> 24;
                0.08 + 0.84 * (hash as f32 / 255.0)
            }
        };
        pts.push((x, y));
    }
    Arc::from(pts)
}

fn compact_mod_summary(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    grp: usize,
    out: &mut Vec<Action>,
) -> El {
    let routes: Vec<_> = snap.mod_routes.iter().filter(|r| r.group == grp).collect();
    if routes.is_empty() {
        return section(
            t,
            "Active Modulation Routes (0)",
            [card(
                t,
                [label(
                    t,
                    "No routes on this group — open the Modulation tab to drag or add routes.",
                )
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el()],
            )],
        );
    }

    let mut rows: Vec<El> = Vec::with_capacity(routes.len());
    for r in routes {
        let depth_id = format!("ed-{part}-sf-mtx-{grp}-r-{}-depth", r.index);
        let mut dv = EditorVal::new(
            &depth_id,
            format!("{} to {} depth", r.source, r.target),
            f64::from(r.depth),
            -1.0,
            1.0,
            0.0,
            format!("{:+.0}%", r.depth * 100.0),
        )
        .bipolar(true);
        let sl_el = kit_slider(
            ui,
            t,
            &mut dv,
            &format!("{} → {}", r.source, r.target),
            &format!("{:+.0}%", r.depth * 100.0),
            None,
        );
        if dv.changed {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 30, grp, r.index),
                EditOp::SetModRouteDepth {
                    group: grp,
                    route: r.index,
                    depth: dv.value as f32,
                },
            );
        }
        rows.push(sl_el);
    }

    section(
        t,
        format!("Active Modulation Routes ({})", rows.len()),
        [card(
            t,
            [group(t, rows)
                .max_h(t.size.control * 7.0)
                .scroll_y()
                .id(format!("ed-{part}-sf-mtx-scroll"))],
        )],
    )
}
