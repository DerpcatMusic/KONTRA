//! Kontakt Pro / Falcon Signal-Flow Workbench (default Edit Tab mode).

use kontra_design::kit;
use kontra_protocol::edit::{
    EditOp, EditScope, EditorPillar, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::prelude::*;

use super::super::Action;
use super::{
    drag_tx_id, emit_edit, fx_chain, mix_knobs, modulation, script_dot, selected_group,
    studio_knob, target_groups,
};
use crate::kit::{
    accent_cap, button, container, dim, edges, htight, htight_wrap, latch, section, select, vgroup,
    vtight,
};
use crate::theme::{NOTCH, TIGHT};

pub(super) fn view(
    ui: &mut Ui,
    menu: &mut Option<String>,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let grp = selected_group(selection);
    let mut sections = Vec::new();

    if let Some(g) = snap.groups.get(grp).or_else(|| snap.groups.first()) {
        let gprefix = format!("ed-{part}-sf-g{}", g.index);
        let mut mix = [
            f64::from(g.volume_db),
            f64::from(g.pan),
            f64::from(g.tune_semitones),
        ];
        let (mix_changed, [v_el, p_el, t_el]) =
            mix_knobs(ui, &gprefix, ["Volume", "Pan", "Tune"], &mut mix);
        let (mut kt, mut spd) = (
            f64::from((g.keytrack * 100.0).clamp(0.0, 200.0)),
            f64::from((g.speed * 100.0).clamp(10.0, 400.0)),
        );
        let (k_txt, s_txt) = (format!("{kt:.0}%"), format!("{spd:.0}%"));
        let k_r = studio_knob(
            ui,
            format!("{gprefix}-kt"),
            "Keytrack",
            &k_txt,
            &mut kt,
            0.0..=200.0,
            100.0,
        );
        let s_r = studio_knob(
            ui,
            format!("{gprefix}-spd"),
            "Speed",
            &s_txt,
            &mut spd,
            10.0..=400.0,
            100.0,
        );

        let targets = target_groups(snap, selection.edit_all_groups, g.index);
        if mix_changed {
            for &gi in &targets {
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 5, gi, 0),
                    EditOp::SetGroupGainPanTune {
                        group: gi,
                        volume_db: mix[0] as f32,
                        pan: mix[1] as f32,
                        tune_semitones: mix[2] as f32,
                    },
                );
            }
        }

        let bus_names: Vec<&str> = if snap.buses.is_empty() {
            vec!["Main"]
        } else {
            snap.buses.iter().map(|b| b.name.as_str()).collect()
        };
        let cur_bus = g.bus.min(bus_names.len().saturating_sub(1));
        let bus_r = select(
            ui,
            menu,
            &format!("{gprefix}-bus"),
            (
                bus_names.get(cur_bus).copied().unwrap_or("Main"),
                "Group output bus routing",
            ),
            &bus_names,
            Some(cur_bus),
        );
        if k_r.changed || s_r.changed || bus_r.changed.is_some() {
            let bus = bus_r.changed.unwrap_or(g.bus);
            for &gi in &targets {
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 6, gi, 0),
                    EditOp::SetGroupSource {
                        group: gi,
                        keytrack: (kt / 100.0) as f32,
                        speed: (spd / 100.0) as f32,
                        bus,
                    },
                );
            }
        }

        let m_r = latch(ui, format!("{gprefix}-m"), "M", "Mute group", g.muted);
        if m_r.changed {
            for &gi in &targets {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetGroupMute {
                        group: gi,
                        muted: !g.muted,
                    },
                );
            }
        }
        let solo_r = latch(ui, format!("{gprefix}-s"), "S", "Solo group", g.solo);
        if solo_r.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupSolo {
                    group: g.index,
                    solo: !g.solo,
                },
            );
        }
        let prg_r = latch(
            ui,
            format!("{gprefix}-prg"),
            if g.purged { "Purged" } else { "Loaded" },
            "Purge or load group samples",
            !g.purged,
        );
        if prg_r.changed {
            for &gi in &targets {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::SetGroupPurged {
                        group: gi,
                        purged: !g.purged,
                    },
                );
            }
        }

        let mode_label = if g.source_mode.is_empty() {
            "Sampler"
        } else {
            &g.source_mode
        };
        let header_title = if selection.edit_all_groups {
            format!("Source · ALL GROUPS ({}) · {}", snap.groups.len(), g.name)
        } else {
            format!("Source · Group {}: {}", g.index + 1, g.name)
        };
        let t = kit();
        sections.push(container::card(
            &t,
            [
                htight([
                    section(header_title),
                    dim(format!("{mode_label} · {} zones", g.zone_count)).lines(1),
                    spacer(),
                    dim("Out"),
                    bus_r.el.w(kontra_design::EDITOR_BUS_PICKER_W).shrink(0),
                    m_r.el,
                    solo_r.el,
                    prg_r.el,
                ])
                .w(Len::Pct(100.)),
                container::strip(&t, [v_el, p_el, t_el, k_r.el, s_r.el]),
            ],
        ));
        sections.push(fx_chain::rack_module(
            ui,
            menu,
            snap,
            part,
            EditorRack::Group(g.index),
            &format!("Group {} Insert FX", g.index + 1),
            &mut selection.group_fx_slot,
            &format!("ed-{part}-sf-grpfx-{}", g.index),
            out,
        ));
        let env_card = modulation::amp_env_module(
            ui,
            snap,
            part,
            g,
            selection.edit_all_groups,
            &format!("ed-{part}-sf-env-{}", g.index),
            out,
        );
        let mtx_card = modulation::mod_matrix_module(
            ui,
            menu,
            snap,
            part,
            g.index,
            6,
            &format!("ed-{part}-sf-mtx-{}", g.index),
            out,
        );
        sections.push(vgroup([env_card, mtx_card]).w(Len::Pct(100.)));
    } else {
        sections.push(container::card(
            &kit(),
            [
                section("Instrument Workspace"),
                dim("No sample groups loaded — insert effects or scripts below."),
            ],
        ));
    }

    let scope_bar = fx_chain::shared_scope_bar(
        ui,
        snap,
        &mut selection.active_rack,
        &format!("ed-{part}-sf"),
    );
    let shared_title = fx_chain::rack_title(snap, selection.active_rack);
    let shared_fx = fx_chain::rack_module(
        ui,
        menu,
        snap,
        part,
        selection.active_rack,
        &shared_title,
        &mut selection.rack_fx_slot,
        &format!("ed-{part}-sf-rackfx"),
        out,
    );
    sections.push(vtight([scope_bar, shared_fx]).w(Len::Pct(100.)));

    let mut scr_chips = Vec::new();
    for s in &snap.scripts {
        let byp = latch(
            ui,
            format!("ed-{part}-sf-scr-{}-byp", s.slot),
            if s.bypassed { "Bypass" } else { "Synced" },
            "Toggle script slot bypass",
            !s.bypassed,
        );
        if byp.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetScriptBypass {
                    slot: s.slot,
                    bypassed: !s.bypassed,
                },
            );
        }
        let open_r = button(
            ui,
            format!("ed-{part}-sf-scr-{}-open", s.slot),
            &format!("{}: {} [{}]", s.slot + 1, s.name, s.language),
            false,
        );
        if open_r.changed {
            selection.script_slot = s.slot;
            selection.scope = EditScope::Script {
                part: u8::try_from(part).unwrap_or(0),
                slot: s.slot,
            };
            selection.pillar = EditorPillar::Scripting;
        }
        scr_chips.push(
            container::card(
                &kit(),
                [htight([
                    script_dot(s.bypassed, s.faults),
                    open_r.el,
                    byp.el,
                ])],
            )
            .pad(edges(NOTCH, TIGHT, NOTCH, TIGHT)),
        );
    }
    if scr_chips.is_empty() {
        let add_scr = button(
            ui,
            format!("ed-{part}-sf-scr-add"),
            "+ Attach Script",
            false,
        );
        if add_scr.changed {
            selection.pillar = EditorPillar::Scripting;
        }
        scr_chips.extend([dim("No scripts attached."), add_scr.el]);
    }
    sections.push(container::bar(
        &kit(),
        [accent_cap("SCRIPT LINK").shrink(0)],
        [htight_wrap(scr_chips).grow(1.).min_w(0)],
    ));
    vgroup(sections)
}
