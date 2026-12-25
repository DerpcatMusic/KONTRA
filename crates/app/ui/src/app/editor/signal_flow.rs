//! KODA-Style Center `SETUP` Studio View (`WorkbenchTab::SignalFlow`):
//! - Clean top Breadcrumb Bar (`Instrument > Bus > Group` + active articulation badge +
//!   collapsible Instrument Master strip)
//! - Collapsible `AMPLIFIER` studio card: single-label knobs with live colored modulation rings
//!   (`Volume`, `Pan`, `Tune`, `Keytrack`, `Speed`) + Output bus selector + `Mute / Solo / Purge`
//! - Collapsible `AHDSR ENVELOPE` studio card: full-width recessed `Well` curve (right-side-up!)
//!   with amber/accent under-fill, dashed `NOTE OFF` vertical guide line, dB/ms markers,
//!   interactive `CurveSurface` drag editing, and single-label `Attack | Hold | Decay | Sustain | Release` knobs
//! - Collapsible `INSERT FX` 8-slot visual card strip (`1..8`) with `morf_kit_controls::signal_glyph`,
//!   slot index, power toggle LED, empty `+` quick-insert cards, and inline live selected-slot
//!   controls + Filter/EQ `response_plot_canvas` frequency curve preview
//! - Collapsible `LFO Modulators` and `Active Modulation Routes` cards (preserving all test IDs).

use std::sync::Arc;

use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorEnvelope, EditorGroup, EditorPillar, EditorRack,
    EditorSelection, EditorSnapshot,
};
use morf::geometry::{Point, Rect as GeomRect};
use morf::prelude::*;
use morf_kit::container::{
    bar, block_of, card, cells, field_row, group, strip, strip_nowrap, well,
};
use morf_kit::{Face, Role, Skin, Tokens, Tone, Type, activated, dot, label, rule};
use morf_kit_controls::{SignalGlyph, ToggleStyle, segmented, signal_glyph};
use morf_kit_curve::{CurveConstraints, CurveModel, Knot, PointSpec, SegmentMode};
use morf_kit_data::{ResponsePlotCanvas, curve, curve_filled, guide_line, response_plot_canvas};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, separator};

use super::super::{Action, Part};
use super::fx_chain;
use super::widgets::{
    WorkbenchTab, WorkbenchUiState, drag_tx_id, emit_edit, format_pan, hash_val, kit_btn_danger,
    kit_btn_ghost, kit_btn_soft, kit_knob_toned, kit_knob_val, kit_mix_knobs, kit_slider_val,
    kit_toggle, midi_note_label, mod_ring_for_target, selected_group, target_groups,
};

const LFO_WAVES: [&str; 5] = ["Sine", "Triangle", "Saw", "Square", "Random"];

const QUICK_EFFECTS: [&str; 12] = [
    "LP Filter",
    "HP Filter",
    "BP Filter",
    "Solid EQ",
    "Compressor",
    "Limiter",
    "Tape Saturator",
    "Tube Amp",
    "Chorus",
    "Delay",
    "Convolution Reverb",
    "Stereo Modeler",
];

#[derive(Debug, Clone)]
enum QuickFxChoice {
    Insert(String),
    Clear,
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    p: &Part,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let grp_idx = selected_group(selection);
    let active_group = snap
        .groups
        .iter()
        .find(|g| g.index == grp_idx)
        .or_else(|| snap.groups.first());

    let mut sections: Vec<El> = Vec::new();

    // --- 0. Top Breadcrumb Bar (`Instrument > Bus > Group`) + Collapsible Master Mix ---
    sections.push(breadcrumb_bar(
        ui,
        t,
        p,
        snap,
        part,
        part_u8,
        active_group,
        selection,
        state,
    ));

    if state.setup_master_open {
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
        sections.push(card(
            t,
            [bar(
                t,
                [
                    label(t, "Instrument Master")
                        .ty(Type::Label)
                        .tone(Tone::Ink)
                        .el(),
                    inst_knobs,
                ],
                [label(t, format!("{} active voices", snap.active_voices))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()],
            )],
        ));
    }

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

    // --- 1. AMPLIFIER Card ---
    sections.push(amplifier_card(ui, t, snap, part, g, &targets, state, out));

    // --- 2. AHDSR ENVELOPE Card ---
    sections.push(amp_envelope_card(
        ui, t, snap, part, g, &targets, state, out,
    ));

    // --- 3. INSERT FX Quick-Access 8-Slot Visual Card Strip + Inline Preview ---
    sections.push(insert_fx_card(
        ui, t, snap, part, part_u8, g, selection, state, out,
    ));

    // --- 4. LFO Modulators Card (Collapsible) ---
    sections.push(lfo_card(ui, t, part, g, &targets, state, out));

    // --- 5. Active Modulation Routes Card (preserves `ed-{part}-sf-mtx-{grp}-r-{idx}-depth`) ---
    sections.push(compact_mod_summary(ui, t, snap, part, g.index, state, out));

