//! Reusable Graphite DSP FX Chain rack + dedicated `FX & Buses` console.

use kontra_design::kit;
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::prelude::*;

use super::super::Action;
use super::{drag_tx_id, emit_edit, format_pan, mix_knobs, selected_group, studio_knob};
use crate::kit::{button, container, dim, edges, htight, latch, section, select, tab, vgroup};
use crate::theme::{NOTCH, SPACE};

pub(super) fn rack_title(snap: &EditorSnapshot, rack: EditorRack) -> String {
    match rack {
        EditorRack::Inserts => "Instrument Insert FX".to_owned(),
        EditorRack::Sends => "Aux Send FX".to_owned(),
        EditorRack::Main => "Main Output FX".to_owned(),
        EditorRack::Bus(b) => snap
            .buses
            .iter()
            .find(|x| x.index == b)
            .map_or_else(|| format!("Bus {} FX", b + 1), |x| format!("{} FX", x.name)),
        EditorRack::Group(g) => format!("Group {} FX", g + 1),
    }
}

pub(super) fn rack_scope(part: u8, rack: EditorRack) -> EditScope {
    match rack {
        EditorRack::Group(group) => EditScope::Group { part, group },
        EditorRack::Bus(bus) => EditScope::Bus { part, bus },
        _ => EditScope::Rack { part, rack },
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn rack_module(
    ui: &mut Ui,
    menu: &mut Option<String>,
    snap: &EditorSnapshot,
    part: usize,
    rack: EditorRack,
    title_text: &str,
    active_slot: &mut u8,
    id_prefix: &str,
    out: &mut Vec<Action>,
) -> El {
    let scope = rack_scope(u8::try_from(part).unwrap_or(0), rack);
    let rack_slots: Vec<&EditorEffectSlot> =
        snap.effects.iter().filter(|e| e.rack == rack).collect();
    let highest = rack_slots
        .iter()
        .map(|e| usize::from(e.slot) + 1)
        .max()
        .unwrap_or(1)
        .max(rack_slots.len());
    let shown_slots = (highest + 1).min(usize::from(u8::MAX));
    if usize::from(*active_slot) >= shown_slots {
        *active_slot = 0;
    }

    let slot_tabs: Vec<El> = (0..shown_slots)
        .map(|s| {
            let s_u8 = s as u8;
            let label = match rack_slots.iter().find(|e| e.slot == s_u8).copied() {
                Some(fx) if !fx.empty && fx.bypassed => format!("{}: {} (Byp)", s + 1, fx.kind),
                Some(fx) if !fx.empty => format!("{}: {}", s + 1, fx.kind),
                _ => format!("{}: +", s + 1),
            };
            let r = tab(
                ui,
                format!("{id_prefix}-slot-{s}"),
                &label,
                *active_slot == s_u8,
            );
            if r.changed {
                *active_slot = s_u8;
            }
            r.el
        })
        .collect();

    let current = rack_slots.iter().find(|e| e.slot == *active_slot).copied();
    let current_kind = current
        .filter(|e| !e.empty)
        .map_or("(Empty)", |e| e.kind.as_str());
    let choices: Vec<&str> = std::iter::once("(Empty)")
        .chain(snap.available_effects.iter().map(String::as_str))
        .collect();
    let pick_r = select(
        ui,
        menu,
        &format!("{id_prefix}-kind-{}", *active_slot),
        (current_kind, "Select or swap DSP effect module"),
        &choices,
        choices.iter().position(|&c| c == current_kind),
    );
    if let Some(choice) = pick_r.changed {
        if choice == 0 {
            emit_edit(
                out,
                part,
                0,
                EditOp::RemoveEffect {
                    scope,
                    slot: *active_slot,
                },
            );
        } else if let Some(kind_name) = snap.available_effects.get(choice - 1) {
            emit_edit(
                out,
                part,
                0,
                EditOp::InsertEffect {
                    scope,
                    slot: *active_slot,
                    effect_kind: kind_name.clone(),
                },
            );
        }
    }

    let mut controls = vec![
        section(title_text),
        spacer(),
        pick_r.el.w(kontra_design::EDITOR_FX_PICKER_W).shrink(0),
    ];
    if let Some(fx) = current.filter(|e| !e.empty) {
        let byp_r = latch(
            ui,
            format!("{id_prefix}-byp-{}", fx.slot),
            if fx.bypassed { "Bypassed" } else { "Active" },
            "Bypass DSP slot",
            !fx.bypassed,
        );
        if byp_r.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetEffectBypass {
                    scope,
                    slot: fx.slot,
                    bypassed: !fx.bypassed,
                },
            );
        }
        let rm_r = button(ui, format!("{id_prefix}-rm-{}", fx.slot), "Remove", false);
        if rm_r.changed {
            emit_edit(
                out,
                part,
                0,
                EditOp::RemoveEffect {
                    scope,
                    slot: fx.slot,
                },
            );
        }
        controls.extend([byp_r.el, rm_r.el]);
    }

    let t = kit();
    let strip = htight(slot_tabs)
        .pad(edges(NOTCH, 0., NOTCH, 0.))
        .w(Len::Pct(100.))
        .scroll_x()
        .id(format!("{id_prefix}-slots-scroll"));
    let body_el = match current.filter(|e| !e.empty) {
        Some(fx) if !fx.params.is_empty() => {
            let knobs: Vec<El> = fx
                .params
                .iter()
                .map(|p| {
                    let mut v = f64::from(p.norm);
                    let r = studio_knob(
                        ui,
                        format!("{id_prefix}-s{}-p{}", fx.slot, p.id),
                        &p.name,
                        &p.display,
                        &mut v,
                        0.0..=1.0,
                        f64::from(p.default_norm),
                    );
                    if r.changed {
                        emit_edit(
                            out,
                            part,
                            drag_tx_id(part, 10, usize::from(fx.slot), usize::from(p.id)),
                            EditOp::SetEffectParam {
                                scope,
                                slot: fx.slot,
                                param: p.id,
                                value: v as f32,
                            },
                        );
                    }
                    r.el
                })
                .collect();
            container::well(&t, [container::strip(&t, knobs)])
        }
        Some(_) => dim("Effect loaded (no editable parameters exposed).").pad(SPACE),
        None => {
            dim("Empty slot — choose an effect from the dropdown above to insert DSP.").pad(SPACE)
        }
    };
    container::card(&t, [htight(controls).w(Len::Pct(100.)), strip, body_el])
        .id(format!("{id_prefix}-card"))
}

