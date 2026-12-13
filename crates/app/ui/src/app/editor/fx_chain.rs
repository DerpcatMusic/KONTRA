//! Reusable Graphite DSP FX Chain rack (slots 1..8 with Add/Swap/Remove,
//! Bypass, and full live physical knob grid) + dedicated `FX & Buses` console.

use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::prelude::*;

use super::super::Action;
use super::{drag_tx_id, studio_knob};
use crate::kit::{button, edges, latch, section, select, tab};
use crate::theme::{HAIR, NOTCH, SPACE, TIGHT, hairline, raised, secondary, surface, well};

/// Converts an [`EditorRack`] to its [`EditScope`] for `EditOp` emission.
pub(super) fn rack_scope(part: u8, rack: EditorRack) -> EditScope {
    match rack {
        EditorRack::Group(group) => EditScope::Group { part, group },
        EditorRack::Bus(bus) => EditScope::Bus { part, bus },
        _ => EditScope::Rack { part, rack },
    }
}

/// Renders one interactive 8-slot DSP FX rack module with slot tabs,
/// Add/Swap/Remove FX type dropdown, Bypass toggle, and live physical knobs.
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
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let scope = rack_scope(part_u8, rack);

    let rack_slots: Vec<&EditorEffectSlot> =
        snap.effects.iter().filter(|e| e.rack == rack).collect();

    let highest_slot = rack_slots
        .iter()
        .map(|e| usize::from(e.slot) + 1)
        .max()
        .unwrap_or(1)
        .max(rack_slots.len());
    let shown_slots = (highest_slot + 1).min(usize::from(u8::MAX));
    if usize::from(*active_slot) >= shown_slots {
        *active_slot = 0;
    }

    // Slot selector strip (1..8)
    let mut slot_tabs = Vec::with_capacity(shown_slots);
    for s in 0..shown_slots {
        let s_u8 = s as u8;
        let found = rack_slots.iter().find(|e| e.slot == s_u8).copied();
        let label = match found {
            Some(fx) if !fx.empty => {
                if fx.bypassed {
                    format!("{}: {} (Byp)", s + 1, fx.kind)
                } else {
                    format!("{}: {}", s + 1, fx.kind)
                }
            }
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
        slot_tabs.push(r.el);
    }

    let current = rack_slots.iter().find(|e| e.slot == *active_slot).copied();
    let current_kind = current
        .filter(|e| !e.empty)
        .map_or("(Empty)", |e| e.kind.as_str());

    // Type selector dropdown: "(Empty)" + all available IR effect kinds
    let mut choices: Vec<&str> = Vec::with_capacity(snap.available_effects.len() + 1);
    choices.push("(Empty)");
    for k in &snap.available_effects {
        choices.push(k.as_str());
    }
    let selected_idx = choices.iter().position(|&c| c == current_kind);
    let pick_r = select(
        ui,
        menu,
        &format!("{id_prefix}-kind-{}", *active_slot),
        (current_kind, "Select or swap DSP effect module"),
        &choices,
        selected_idx,
    );
    if let Some(choice) = pick_r.changed {
        if choice == 0 {
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::RemoveEffect {
                    scope,
                    slot: *active_slot,
                },
            });
        } else if let Some(kind_name) = snap.available_effects.get(choice - 1) {
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::InsertEffect {
                    scope,
                    slot: *active_slot,
                    effect_kind: kind_name.clone(),
                },
            });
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
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::SetEffectBypass {
                    scope,
                    slot: fx.slot,
                    bypassed: !fx.bypassed,
                },
            });
        }
        let rm_r = button(ui, format!("{id_prefix}-rm-{}", fx.slot), "Remove", false);
        if rm_r.changed {
            out.push(Action::Edit {
                part,
                tx_id: 0,
                op: EditOp::RemoveEffect {
                    scope,
                    slot: fx.slot,
                },
            });
        }
        controls.push(byp_r.el);
        controls.push(rm_r.el);
    }

    let header = row(controls)
        .gap(TIGHT)
        .align(Align::Center)
        .w(Len::Pct(100.));

    let strip = row(slot_tabs)
        .gap(TIGHT)
        .pad(edges(NOTCH, 0., NOTCH, 0.))
        .w(Len::Pct(100.))
        .scroll_x()
        .id(format!("{id_prefix}-slots-scroll"));

    // Live DSP parameter knobs for the selected slot
    let body_el = match current.filter(|e| !e.empty) {
        Some(fx) if !fx.params.is_empty() => {
            let mut knobs = Vec::with_capacity(fx.params.len());
            for p in &fx.params {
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
                    out.push(Action::Edit {
                        part,
                        tx_id: drag_tx_id(part, 10, usize::from(fx.slot), usize::from(p.id)),
                        op: EditOp::SetEffectParam {
                            scope,
                            slot: fx.slot,
                            param: p.id,
                            value: v as f32,
                        },
                    });
                }
                knobs.push(r.el);
            }
            row(knobs)
                .gap(SPACE)
                .wrap()
                .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
                .fill(well())
                .stroke(hairline(), HAIR)
                .w(Len::Pct(100.))
        }
        Some(_) => caption("Effect loaded (no editable parameters exposed).")
            .fill(secondary())
            .pad(SPACE),
        None => caption("Empty slot — choose an effect from the dropdown above to insert DSP.")
            .fill(secondary())
            .pad(SPACE),
    };

    col![header, strip, body_el]
        .gap(TIGHT)
        .pad(SPACE)
        .fill(surface())
        .stroke(hairline(), HAIR)
        .w(Len::Pct(100.))
}