    group(t, sections)
}

#[allow(clippy::too_many_arguments)]
fn breadcrumb_bar(
    ui: &mut Ui,
    t: &Tokens,
    p: &Part,
    snap: &EditorSnapshot,
    part: usize,
    part_u8: u8,
    active_group: Option<&EditorGroup>,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
) -> El {
    let inst_name = if snap.library_name.is_empty() {
        "Instrument"
    } else {
        snap.library_name.as_str()
    };
    let (inst_btn, inst_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-sf-bc-inst"), inst_name);
    if inst_hit {
        selection.scope = EditScope::Part(part_u8);
    }

    let mut crumbs: Vec<El> = vec![inst_btn];

    if let Some(g) = active_group {
        let bus_name = snap
            .buses
            .iter()
            .find(|b| b.index == g.bus)
            .map_or("Main Mix", |b| b.name.as_str());
        crumbs.push(label(t, ">").ty(Type::Caption).tone(Tone::Dim).el());
        let (bus_btn, bus_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-sf-bc-bus"), bus_name);
        if bus_hit {
            selection.scope = EditScope::Bus {
                part: part_u8,
                bus: g.bus,
            };
            selection.active_rack = EditorRack::Bus(g.bus);
        }
        crumbs.push(bus_btn);

        crumbs.push(label(t, ">").ty(Type::Caption).tone(Tone::Dim).el());
        crumbs.push(
            label(t, &g.name)
                .ty(Type::Label)
                .tone(Tone::Ink)
                .el()
                .lines(1),
        );
    }

    let mut right_items: Vec<El> = Vec::new();
    if let Some((art_name, ks)) = p.articulations.get(p.articulation) {
        let art_text = match ks {
            Some(note) => format!("{} · {}", midi_note_label(*note), art_name),
            None => art_name.clone(),
        };
        right_items.push(strip_nowrap(
            t,
            [
                dot(t, Tone::Warning),
                label(t, art_text)
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Warning)
                    .el(),
            ],
        ));
    }

    let master_label = format!(
        "Master {:+.1} dB · {}",
        snap.instrument_volume_db,
        format_pan(f64::from(snap.instrument_pan))
    );
    let (master_btn, master_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-sf-inst-toggle"),
        &master_label,
        state.setup_master_open,
        ToggleStyle::neutral(),
    );
    if master_hit {
        state.setup_master_open = !state.setup_master_open;
    }
    right_items.push(master_btn);

    Skin::new(Role::Group).apply(t, bar(t, [strip_nowrap(t, crumbs)], right_items))
}

fn collapsible_header(
    ui: &mut Ui,
    t: &Tokens,
    id: String,
    title: &str,
    subtitle: &str,
    open: &mut bool,
    trailing: Vec<El>,
) -> El {
    let prefix = if *open { "v" } else { ">" };
    let (toggle_btn, hit) = kit_btn_ghost(ui, t, id, &format!("{prefix} {title}"));
    if hit {
        *open = !*open;
    }
    let mut left = vec![toggle_btn];
    if !subtitle.is_empty() {
        left.push(
            label(t, subtitle)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .lines(1),
        );
    }
    bar(t, [strip_nowrap(t, left)], trailing)
}

#[allow(clippy::too_many_arguments)]
fn amplifier_card(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    g: &EditorGroup,
    targets: &[usize],
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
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

    let subtitle = format!(
        "{} · {}z · {}",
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

    let header = collapsible_header(
        ui,
        t,
        format!("ed-{part}-sf-amp-toggle"),
        "Amplifier",
        &subtitle,
        &mut state.setup_amp_open,
        vec![strip_nowrap(t, [mute_el, solo_el, purge_el])],
    );

    if !state.setup_amp_open {
        return card(t, [header]);
    }

    let prefix = format!("ed-{part}-sf-grp-{}", g.index);
    let (vol_el, vol_val, vol_chg) = kit_knob_toned(
        ui,
        t,
        format!("{prefix}-vol"),
        "Volume",
        f64::from(g.volume_db),
        (-60.0, 12.0, 0.0),
        &format!("{:+.1} dB", g.volume_db),
        mod_ring_for_target(snap, g.index, "vol"),
    );
    let (pan_el, pan_val, pan_chg) = kit_knob_toned(
        ui,
        t,
        format!("{prefix}-pan"),
        "Pan",
        f64::from(g.pan),
        (-1.0, 1.0, 0.0),
        &format_pan(f64::from(g.pan)),
        mod_ring_for_target(snap, g.index, "pan"),
    );
    let (tune_el, tune_val, tune_chg) = kit_knob_toned(
        ui,
        t,
        format!("{prefix}-tune"),
        "Tune",
        f64::from(g.tune_semitones),
        (-24.0, 24.0, 0.0),
        &format!("{:+.1} st", g.tune_semitones),
        mod_ring_for_target(snap, g.index, "pitch")
            .or_else(|| mod_ring_for_target(snap, g.index, "tune")),
    );
    if vol_chg || pan_chg || tune_chg {
        for &gid in targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 2, gid, 0),
                EditOp::SetGroupGainPanTune {
                    group: gid,
                    volume_db: vol_val as f32,
                    pan: pan_val as f32,
                    tune_semitones: tune_val as f32,
                },
            );
        }
    }

    let (kt_el, kt_val, kt_chg) = kit_knob_toned(
        ui,
        t,
        format!("{prefix}-kt"),
        "Keytrack",
        f64::from(g.keytrack),
        (0.0, 2.0, 1.0),
        &format!("{:.0}%", g.keytrack * 100.0),
        None,
    );
    let (spd_el, spd_val, spd_chg) = kit_knob_toned(
        ui,
        t,
        format!("{prefix}-spd"),
        "Speed",
        f64::from(g.speed),
        (0.25, 4.0, 1.0),
        &format!("{:.2}x", g.speed),
        mod_ring_for_target(snap, g.index, "speed"),
    );

    let bus_names: Vec<String> = if snap.buses.is_empty() {
        vec!["Main Bus".to_owned()]
    } else {
        snap.buses.iter().map(|b| b.name.clone()).collect()
    };
    let bus_refs: Vec<&str> = bus_names.iter().map(String::as_str).collect();
    let mut bus_sel = g.bus.min(bus_refs.len().saturating_sub(1));
    let bus_r = morf_kit_overlay::select(ui, t, &format!("{prefix}-bus"), &mut bus_sel, &bus_refs);

    if kt_chg || spd_chg || bus_r.changed {
        for &gid in targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 3, gid, 0),
                EditOp::SetGroupSource {
                    group: gid,
                    keytrack: kt_val as f32,
                    speed: spd_val as f32,
                    bus: bus_sel,
                },
            );
        }
    }

    let body = bar(
        t,
        [strip(t, [vol_el, pan_el, tune_el, kt_el, spd_el])],
        [field_row(t, "Output", bus_r.el)],
    );

    card(t, [header, body])
}

