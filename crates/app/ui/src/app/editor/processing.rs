//! Processing pillar: AudioGraph / FX Rack slot editor, Unified Modulation
//! Matrix with live `ModTelemetry` meters, and MPE / Per-Note Expression curve.

use kontra_protocol::edit::{EditOp, EditScope, EditorSelection, EditorSnapshot};
use morf::prelude::*;

use super::super::Action;
use crate::kit::{button, edges, latch, section};
use crate::kit_editor::bipolar_bar;
use crate::theme::{HAIR, SPACE, TIGHT, hairline, secondary};

pub(super) fn view(
    ui: &mut Ui,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let scope = selection.scope;
    let selected_group = match scope {
        EditScope::Group { group, .. } | EditScope::Zone { group, .. } => group,
        _ => 0,
    };

    let add_fx_r = button(ui, format!("ed-{part}-fx-add"), "+ Insert FX", false);
    if add_fx_r.changed {
        out.push(Action::Edit {
            part,
            tx_id: 0,
            op: EditOp::InsertEffect {
                scope,
                slot: u8::try_from(snap.effects.len()).unwrap_or(u8::MAX),
                effect_kind: "Svf".to_owned(),
            },
        });
    }
    let mut fx_items = vec![
        row![section("Signal Chain / FX Rack"), spacer(), add_fx_r.el]
            .gap(SPACE)
            .align(Align::Center)
            .w(Len::Pct(100.)),
    ];
    if snap.effects.is_empty() {
        fx_items.push(body("No active insert effects on this scope.".to_owned()).fill(secondary()));
    } else {
        for fx in &snap.effects {
            let byp_r = latch(
                ui,
                format!("ed-{part}-fx-{}-byp", fx.slot),
                if fx.bypassed { "Bypassed" } else { "Active" },
                "Toggle effect bypass",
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
            let rm_r = button(ui, format!("ed-{part}-fx-{}-rm", fx.slot), "Remove", false);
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
            let mut param_badges = Vec::new();
            for (pid, pname, pval, pinned) in fx.params.iter().take(4) {
                let pin_r = latch(
                    ui,
                    format!("ed-{part}-fx-{}-p-{pid}", fx.slot),
                    &format!("{pname}: {pval:.2}"),
                    "Pin parameter override",
                    *pinned,
                );
                if pin_r.changed {
                    out.push(Action::Edit {
                        part,
                        tx_id: 0,
                        op: EditOp::PinOverride {
                            scope,
                            param: *pid,
                            pinned: !*pinned,
                        },
                    });
                }
                param_badges.push(pin_r.el);
            }
            let card = col![
                row![
                    body(format!("{}. {}", fx.slot + 1, fx.kind))
                        .lines(1)
                        .grow(1.),
                    byp_r.el,
                    rm_r.el,
                ]
                .gap(TIGHT)
                .align(Align::Center)
                .w(Len::Pct(100.)),
                row(param_badges).gap(TIGHT).wrap(),
            ]
            .gap(TIGHT)
            .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
            .fill(Role::Raised)
            .stroke(hairline())
            .stroke_width(HAIR)
            .w(Len::Pct(100.));
            fx_items.push(card);
        }
    }
    let fx_pane = col(fx_items)
        .gap(TIGHT)
        .pad(SPACE)
        .grow(1.)
        .min_w(0)
        .fill(Role::Surface)
        .stroke(hairline())
        .stroke_width(HAIR);

    let add_mod_r = button(ui, format!("ed-{part}-mod-add"), "+ Add Route", false);
    if add_mod_r.changed {
        out.push(Action::Edit {
            part,
            tx_id: 0,
            op: EditOp::AddModRoute {
                group: selected_group,
                source: "NoteExpr::Slide".to_owned(),
                target: "FilterCutoff".to_owned(),
                depth: 0.5,
            },
        });
    }
    let mut mod_items = vec![
        row![section("Modulation Matrix & MPE"), spacer(), add_mod_r.el]
            .gap(SPACE)
            .align(Align::Center)
            .w(Len::Pct(100.)),
    ];
    let routes: Vec<_> = snap
        .mod_routes
        .iter()
        .filter(|r| r.group == selected_group)
        .collect();
    if routes.is_empty() {
        mod_items.push(
            body("No modulation routes on this group. Click + Add Route to wire LFO, Envelope, or MPE."
                .to_owned())
            .fill(secondary()),
        );
    } else {
        for r in routes {
            let byp_r = latch(
                ui,
                format!("ed-{part}-mod-{}-byp", r.index),
                if r.bypassed { "Off" } else { "On" },
                "Toggle modulation bypass",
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
            let rm_r = button(ui, format!("ed-{part}-mod-{}-rm", r.index), "×", false);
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
            let origin = if r.script_driven { " · Script" } else { "" };
            let r_el = row![
                body(format!("{} → {}{origin}", r.source, r.target))
                    .lines(1)
                    .min_w(0)
                    .grow(1.),
                bipolar_bar(r.depth, 0.0),
                byp_r.el,
                rm_r.el,
            ]
            .gap(TIGHT)
            .align(Align::Center)
            .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
            .fill(Role::Raised)
            .stroke(hairline())
            .stroke_width(HAIR)
            .w(Len::Pct(100.));
            mod_items.push(r_el);
        }
    }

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
    let curve_label = caption(format!(
        "MPE Curve: [{:.2}, {:.2}, {:.2}, {:.2}, {:.2}]",
        snap.mpe_curve[0],
        snap.mpe_curve[1],
        snap.mpe_curve[2],
        snap.mpe_curve[3],
        snap.mpe_curve[4],
    ))
    .fill(secondary())
    .lines(1);
    mod_items.push(
        row![curve_label, spacer(), lin_r.el, exp_r.el]
            .gap(TIGHT)
            .align(Align::Center)
            .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
            .w(Len::Pct(100.)),
    );

    let mod_pane = col(mod_items)
        .gap(TIGHT)
        .pad(SPACE)
        .grow(1.)
        .min_w(0)
        .fill(Role::Surface)
        .stroke(hairline())
        .stroke_width(HAIR);

    row![fx_pane, mod_pane].gap(SPACE).w(Len::Pct(100.))
}
