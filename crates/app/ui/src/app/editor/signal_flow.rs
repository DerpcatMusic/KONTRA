//! Kontakt Pro / Falcon Signal-Flow Workbench (default Edit Tab mode):
//! Group/Source -> Group Insert FX -> Amp AHDSR + LFO + Mod Matrix ->
//! Instrument/Bus/Send FX -> Live Script Connection Bar.

use kontra_protocol::edit::{
    EditOp, EditScope, EditorPillar, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::prelude::*;

use super::super::Action;
use super::{drag_tx_id, fx_chain, modulation, studio_knob};
use crate::kit::{button, edges, latch, section, select};
use crate::theme::{
    HAIR, MARK, NOTCH, SPACE, TIGHT, accent, hairline, ok, raised, secondary, surface, warning,
};

pub(super) fn view(
    ui: &mut Ui,
    menu: &mut Option<String>,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let selected_group = match selection.scope {
        EditScope::Group { group, .. } | EditScope::Zone { group, .. } => group,
        _ => 0,
    };

    let mut sections = Vec::new();

    // 1. Source & Group Mix Module
    if let Some(g) = snap
        .groups
        .get(selected_group)
        .or_else(|| snap.groups.first())
    {
        let mut vol = f64::from(g.volume_db);
        let mut pan = f64::from(g.pan);
        let mut tune = f64::from(g.tune_semitones);
        let mut kt = f64::from((g.keytrack * 100.0).clamp(0.0, 200.0));
        let mut spd = f64::from((g.speed * 100.0).clamp(10.0, 400.0));

        let v_txt = format!("{:+.1} dB", vol);
        let p_txt = fx_chain::format_pan(pan);
        let t_txt = format!("{:+.1} st", tune);
        let k_txt = format!("{:.0}%", kt);
        let s_txt = format!("{:.0}%", spd);

        let v_r = studio_knob(
            ui,
            format!("ed-{part}-sf-g{}-vol", g.index),
            "Volume",
            &v_txt,
            &mut vol,
            -60.0..=12.0,
            0.0,
        );
        let p_r = studio_knob(
            ui,
            format!("ed-{part}-sf-g{}-pan", g.index),
            "Pan",
            &p_txt,
            &mut pan,
            -1.0..=1.0,
            0.0,
        );
        let t_r = studio_knob(
            ui,
            format!("ed-{part}-sf-g{}-tune", g.index),
            "Tune",
            &t_txt,
            &mut tune,
            -24.0..=24.0,
            0.0,
        );
        let k_r = studio_knob(
            ui,
            format!("ed-{part}-sf-g{}-kt", g.index),
            "Keytrack",
            &k_txt,
            &mut kt,
            0.0..=200.0,
            100.0,
        );
        let s_r = studio_knob(
            ui,
            format!("ed-{part}-sf-g{}-spd", g.index),
            "Speed",
            &s_txt,
            &mut spd,
            10.0..=400.0,
            100.0,
        );

        let targets: Vec<usize> = if selection.edit_all_groups {
            snap.groups.iter().map(|x| x.index).collect()
        } else {
            vec![g.index]
        };

        if v_r.changed || p_r.changed || t_r.changed {
            for gi in &targets {
                out.push(Action::Edit {
                    part,
                    tx_id: drag_tx_id(part, 5, *gi, 0),
                    op: EditOp::SetGroupGainPanTune {
                        group: *gi,
                        volume_db: vol as f32,
                        pan: pan as f32,
                        tune_semitones: tune as f32,
                    },
                });
            }
        }

        // Bus routing dropdown
        let bus_names: Vec<&str> = if snap.buses.is_empty() {
            vec!["Main"]
        } else {
            snap.buses.iter().map(|b| b.name.as_str()).collect()
        };
        let cur_bus = g.bus.min(bus_names.len().saturating_sub(1));
        let cur_bus_label = bus_names.get(cur_bus).copied().unwrap_or("Main");
        let bus_r = select(
            ui,
            menu,
            &format!("ed-{part}-sf-g{}-bus", g.index),
            (cur_bus_label, "Group output bus routing"),
            &bus_names,
            Some(cur_bus),
        );
        if k_r.changed || s_r.changed || bus_r.changed.is_some() {
            let new_bus = bus_r.changed.unwrap_or(g.bus);
            for gi in &targets {
                out.push(Action::Edit {
                    part,
                    tx_id: drag_tx_id(part, 6, *gi, 0),
                    op: EditOp::SetGroupSource {
                        group: *gi,
                        keytrack: (kt / 100.0) as f32,
                        speed: (spd / 100.0) as f32,
                        bus: new_bus,
                    },
                });
            }
        }

        let m_r = latch(
            ui,
            format!("ed-{part}-sf-g{}-m", g.index),
            "M",
            "Mute group",
            g.muted,
        );
        if m_r.changed {
            for gi in &targets {
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::SetGroupMute {
                        group: *gi,
                        muted: !g.muted,
                    },
                });
            }
        }
        let solo_r = latch(
            ui,
            format!("ed-{part}-sf-g{}-s", g.index),
            "S",
            "Solo group",
            g.solo,
        );
        if solo_r.changed {
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::SetGroupSolo {
                    group: g.index,
                    solo: !g.solo,
                },
            });
        }
        let prg_r = latch(
            ui,
            format!("ed-{part}-sf-g{}-prg", g.index),
            if g.purged { "Purged" } else { "Loaded" },
            "Purge or load group samples",
            !g.purged,
        );
        if prg_r.changed {
            for gi in &targets {
                out.push(Action::Edit {
                    part,
                    tx_id: 0,
                    op: EditOp::SetGroupPurged {
                        group: *gi,
                        purged: !g.purged,
                    },
                });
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
        let source_card = col![
            row![
                section(header_title),
                caption(format!("{mode_label} · {} zones", g.zone_count))
                    .fill(secondary())
                    .lines(1),
                spacer(),
                caption("Out").fill(secondary()),
                bus_r.el.w(kontra_design::EDITOR_BUS_PICKER_W).shrink(0),
                m_r.el,
                solo_r.el,
                prg_r.el,
            ]
            .gap(TIGHT)
            .align(Align::Center)
            .w(Len::Pct(100.)),
            row![v_r.el, p_r.el, t_r.el, k_r.el, s_r.el]
                .gap(SPACE)
                .wrap()
                .w(Len::Pct(100.)),
        ]
        .gap(TIGHT)
        .pad(SPACE)
        .fill(raised())
        .stroke(hairline(), HAIR)
        .w(Len::Pct(100.));
        sections.push(source_card);

        // 2. Group Insert FX Chain (Slots 1..8)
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

        // 3. Amplifier AHDSR + Modulation Matrix side-by-side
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
        sections.push(col![env_card, mtx_card].gap(SPACE).w(Len::Pct(100.)));
    } else {
        sections.push(
            col![
                section("Instrument Workspace"),
                caption("No sample groups loaded — insert effects or scripts below.")
                    .fill(secondary()),
            ]
            .gap(TIGHT)
            .pad(SPACE)
            .fill(surface())
            .stroke(hairline(), HAIR)
            .w(Len::Pct(100.)),
        );
    }

    // 4. Instrument / Bus / Send FX Rack
    let scope_bar = fx_chain::shared_scope_bar(
        ui,
        snap,
        part,
        &mut selection.active_rack,
        &format!("ed-{part}-sf"),
    );
    let shared_title = match selection.active_rack {
        EditorRack::Inserts => "Instrument Insert FX".to_owned(),
        EditorRack::Sends => "Aux Send FX".to_owned(),
        EditorRack::Main => "Main Output FX".to_owned(),
        EditorRack::Bus(b) => snap
            .buses
            .iter()
            .find(|x| x.index == b)
            .map_or_else(|| format!("Bus {} FX", b + 1), |x| format!("{} FX", x.name)),
        EditorRack::Group(g) => format!("Group {} FX", g + 1),
    };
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
    sections.push(col![scope_bar, shared_fx].gap(TIGHT).w(Len::Pct(100.)));

    // 5. Live Script Connection Strip
    let mut scr_chips = Vec::new();
    for s in &snap.scripts {
        let dot_fill = if s.bypassed {
            secondary()
        } else if s.faults > 0 {
            Fill::from(warning())
        } else {
            ok()
        };
        let byp = latch(
            ui,
            format!("ed-{part}-sf-scr-{}-byp", s.slot),
            if s.bypassed { "Bypass" } else { "Synced" },
            "Toggle script slot bypass",
            !s.bypassed,
        );
        if byp.changed {
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::SetScriptBypass {
                    slot: s.slot,
                    bypassed: !s.bypassed,
                },
            });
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
            row![
                El::empty()
                    .w(MARK * 2.0)
                    .h(MARK * 2.0)
                    .radius(MARK)
                    .fill(dot_fill)
                    .shrink(0),
                open_r.el,
                byp.el,
            ]
            .gap(NOTCH)
            .align(Align::Center)
            .pad(edges(NOTCH, TIGHT, NOTCH, TIGHT))
            .fill(surface())
            .stroke(hairline(), HAIR),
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
        scr_chips.push(caption("No scripts attached.").fill(secondary()));
        scr_chips.push(add_scr.el);
    }
    let script_bar = row![
        caption("SCRIPT LINK").fill(accent()).shrink(0),
        row(scr_chips).gap(TIGHT).wrap().grow(1.).min_w(0),
    ]
    .gap(SPACE)
    .align(Align::Center)
    .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
    .fill(raised())
    .stroke(hairline(), HAIR)
    .w(Len::Pct(100.));
    sections.push(script_bar);

    col(sections).gap(SPACE).w(Len::Pct(100.))
}