#[allow(clippy::too_many_arguments)]
fn amp_envelope_card(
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
    let summary = format!(
        "A {:.0}ms · H {:.0}ms · D {:.0}ms · S {:.0}% · R {:.0}ms",
        env.attack_ms,
        env.hold_ms,
        env.decay_ms,
        env.sustain * 100.0,
        env.release_ms
    );
    let header = collapsible_header(
        ui,
        t,
        format!("ed-{part}-sf-env-toggle"),
        "AHDSR Envelope",
        &summary,
        &mut state.setup_env_open,
        Vec::new(),
    );

    if !state.setup_env_open {
        return card(t, [header]);
    }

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

    // `curve_filled` has y = 0.0 at TOP and y = 1.0 at BOTTOM; invert model amplitude `0..=1`
    // with vertical headroom (`0.06..=0.94`) so peaks and floor stay crisp and right-side-up.
    let pts: Arc<[(f32, f32)]> = Arc::from(
        (0..=96)
            .map(|i| {
                let x = i as f32 / 96.0;
                let amp = state.amp_env_model.eval(x).clamp(0.0, 1.0);
                (x, 0.06 + (1.0 - amp) * 0.88)
            })
            .collect::<Vec<_>>(),
    );

    let ks = state.amp_env_model.knots();
    let note_off_x = ks
        .get(ks.len().saturating_sub(2))
        .map_or(0.72, |k| k.x.clamp(0.15, 0.92));

    let env_curve = curve_filled(t, pts, Tone::Warning, t.stroke.regular, 0.28)
        .id(&curve_id)
        .control(A11y::new("Amplitude AHDSR envelope curve", "slider"));
    let note_off_guide = guide_line(
        Arc::from([(note_off_x, 0.0), (note_off_x, 1.0)]),
        t.tone(Tone::Dim),
        t.stroke.hairline,
        true,
    )
    .pass_through();

    let plot_h = t.size.control * 3.0;
    let plot_stack = stack![env_curve, note_off_guide].h(plot_h).grow(1.0);

    let db_scale = col![
        label(t, "0 dB")
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el(),
        spacer(),
        label(t, "-6")
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el(),
        spacer(),
        label(t, "-12")
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el(),
        spacer(),
        label(t, "-inf")
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el(),
    ]
    .h(plot_h)
    .align(Align::End)
    .shrink(0);

    let time_footer = bar(
        t,
        [strip_nowrap(
            t,
            [
                label(t, "0 ms")
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el(),
                label(t, format!("A {:.0}ms", env.attack_ms))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Accent)
                    .el(),
                label(t, format!("D {:.0}ms", env.decay_ms))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el(),
            ],
        )],
        [strip_nowrap(
            t,
            [
                label(t, "NOTE OFF")
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Warning)
                    .el(),
                label(t, format!("+{:.0}ms", env.release_ms))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el(),
            ],
        )],
    );

    let env_plot = well(t, [strip_nowrap(t, [db_scale, plot_stack]), time_footer]);

    let (a_el, a_val, a_chg) = kit_knob_toned(
        ui,
        t,
        format!("ed-{part}-sf-env-{}-a", g.index),
        "Attack",
        f64::from(env.attack_ms),
        (0.0, 5000.0, 5.0),
        &format!("{:.0} ms", env.attack_ms),
        mod_ring_for_target(snap, g.index, "attack"),
    );
    let (h_el, h_val, h_chg) = kit_knob_toned(
        ui,
        t,
        format!("ed-{part}-sf-env-{}-h", g.index),
        "Hold",
        f64::from(env.hold_ms),
        (0.0, 2000.0, 0.0),
        &format!("{:.0} ms", env.hold_ms),
        None,
    );
    let (d_el, d_val, d_chg) = kit_knob_toned(
        ui,
        t,
        format!("ed-{part}-sf-env-{}-d", g.index),
        "Decay",
        f64::from(env.decay_ms),
        (1.0, 5000.0, 250.0),
        &format!("{:.0} ms", env.decay_ms),
        mod_ring_for_target(snap, g.index, "decay"),
    );
    let (s_el, s_val, s_chg) = kit_knob_toned(
        ui,
        t,
        format!("ed-{part}-sf-env-{}-s", g.index),
        "Sustain",
        f64::from(env.sustain),
        (0.0, 1.0, 1.0),
        &format!("{:.0}%", env.sustain * 100.0),
        None,
    );
    let (r_el, r_val, r_chg) = kit_knob_toned(
        ui,
        t,
        format!("ed-{part}-sf-env-{}-r", g.index),
        "Release",
        f64::from(env.release_ms),
        (1.0, 8000.0, 150.0),
        &format!("{:.0} ms", env.release_ms),
        mod_ring_for_target(snap, g.index, "release"),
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
    } else if a_chg || h_chg || d_chg || s_chg || r_chg {
        for &gid in targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 4, gid, 0),
                EditOp::SetGroupEnvelope {
                    group: gid,
                    attack_ms: a_val as f32,
                    hold_ms: h_val as f32,
                    decay_ms: d_val as f32,
                    sustain: s_val as f32,
                    release_ms: r_val as f32,
                },
            );
        }
    }

    card(
        t,
        [header, env_plot, strip(t, [a_el, h_el, d_el, s_el, r_el])],
    )
}