/// Renders the shared rack scope selector pills (`Inserts` | `Sends` | `Main` | `Bus 1..N`).
pub(super) fn shared_scope_bar(
    ui: &mut Ui,
    snap: &EditorSnapshot,
    _part: usize,
    active_rack: &mut EditorRack,
    id_prefix: &str,
) -> El {
    let mut tabs = Vec::new();
    for (rack, label) in [
        (EditorRack::Inserts, "Inserts".to_owned()),
        (EditorRack::Sends, "Sends".to_owned()),
        (EditorRack::Main, "Master FX".to_owned()),
    ] {
        let r = tab(
            ui,
            format!("{id_prefix}-scope-{label}"),
            &label,
            *active_rack == rack,
        );
        if r.changed {
            *active_rack = rack;
        }
        tabs.push(r.el);
    }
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
    row(tabs)
        .gap(TIGHT)
        .w(Len::Pct(100.))
        .scroll_x()
        .id(format!("{id_prefix}-buses-scroll"))
}

/// Full `FX & Buses` console pillar: Instrument Master + Bus Mix & Sends +
/// Group Insert FX Rack + Shared Instrument/Bus/Send FX Rack.
pub(super) fn console_view(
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
    let selected_bus = match selection.active_rack {
        EditorRack::Bus(b) => Some(b),
        _ => match selection.scope {
            EditScope::Bus { bus, .. } => Some(bus),
            _ => snap.buses.first().map(|b| b.index),
        },
    };

    // Instrument Master strip
    let mut inst_vol = f64::from(snap.instrument_volume_db);
    let mut inst_pan = f64::from(snap.instrument_pan);
    let mut inst_tune = f64::from(snap.instrument_tune_semitones);
    let iv_text = format!("{:+.1} dB", inst_vol);
    let ip_text = format_pan(inst_pan);
    let it_text = format!("{:+.1} st", inst_tune);
    let iv_r = studio_knob(
        ui,
        format!("ed-{part}-inst-vol"),
        "Master Vol",
        &iv_text,
        &mut inst_vol,
        -60.0..=12.0,
        0.0,
    );
    let ip_r = studio_knob(
        ui,
        format!("ed-{part}-inst-pan"),
        "Master Pan",
        &ip_text,
        &mut inst_pan,
        -1.0..=1.0,
        0.0,
    );
    let it_r = studio_knob(
        ui,
        format!("ed-{part}-inst-tune"),
        "Master Tune",
        &it_text,
        &mut inst_tune,
        -24.0..=24.0,
        0.0,
    );
    if iv_r.changed || ip_r.changed || it_r.changed {
        out.push(Action::Edit {
            part,
            tx_id: drag_tx_id(part, 1, 0, 0),
            op: EditOp::SetInstrumentMix {
                volume_db: inst_vol as f32,
                pan: inst_pan as f32,
                tune_semitones: inst_tune as f32,
            },
        });
    }

    let mut mix_children = vec![iv_r.el, ip_r.el, it_r.el];

    if let Some(bus) = selected_bus.and_then(|bi| snap.buses.iter().find(|b| b.index == bi)) {
        let mut bvol = f64::from(bus.volume_db);
        let mut bpan = f64::from(bus.pan);
        let bv_text = format!("{:+.1} dB", bvol);
        let bp_text = format_pan(bpan);
        let bv_r = studio_knob(
            ui,
            format!("ed-{part}-bus-{}-vol", bus.index),
            &format!("{} Vol", bus.name),
            &bv_text,
            &mut bvol,
            -60.0..=12.0,
            0.0,
        );
        let bp_r = studio_knob(
            ui,
            format!("ed-{part}-bus-{}-pan", bus.index),
            "Bus Pan",
            &bp_text,
            &mut bpan,
            -1.0..=1.0,
            0.0,
        );
        if bv_r.changed || bp_r.changed {
            out.push(Action::Edit {
                part,
                tx_id: drag_tx_id(part, 2, bus.index, 0),
                op: EditOp::SetBusMix {
                    bus: bus.index,
                    volume_db: bvol as f32,
                    pan: bpan as f32,
                },
            });
        }
        mix_children.push(bv_r.el);
        mix_children.push(bp_r.el);

        for (send_idx, sname, sdb) in &bus.sends {
            let mut sv = f64::from(*sdb);
            let sv_text = format!("{:+.1} dB", sv);
            let sr = studio_knob(
                ui,
                format!("ed-{part}-bus-{}-send-{send_idx}", bus.index),
                sname,
                &sv_text,
                &mut sv,
                -60.0..=12.0,
                -60.0,
            );
            if sr.changed {
                out.push(Action::Edit {
                    part,
                    tx_id: drag_tx_id(part, 3, bus.index, usize::from(*send_idx)),
                    op: EditOp::SetBusSend {
                        bus: bus.index,
                        send: *send_idx,
                        level_db: sv as f32,
                    },
                });
            }
            mix_children.push(sr.el);
        }
    }

    let mix_card = col![
        section("Master & Bus Mixer"),
        row(mix_children).gap(SPACE).wrap().w(Len::Pct(100.)),
    ]
    .gap(TIGHT)
    .pad(SPACE)
    .fill(raised())
    .stroke(hairline(), HAIR)
    .w(Len::Pct(100.));

    let group_label = snap.groups.get(selected_group).map_or_else(
        || "Group Insert FX".to_owned(),
        |g| format!("Group {} Insert FX · {}", g.index + 1, g.name),
    );
    let group_fx = rack_module(
        ui,
        menu,
        snap,
        part,
        EditorRack::Group(selected_group),
        &group_label,
        &mut selection.group_fx_slot,
        &format!("ed-{part}-fxc-grp-{selected_group}"),
        out,
    );

    let scope_bar = shared_scope_bar(
        ui,
        snap,
        part,
        &mut selection.active_rack,
        &format!("ed-{part}-fxc"),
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

    col![mix_card, group_fx, scope_bar, shared_fx]
        .gap(SPACE)
        .w(Len::Pct(100.))
}

pub(super) fn format_pan(pan: f64) -> String {
    let pct = (pan * 100.0).round() as i32;
    if pct.abs() <= 1 {
        "C".to_owned()
    } else if pct < 0 {
        format!("L{}", -pct)
    } else {
        format!("R{pct}")
    }
}