pub(super) fn shared_scope_bar(
    ui: &mut Ui,
    snap: &EditorSnapshot,
    active_rack: &mut EditorRack,
    id_prefix: &str,
) -> El {
    let mut tabs: Vec<El> = [
        (EditorRack::Inserts, "Inserts"),
        (EditorRack::Sends, "Sends"),
        (EditorRack::Main, "Master FX"),
    ]
    .into_iter()
    .map(|(rack, label)| {
        let r = tab(
            ui,
            format!("{id_prefix}-scope-{label}"),
            label,
            *active_rack == rack,
        );
        if r.changed {
            *active_rack = rack;
        }
        r.el
    })
    .collect();
    for b in &snap.buses {
        let rack = EditorRack::Bus(b.index);
        let label = if b.index == 0 && b.name.eq_ignore_ascii_case("Main") {
            "Main Bus"
        } else {
            b.name.as_str()
        };
        let r = tab(
            ui,
            format!("{id_prefix}-scope-bus-{}", b.index),
            label,
            *active_rack == rack,
        );
        if r.changed {
            *active_rack = rack;
        }
        tabs.push(r.el);
    }
    htight(tabs)
        .w(Len::Pct(100.))
        .scroll_x()
        .id(format!("{id_prefix}-buses-scroll"))
}