fn fx_signal_glyph(kind: &str) -> SignalGlyph {
    let lower = kind.to_ascii_lowercase();
    if lower.contains("filter") || lower.contains("eq") || lower.contains("shelf") {
        SignalGlyph::Spectrum
    } else if lower.contains("comp") || lower.contains("limit") || lower.contains("transient") {
        SignalGlyph::Amp
    } else if lower.contains("tape") || lower.contains("sat") {
        SignalGlyph::Sat
    } else if lower.contains("tube") || lower.contains("drive") || lower.contains("dist") {
        SignalGlyph::Drive
    } else if lower.contains("stereo") || lower.contains("image") || lower.contains("width") {
        SignalGlyph::Stereo
    } else if lower.contains("chorus") || lower.contains("flang") || lower.contains("phas") {
        SignalGlyph::Wave
    } else if lower.contains("reverb") || lower.contains("delay") || lower.contains("echo") {
        SignalGlyph::NoiseAmp
    } else {
        SignalGlyph::Pitch
    }
}

fn is_filter_or_eq(kind: &str) -> bool {
    let lower = kind.to_ascii_lowercase();
    lower.contains("filter")
        || lower.contains("eq")
        || lower.contains("lp")
        || lower.contains("hp")
        || lower.contains("bp")
        || lower.contains("shelf")
        || lower.contains("ladder")
}

/// Computes a smooth normalized `(x, y)` response curve (`y = 0.0` top, `1.0` bottom) for
/// inline Filter / EQ slot previews inside the KODA Setup view.
fn filter_eq_response_curve(fx: &EditorEffectSlot) -> Vec<(f64, f64)> {
    let lower = fx.kind.to_ascii_lowercase();
    let find_param = |keys: &[&str], fallback: f64| -> f64 {
        fx.params
            .iter()
            .find(|p| {
                let n = p.name.to_ascii_lowercase();
                keys.iter().any(|k| n.contains(k))
            })
            .map_or(fallback, |p| f64::from(p.norm).clamp(0.0, 1.0))
    };

    let n_pts = 96usize;
    let mut pts = Vec::with_capacity(n_pts + 1);

    if lower.contains("eq") {
        let low = (find_param(&["low", "bass"], 0.58) - 0.5) * 1.4;
        let mid = (find_param(&["mid", "gain", "freq"], 0.38) - 0.5) * 1.4;
        let high = (find_param(&["high", "air", "treb"], 0.62) - 0.5) * 1.4;
        for i in 0..=n_pts {
            let x = i as f64 / n_pts as f64;
            let b_low = low * (-(x - 0.16).powi(2) / 0.018).exp();
            let b_mid = mid * (-(x - 0.52).powi(2) / 0.025).exp();
            let b_high = high * (-(x - 0.84).powi(2) / 0.022).exp();
            let db = (b_low + b_mid + b_high).clamp(-1.0, 1.0);
            let y = (0.52 - db * 0.36).clamp(0.08, 0.92);
            pts.push((x, y));
        }
    } else if lower.contains("hp") || lower.contains("highpass") {
        let cutoff = find_param(&["cut", "freq"], 0.32).clamp(0.08, 0.92);
        let reso = find_param(&["res", "q"], 0.25);
        for i in 0..=n_pts {
            let x = i as f64 / n_pts as f64;
            let dist = (cutoff - x) * 10.0;
            let slope = 1.0 / (1.0 + dist.exp());
            let peak = reso * 0.42 * (-((x - cutoff) / 0.055).powi(2)).exp();
            let mag = (slope + peak).clamp(0.0, 1.25);
            let y = (0.90 - mag * 0.62).clamp(0.08, 0.92);
            pts.push((x, y));
        }
    } else if lower.contains("bp") || lower.contains("band") {
        let cutoff = find_param(&["cut", "freq"], 0.50).clamp(0.10, 0.90);
        let bw = 0.06 + (1.0 - find_param(&["res", "q"], 0.40)) * 0.16;
        for i in 0..=n_pts {
            let x = i as f64 / n_pts as f64;
            let mag = (-((x - cutoff) / bw).powi(2)).exp();
            let y = (0.90 - mag * 0.72).clamp(0.08, 0.92);
            pts.push((x, y));
        }
    } else {
        // Default: resonant lowpass filter curve
        let cutoff = find_param(&["cut", "freq"], 0.64).clamp(0.08, 0.92);
        let reso = find_param(&["res", "q"], 0.32);
        for i in 0..=n_pts {
            let x = i as f64 / n_pts as f64;
            let dist = (x - cutoff) * 11.0;
            let slope = 1.0 / (1.0 + dist.exp());
            let peak = reso * 0.44 * (-((x - cutoff) / 0.055).powi(2)).exp();
            let mag = (slope + peak).clamp(0.0, 1.25);
            let y = (0.90 - mag * 0.62).clamp(0.08, 0.92);
            pts.push((x, y));
        }
    }

    pts
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn insert_fx_card(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    part_u8: u8,
    g: &EditorGroup,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let rack_kind = EditorRack::Group(g.index);
    let scope = EditScope::Rack {
        part: part_u8,
        rack: rack_kind,
    };
    let existing: Vec<&EditorEffectSlot> = snap
        .effects
        .iter()
        .filter(|e| e.rack == rack_kind)
        .collect();
    let active_count = existing
        .iter()
        .filter(|e| !e.empty && !e.kind.is_empty())
        .count();
    let max_slot = existing
        .iter()
        .map(|e| usize::from(e.slot) + 1)
        .max()
        .unwrap_or(0)
        .max(8);

    let (reorder_btn, reorder_hit) = kit_toggle(
        ui,
        t,
        format!("ed-{part}-sf-fx-reorder"),
        "Reorder",
        state.setup_fx_reorder_mode,
        ToggleStyle::neutral(),
    );
    if reorder_hit {
        state.setup_fx_reorder_mode = !state.setup_fx_reorder_mode;
    }

    let (open_rack_btn, open_rack_hit) =
        kit_btn_ghost(ui, t, format!("ed-{part}-sf-fx-open-rack"), "FX Rack");
    if open_rack_hit {
        selection.active_rack = rack_kind;
        selection.pillar = EditorPillar::Processing;
        state.sub_tab = WorkbenchTab::FxBuses;
        state.last_pillar = EditorPillar::Processing;
    }

    let header = collapsible_header(
        ui,
        t,
        format!("ed-{part}-sf-fx-toggle"),
        "Insert FX",
        &format!("{active_count}/{max_slot} slots"),
        &mut state.setup_fx_open,
        vec![strip_nowrap(t, [reorder_btn, open_rack_btn])],
    );

    if !state.setup_fx_open {
        return card(t, [header]);
    }

    // Full drag-to-reorder delegate when user toggles Reorder mode (keeps `fx_chain::group_fx_strip` live!)
    if state.setup_fx_reorder_mode {
        let rack_el = fx_chain::group_fx_strip(
            ui,
            t,
            snap,
            part,
            g.index,
            &mut selection.group_fx_slot,
            state,
            out,
        );
        return card(t, [header, rule(t), rack_el]);
    }

    let id_prefix = format!("ed-{part}-sf-grpfx-{}", g.index);
    let picker_anchor = format!("{id_prefix}-picker");
    let mut slot_cards: Vec<El> = Vec::with_capacity(max_slot);

    for idx in 0..max_slot {
        let slot_u8 = u8::try_from(idx).unwrap_or(u8::MAX);
        let slot_id = format!("{id_prefix}-slot-{idx}");
        let entry = existing.iter().copied().find(|e| e.slot == slot_u8);
        let is_empty = entry.is_none_or(|e| e.empty || e.kind.is_empty());
        let is_sel = selection.group_fx_slot == slot_u8;

        if activated(ui, &slot_id) {
            selection.group_fx_slot = slot_u8;
            if is_empty {
                state.fx_picker_target = Some((scope, slot_u8));
                state.fx_picker_open = true;
            }
        }

        let card_el = if let Some(fx) = entry.filter(|e| !e.empty && !e.kind.is_empty()) {
            let (pwr_el, pwr_hit) = kit_toggle(
                ui,
                t,
                format!("{slot_id}-byp"),
                if fx.bypassed { "Off" } else { "On" },
                !fx.bypassed,
                ToggleStyle::latch(Tone::Warning),
            );
            if pwr_hit {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetEffectBypass {
                        scope,
                        slot: slot_u8,
                        bypassed: !fx.bypassed,
                    },
                );
            }

            let level = fx.params.first().map_or(0.62, |p| p.norm.clamp(0.15, 0.95));
            let glyph_el = signal_glyph(t, fx_signal_glyph(&fx.kind), level, !fx.bypassed)
                .size(t.size.control, t.size.control)
                .align_self(Align::Center);

            let top_row = bar(
                t,
                [label(t, format!("{}", idx + 1))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(if is_sel { Tone::Warning } else { Tone::Dim })
                    .el()],
                [pwr_el],
            );
            let name_el = label(t, &fx.kind)
                .ty(Type::Caption)
                .tone(if fx.bypassed { Tone::Dim } else { Tone::Ink })
                .el()
                .lines(1)
                .align_self(Align::Center);

            let role = if is_sel { Role::Control } else { Role::Group };
            Skin::new(role)
                .apply(
                    t,
                    block_of(t, [top_row, glyph_el, name_el]).align(Align::Stretch),
                )
                .grow(1.0)
                .min_w(t.size.control * 3.0)
                .id(&slot_id)
                .control(A11y::new(
                    format!("FX slot {}: {}", idx + 1, fx.kind),
                    "button",
                ))
        } else {
            let top_row = bar(
                t,
                [label(t, format!("{}", idx + 1))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()],
                Vec::<El>::new(),
            );
            let plus_el = label(t, "+")
                .ty(Type::Title)
                .tone(Tone::Dim)
                .el()
                .align_self(Align::Center);
            let sub_el = label(t, if idx < 4 { "Pre" } else { "Post" })
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .align_self(Align::Center);

            Skin::new(Role::Inset)
                .apply(
                    t,
                    block_of(t, [top_row, plus_el, sub_el]).align(Align::Stretch),
                )
                .grow(1.0)
                .min_w(t.size.control * 3.0)
                .id(&slot_id)
                .control(A11y::new(format!("Add FX to slot {}", idx + 1), "button"))
        };

        slot_cards.push(card_el);
    }

    let slots_strip = if max_slot <= 8 {
        cells(t, slot_cards)
    } else {
        strip_nowrap(t, slot_cards)
            .scroll_x()
            .id(format!("{id_prefix}-scroll"))
    };

    // Quick FX picker popover when clicking an empty slot or Replace button
    let picker_open_here =
        state.fx_picker_open && matches!(state.fx_picker_target, Some((s, _)) if s == scope);
    let mut local_open = picker_open_here;
    let menu_items = build_quick_fx_menu(snap);
    let (picker_el, picked) = action_menu_at(
        ui,
        t,
        &picker_anchor,
        MenuPlace::default().columns(3),
        &mut local_open,
        menu_items,
    );
    if picker_open_here && !local_open {
        state.fx_picker_open = false;
    }
    if let Some(choice) = picked
        && let Some((target_scope, target_slot)) = state.fx_picker_target
    {
        match choice {
            QuickFxChoice::Insert(effect_kind) => emit_edit(
                out,
                part,
                0,
                EditOp::InsertEffect {
                    scope: target_scope,
                    slot: target_slot,
                    effect_kind,
                },
            ),
            QuickFxChoice::Clear => emit_edit(
                out,
                part,
                0,
                EditOp::RemoveEffect {
                    scope: target_scope,
                    slot: target_slot,
                },
            ),
        }
        state.fx_picker_open = false;
        state.fx_picker_target = None;
    }

    // Inline Selected Slot Controls + Filter/EQ Response Curve Preview directly below 1..8 strip
    let mut body_items: Vec<El> = vec![header, slots_strip];

    if let Some(sel_fx) = existing
        .iter()
        .copied()
        .find(|e| e.slot == selection.group_fx_slot && !e.empty && !e.kind.is_empty())
    {
        let (rep_btn, rep_hit) =
            kit_btn_soft(ui, t, format!("{id_prefix}-sel-replace"), "Change FX");
        if rep_hit {
            state.fx_picker_target = Some((scope, sel_fx.slot));
            state.fx_picker_open = true;
        }
        let (rem_btn, rem_hit) = kit_btn_danger(ui, t, format!("{id_prefix}-sel-remove"), "Remove");
        if rem_hit {
            emit_edit(
                out,
                part,
                0,
                EditOp::RemoveEffect {
                    scope,
                    slot: sel_fx.slot,
                },
            );
        }

        let stage_tag = if sel_fx.slot < 4 {
            "Pre-Amp"
        } else {
            "Post-Amp"
        };
        let sel_hdr = bar(
            t,
            [strip_nowrap(
                t,
                [
                    dot(
                        t,
                        if sel_fx.bypassed {
                            Tone::Dim
                        } else {
                            Tone::Success
                        },
                    ),
                    label(t, &sel_fx.kind)
                        .ty(Type::Label)
                        .tone(if sel_fx.bypassed {
                            Tone::Dim
                        } else {
                            Tone::Ink
                        })
                        .el(),
                    label(t, format!("Slot {} · {stage_tag}", sel_fx.slot + 1))
                        .ty(Type::Caption)
                        .face(Face::Mono)
                        .tone(Tone::Dim)
                        .el(),
                ],
            )],
            [strip_nowrap(t, [rep_btn.id(&picker_anchor), rem_btn])],
        );

        let mut detail_items: Vec<El> = vec![sel_hdr];

        if is_filter_or_eq(&sel_fx.kind) {
            let curve_pts = filter_eq_response_curve(sel_fx);
            let plot_tone = if sel_fx.bypassed {
                Tone::Dim
            } else {
                Tone::Warning
            };
            let spec = ResponsePlotCanvas::from_tokens(t)
                .plot_ink(t.tone(plot_tone))
                .edge_color(t.tone(plot_tone))
                .reduction(vec![curve_pts.clone()])
                .curve(curve_pts)
                .grid(vec![0.25, 0.5, 0.75], vec![0.2, 0.4, 0.6, 0.8])
                .zero(0.5);
            detail_items.push(well(
                t,
                [response_plot_canvas(spec).h(t.size.control * 2.5)],
            ));
        }

        if !sel_fx.params.is_empty() {
            let mut param_knobs: Vec<El> = Vec::with_capacity(sel_fx.params.len());
            for pm in &sel_fx.params {
                let readout = if pm.display.is_empty() {
                    format!("{:.0}%", pm.norm * 100.0)
                } else {
                    pm.display.clone()
                };
                let (k_el, k_val, k_chg) = kit_knob_toned(
                    ui,
                    t,
                    format!("{id_prefix}-s{}-p{}", sel_fx.slot, pm.id),
                    &pm.name,
                    f64::from(pm.norm),
                    (0.0, 1.0, f64::from(pm.default_norm)),
                    &readout,
                    mod_ring_for_target(snap, g.index, &pm.name),
                );
                if k_chg {
                    emit_edit(
                        out,
                        part,
                        drag_tx_id(part, 12, usize::from(sel_fx.slot), usize::from(pm.id)),
                        EditOp::SetEffectParam {
                            scope,
                            slot: sel_fx.slot,
                            param: pm.id,
                            value: k_val as f32,
                        },
                    );
                }
                param_knobs.push(k_el);
            }
            detail_items.push(strip(t, param_knobs));
        }

        body_items.push(Skin::new(Role::Inset).apply(t, group(t, detail_items)));
    } else {
        body_items.push(bar(
            t,
            [label(t, "Click any empty + slot to insert an effect.")
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el()],
            [label(t, "").el().id(&picker_anchor)],
        ));
    }

    stack![card(t, body_items).w(Len::Pct(100.0)), picker_el]
}