pub(super) fn console_view(
    ui: &mut Ui,
    menu: &mut Option<String>,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let grp = selected_group(selection);
    let selected_bus = match selection.active_rack {
        EditorRack::Bus(b) => Some(b),
        _ => match selection.scope {
            EditScope::Bus { bus, .. } => Some(bus),
            _ => snap.buses.first().map(|b| b.index),
        },
    };

    let mut inst_mix = [
        f64::from(snap.instrument_volume_db),
        f64::from(snap.instrument_pan),
        f64::from(snap.instrument_tune_semitones),
    ];
    let (inst_changed, [iv_el, ip_el, it_el]) = mix_knobs(
        ui,
        &format!("ed-{part}-inst"),
        ["Master Vol", "Master Pan", "Master Tune"],
        &mut inst_mix,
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

    let mut mix_children = vec![iv_el, ip_el, it_el];
    if let Some(bus) = selected_bus.and_then(|bi| snap.buses.iter().find(|b| b.index == bi)) {
        let (mut bvol, mut bpan) = (f64::from(bus.volume_db), f64::from(bus.pan));
        let (bv_t, bp_t) = (format!("{bvol:+.1} dB"), format_pan(bpan));
        let bv_r = studio_knob(
            ui,
            format!("ed-{part}-bus-{}-vol", bus.index),
            &format!("{} Vol", bus.name),
            &bv_t,
            &mut bvol,
            -60.0..=12.0,
            0.0,
        );
        let bp_r = studio_knob(
            ui,
            format!("ed-{part}-bus-{}-pan", bus.index),
            "Bus Pan",
            &bp_t,
            &mut bpan,
            -1.0..=1.0,
            0.0,
        );
        if bv_r.changed || bp_r.changed {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 2, bus.index, 0),
                EditOp::SetBusMix {
                    bus: bus.index,
                    volume_db: bvol as f32,
                    pan: bpan as f32,
                },
            );
        }
        mix_children.extend([bv_r.el, bp_r.el]);
        for (send_idx, sname, sdb) in &bus.sends {
            let mut sv = f64::from(*sdb);
            let sv_t = format!("{sv:+.1} dB");
            let sr = studio_knob(
                ui,
                format!("ed-{part}-bus-{}-send-{send_idx}", bus.index),
                sname,
                &sv_t,
                &mut sv,
                -60.0..=12.0,
                -60.0,
            );
            if sr.changed {
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 3, bus.index, usize::from(*send_idx)),
                    EditOp::SetBusSend {
                        bus: bus.index,
                        send: *send_idx,
                        level_db: sv as f32,
                    },
                );
            }
            mix_children.push(sr.el);
        }
    }

    let t = kit();
    let mix_card = container::card(
        &t,
        [
            section("Master & Bus Mixer"),
            container::strip(&t, mix_children),
        ],
    );
    let group_label = snap.groups.get(grp).map_or_else(
        || "Group Insert FX".to_owned(),
        |g| format!("Group {} Insert FX · {}", g.index + 1, g.name),
    );
    let group_fx = rack_module(
        ui,
        menu,
        snap,
        part,
        EditorRack::Group(grp),
        &group_label,
        &mut selection.group_fx_slot,
        &format!("ed-{part}-fxc-grp-{grp}"),
        out,
    );
    let scope_bar = shared_scope_bar(
        ui,
        snap,
        &mut selection.active_rack,
        &format!("ed-{part}-fxc"),
    );
    let shared_title = rack_title(snap, selection.active_rack);
    let shared_fx = rack_module(
        ui,
        menu,
        snap,
        part,
        selection.active_rack,
        &shared_title,
        &mut selection.rack_fx_slot,
        &format!("ed-{part}-fxc-shared"),
        out,
    );
    vgroup([mix_card, group_fx, scope_bar, shared_fx]).w(Len::Pct(100.))
}