fn build_quick_fx_menu(snap: &EditorSnapshot) -> Vec<MenuItem<QuickFxChoice>> {
    let mut rows = vec![heading("Insert Effect")];
    if snap.available_effects.is_empty() {
        for fx in QUICK_EFFECTS {
            rows.push(item(fx, QuickFxChoice::Insert(fx.to_owned())));
        }
    } else {
        for fx in &snap.available_effects {
            rows.push(item(fx.clone(), QuickFxChoice::Insert(fx.clone())));
        }
    }
    rows.push(separator());
    rows.push(item("Clear Slot", QuickFxChoice::Clear));
    rows
}

fn env_to_curve(env: EditorEnvelope) -> CurveModel {
    let a = (env.attack_ms / 5000.0).clamp(0.02, 0.25);
    let h = (env.hold_ms / 2000.0).clamp(0.0, 0.16);
    let d = (env.decay_ms / 5000.0).clamp(0.04, 0.25);
    let r = (env.release_ms / 8000.0).clamp(0.08, 0.30);
    let x1 = a;
    let x2 = (x1 + h).min(0.45);
    let x3 = (x2 + d).min(0.68);
    let x4 = (1.0 - r).max(x3 + 0.08);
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

fn lfo_card(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    g: &EditorGroup,
    targets: &[usize],
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let (add_el, add_hit) = kit_btn_soft(
        ui,
        t,
        format!("ed-{part}-sf-lfo-add-{}", g.index),
        "+ Add LFO",
    );
    if add_hit {
        state.setup_lfo_open = true;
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

    let header = collapsible_header(
        ui,
        t,
        format!("ed-{part}-sf-lfo-toggle"),
        "LFO Modulators",
        &format!("{} active", g.lfos.len()),
        &mut state.setup_lfo_open,
        vec![add_el],
    );

    if !state.setup_lfo_open {
        return card(t, [header]);
    }

    let mut rows: Vec<El> = vec![header, rule(t)];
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

            let (rate_el, rate_val, rate_chg) = kit_knob_val(
                ui,
                t,
                format!("ed-{part}-sf-lfo-{}-{}-rate", g.index, lfo.index),
                "Rate",
                f64::from(lfo.rate_hz),
                (0.05, 20.0, 2.0),
                &format!("{:.2} Hz", lfo.rate_hz),
                None,
            );
            let (fade_el, fade_val, fade_chg) = kit_knob_val(
                ui,
                t,
                format!("ed-{part}-sf-lfo-{}-{}-fade", g.index, lfo.index),
                "Fade",
                f64::from(lfo.fade_ms),
                (0.0, 3000.0, 0.0),
                &format!("{:.0} ms", lfo.fade_ms),
                None,
            );
            let (phase_el, phase_val, phase_chg) = kit_knob_val(
                ui,
                t,
                format!("ed-{part}-sf-lfo-{}-{}-phase", g.index, lfo.index),
                "Phase",
                f64::from(lfo.phase),
                (0.0, 1.0, 0.0),
                &format!("{:.0} deg", lfo.phase * 360.0),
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

            if wave_changed || rate_chg || fade_chg || phase_chg || free_hit {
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
                            rate_hz: rate_val as f32,
                            fade_ms: fade_val as f32,
                            phase: phase_val as f32,
                            free_clock: next_free,
                        },
                    );
                }
            }

            let preview_pts = lfo_preview_points(wave_idx, lfo.phase);
            let preview_el = well(t, [curve(t, preview_pts, Tone::Accent, t.stroke.regular)])
                .h(t.size.control * 2.0);

            rows.push(
                Skin::new(Role::Inset).apply(
                    t,
                    group(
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
                    ),
                ),
            );
        }
    }

    card(t, rows)
}

fn lfo_preview_points(wave: usize, phase: f32) -> Arc<[(f32, f32)]> {
    let mut pts = Vec::with_capacity(49);
    for i in 0..=48 {
        let x = i as f32 / 48.0;
        let p = (x * 2.0 + phase).rem_euclid(1.0);
        let amp = match wave {
            0 => 0.5 + 0.44 * (p * std::f32::consts::TAU).sin(),
            1 => 0.06 + 0.88 * (1.0 - (2.0 * p - 1.0).abs()),
            2 => 0.06 + 0.88 * p,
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
        pts.push((x, 1.0 - amp));
    }
    Arc::from(pts)
}

fn compact_mod_summary(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    grp: usize,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let routes: Vec<_> = snap.mod_routes.iter().filter(|r| r.group == grp).collect();
    let header = collapsible_header(
        ui,
        t,
        format!("ed-{part}-sf-mod-toggle"),
        "Active Modulation Routes",
        &format!("{} routes", routes.len()),
        &mut state.setup_mod_open,
        Vec::new(),
    );

    if !state.setup_mod_open {
        return card(t, [header]);
    }

    if routes.is_empty() {
        return card(
            t,
            [
                header,
                rule(t),
                label(
                    t,
                    "No routes on this group — open the Modulation tab to drag or add routes.",
                )
                .ty(Type::Caption)
                .tone(Tone::Dim)
                .el(),
            ],
        );
    }

    let mut rows: Vec<El> = Vec::with_capacity(routes.len());
    for r in routes {
        let (sl_el, dv_val, dv_chg) = kit_slider_val(
            ui,
            t,
            format!("ed-{part}-sf-mtx-{grp}-r-{}-depth", r.index),
            &format!("{} -> {}", r.source, r.target),
            f64::from(r.depth),
            (-1.0, 1.0, 0.0, 0),
            &format!("{:+.0}%", r.depth * 100.0),
        );
        if dv_chg {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 30, grp, r.index),
                EditOp::SetModRouteDepth {
                    group: grp,
                    route: r.index,
                    depth: dv_val as f32,
                },
            );
        }
        rows.push(sl_el);
    }

    card(
        t,
        [
            header,
            rule(t),
            group(t, rows)
                .max_h(t.size.control * 7.0)
                .scroll_y()
                .id(format!("ed-{part}-sf-mtx-scroll")),
        ],
    )
}
