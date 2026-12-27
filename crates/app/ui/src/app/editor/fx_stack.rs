//! The vertical stack of a rack's effects, shared by `Edit → FX` and `Edit → Setup`.
//!
//! Only loaded slots are drawn, as `Plane::Panel` cards on `Plane::Stage` in the order they run,
//! each with the shared [`fx_visual::effect_editor`]. The searchable `+ Add effect` stands at the
//! foot. The parameters of a group's effects take a pulled modulator (`mod_link::target`).

use std::collections::HashSet;

use kontra_design::icons::Icon;
use kontra_design::ui::{self, EffectKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, SPACE, TIGHT, a11y_button};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::behavior::{Cx, Edit, Reorder, Target};
use morf_kit::container::strip_nowrap;
use morf_kit::{Face, Ink, Tokens, Tone, Type, activated, insertion_bar, label};

use super::super::Action;
use super::fx_visual::{self, EFFECT_FAMILIES, FxFace, effect_family};
use super::mod_link::{self, LinkCx};
use super::widgets::{WorkbenchUiState, emit_edit, target_groups};

/// Maximum number of insert slots per rack (`0..8`).
pub(super) const MAX_SLOTS: u8 = 8;

pub(super) const DEFAULT_EFFECTS: [&str; 16] = [
    "LP Filter",
    "HP Filter",
    "BP Filter",
    "Ladder Filter",
    #[cfg(feature = "compat")]
    "Solid EQ",
    #[cfg(not(feature = "compat"))]
    "Console EQ",
    "Compressor",
    "Limiter",
    #[cfg(feature = "compat")]
    "Transient Master",
    #[cfg(not(feature = "compat"))]
    "Transient Shaper",
    "Tape Saturator",
    "Tube Amp",
    "Chorus",
    "Flanger",
    "Phaser",
    "Delay",
    "Convolution Reverb",
    "Stereo Modeler",
];

/// The height of an effect's plot.
const PLOT_H: f32 = CONTROL * 6.0;
/// Opacity of a bypassed effect body.
const BYPASSED: f32 = 0.62;
/// Opacity of disabled controls (`8 / 8 slots full`, boundary reorder arrows).
const DISABLED: f32 = 0.42;

/// Whether `e` holds a real loaded effect (not an empty slot).
#[must_use]
pub(super) const fn is_loaded(e: &EditorEffectSlot) -> bool {
    !e.empty && !e.kind.is_empty()
}

/// Counts populated effect slots in `rack`.
#[must_use]
pub(super) fn count_active(snap: &EditorSnapshot, rack: EditorRack) -> usize {
    snap.effects
        .iter()
        .filter(|e| e.rack == rack && is_loaded(e))
        .count()
}

/// Orders `names` into [`EFFECT_FAMILIES`] buckets for `ui::effect_picker`.
#[must_use]
fn categorized_kinds<'a>(names: &'a [String]) -> Vec<EffectKind<'a>> {
    let mut out = Vec::with_capacity(names.len());
    for &family in &EFFECT_FAMILIES {
        for name in names {
            if effect_family(name) == family {
                out.push(EffectKind {
                    name: name.as_str(),
                    family,
                });
            }
        }
    }
    out
}

/// Canonical entry point for mounting the active FX stack on `Edit → Setup` (`W12-1`) or anywhere
/// a rack stack is embedded. Signature preserved verbatim for `W12-1`.
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let scope = EditScope::Rack {
        part: u8::try_from(part).unwrap_or(0),
        rack: selection.active_rack,
    };
    let (body, picker) = render_rack_stack(
        ui,
        t,
        snap,
        part,
        selection.active_rack,
        scope,
        &format!("ed-{part}-fxc-rack"),
        &mut selection.rack_fx_slot,
        selection.edit_all_groups,
        state,
        out,
    );
    stack([body, picker])
}

/// Renders the vertical Phase Plant / Falcon stack of active FX module cards and returns
/// `(stack_body, picker_overlay)` so callers inside scroll containers can hoist `picker_overlay`.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_rack_stack(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    rack: EditorRack,
    scope: EditScope,
    prefix: &str,
    picked: &mut u8,
    edit_all_groups: bool,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> (El, El) {
    let mut active: Vec<&EditorEffectSlot> = snap
        .effects
        .iter()
        .filter(|e| e.rack == rack && is_loaded(e))
        .collect();
    active.sort_by_key(|e| e.slot);

    let collapse_key = format!("ed-{part}-fx-collapsed");
    let mut collapsed = ui.local::<HashSet<(EditorRack, u8)>>(&collapse_key).clone();

    // Vertical drag-to-reorder across active module cards via shared `morf_kit::behavior::Reorder`.
    let card_ids: Vec<Id> = active
        .iter()
        .map(|fx| Id::from(format!("{prefix}-card-{}", fx.slot)))
        .collect();
    let handle_ids: Vec<Id> = active
        .iter()
        .map(|fx| Id::from(format!("{prefix}-slot-{}", fx.slot)))
        .collect();
    let reorder_id = Id::from(format!("{prefix}-reorder"));
    let (card_rects, insertion) = if active.len() > 1 {
        let mut cx = Cx::new(ui);
        let rects = cx.rects(&card_ids);
        let target = Target::new(reorder_id).handles(&handle_ids);
        let drag = cx.run(target, &Reorder::vertical(&rects), &mut ());
        for edit in drag.out {
            match edit {
                Edit::Begin { before } => state.fx_reorder_from = Some((scope, before)),
                Edit::Commit { before, after } => {
                    if before != after
                        && let (Some(from_fx), Some(to_fx)) =
                            (active.get(before), active.get(after))
                    {
                        emit_edit(
                            out,
                            part,
                            0,
                            EditOp::MoveEffect {
                                scope,
                                from: from_fx.slot,
                                to: to_fx.slot,
                            },
                        );
                        *picked = to_fx.slot;
                        state.selected_fx_slot = Some(usize::from(to_fx.slot));
                    }
                    state.fx_reorder_from = None;
                }
                Edit::Cancel { .. } => state.fx_reorder_from = None,
                Edit::Preview { .. } => {}
            }
        }
        let ins = cx.state::<Reorder<'_>>(reorder_id).insertion();
        (rects, ins)
    } else {
        if state.fx_reorder_from.is_some_and(|(s, _)| s == scope) {
            state.fx_reorder_from = None;
        }
        (Vec::new(), None)
    };

    let mut stack_items: Vec<El> = Vec::with_capacity(active.len() * 2 + 2);
    {
        for (idx, fx) in active.iter().enumerate() {
            if idx > 0 {
                stack_items.push(flow_connector(t));
            }
            let prev_slot = idx
                .checked_sub(1)
                .and_then(|i| active.get(i))
                .map(|e| e.slot);
            let next_slot = active.get(idx + 1).map(|e| e.slot);
            let is_collapsed = collapsed.contains(&(rack, fx.slot));
            let (card, toggled_fold) = module_card(
                ui,
                t,
                snap,
                part,
                scope,
                prefix,
                fx,
                (prev_slot, next_slot),
                is_collapsed,
                picked,
                edit_all_groups,
                state,
                out,
            );
            if toggled_fold {
                if is_collapsed {
                    collapsed.remove(&(rack, fx.slot));
                } else {
                    collapsed.insert((rack, fx.slot));
                }
            }
            stack_items.push(card);
        }
    }
    *ui.local::<HashSet<(EditorRack, u8)>>(&collapse_key) = collapsed;

    if !active.is_empty() {
        stack_items.push(row([]).h(SPACE).shrink(0));
    }

    let first_free = (0u8..MAX_SLOTS).find(|s| !active.iter().any(|e| e.slot == *s));
    let (footer, picker_overlay) = add_effect_footer(
        ui,
        t,
        snap,
        part,
        scope,
        prefix,
        active.len(),
        first_free,
        picked,
        state,
        out,
    );
    stack_items.push(footer);

    let container_rect = ui.rect(prefix);
    let body = col(stack_items).align(Align::Stretch).pad(SPACE).id(prefix);
    let body = match (insertion, container_rect) {
        (Some(at), Some(bounds)) => {
            let marker = insertion_bar(
                t,
                morf::prelude::Axis::Y,
                Ink::Tone(Tone::Accent),
                bounds,
                &card_rects,
                at,
                t.stroke.hairline,
                0.08,
                0.92,
            );
            stack![body, marker]
        }
        _ => body,
    };
    (body, picker_overlay)
}

/// Subtle serial-flow connector between stacked FX module cards on `Plane::Stage`.
fn flow_connector(t: &Tokens) -> El {
    let arrow = label(t, "\u{2193}")
        .ty(Type::Micro)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .shrink(0);
    row([arrow]).center().h(SPACE + TIGHT).shrink(0)
}

/// Renders one active FX module card (`Plane::Panel`) with power toggle, slot index, reorder
/// arrows, collapse chevron, danger remove, response curve plot, and breathable `ui::fields`
/// parameters wired to `mod_link::target`.
#[allow(clippy::too_many_arguments)]
fn module_card(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    scope: EditScope,
    prefix: &str,
    fx: &EditorEffectSlot,
    neighbors: (Option<u8>, Option<u8>),
    is_collapsed: bool,
    picked: &mut u8,
    edit_all_groups: bool,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> (El, bool) {
    let slot = fx.slot;
    let (prev_active, next_active) = neighbors;

    // Header: Power/Bypass switch
    let byp_id = format!("{prefix}-byp-{slot}");
    let mut enabled = !fx.bypassed;
    let byp = ui::switch(ui, t, &byp_id, SwitchKind::Plain, "On", &mut enabled, true);
    if byp.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetEffectBypass {
                scope,
                slot,
                bypassed: !enabled,
            },
        );
    }

    // Header: Slot index + effect kind (clickable to select this module)
    let slot_id = format!("{prefix}-slot-{slot}");
    if activated(ui, &slot_id) {
        *picked = slot;
        state.selected_fx_slot = Some(usize::from(slot));
    }
    let idx_label = label(t, slot_badge(fx.rack, slot))
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .shrink(0);
    let title_tone = if fx.bypassed {
        TextTone::Secondary
    } else {
        TextTone::Primary
    };
    let name_el = ui::text(t, &fx.kind, TextSize::Body, title_tone).shrink(0);
    let title_hit = strip_nowrap(t, [idx_label, name_el])
        .shrink(0)
        .cursor(Cursor::Pointer)
        .control(a11y_button(format!(
            "Select {} in slot {}",
            fx.kind,
            slot + 1
        )))
        .id(&slot_id);
    let head_start = strip_nowrap(
        t,
        [
            byp.el.tip(if fx.bypassed {
                "Enable effect"
            } else {
                "Bypass effect"
            }),
            title_hit,
        ],
    );

    // Header: Move Up / Move Down / Collapse / Remove
    let can_up = slot > 0;
    let can_down = slot + 1 < MAX_SLOTS;
    let up_id = format!("{prefix}-mv-l-{slot}");
    let down_id = format!("{prefix}-mv-r-{slot}");
    let fold_id = format!("{prefix}-fold-{slot}");
    let rem_id = format!("{prefix}-rem-{slot}");

    let up = ui::press(ui, t, &up_id, Some(Icon::Up), "Move up", PressTone::Quiet);
    if up.changed && can_up {
        let to = prev_active.unwrap_or_else(|| slot.saturating_sub(1));
        emit_edit(
            out,
            part,
            0,
            EditOp::MoveEffect {
                scope,
                from: slot,
                to,
            },
        );
        *picked = to;
        state.selected_fx_slot = Some(usize::from(to));
    }
    let down = ui::press(
        ui,
        t,
        &down_id,
        Some(Icon::Down),
        "Move down",
        PressTone::Quiet,
    );
    if down.changed && can_down {
        let to = next_active.unwrap_or_else(|| (slot + 1).min(MAX_SLOTS - 1));
        emit_edit(
            out,
            part,
            0,
            EditOp::MoveEffect {
                scope,
                from: slot,
                to,
            },
        );
        *picked = to;
        state.selected_fx_slot = Some(usize::from(to));
    }
    let fold = ui::press(
        ui,
        t,
        &fold_id,
        Some(if is_collapsed {
            Icon::Right
        } else {
            Icon::Down
        }),
        if is_collapsed {
            "Expand module"
        } else {
            "Collapse module"
        },
        PressTone::Quiet,
    );
    let rem = ui::press(
        ui,
        t,
        &rem_id,
        Some(Icon::Close),
        "Remove effect",
        PressTone::Danger,
    );
    if rem.changed {
        emit_edit(out, part, 0, EditOp::RemoveEffect { scope, slot });
    }

    let up_el = if can_up {
        up.el
    } else {
        up.el.opacity(DISABLED)
    };
    let down_el = if can_down {
        down.el
    } else {
        down.el.opacity(DISABLED)
    };
    let head_end = ui::tight([up_el, down_el, fold.el, rem.el]);
    let head = ui::head(t, Plane::Panel, head_start, head_end);

    if is_collapsed {
        let card = ui::region(t, Plane::Panel, head)
            .shrink(0)
            .id(format!("{prefix}-card-{slot}"));
        let card = if *picked == slot && state.selected_fx_slot == Some(usize::from(slot)) {
            ui::framed(t, card)
        } else {
            card
        };
        return (card, fold.changed);
    }

    let id = format!("{prefix}-s-{slot}");
    let face = FxFace {
        id: &id,
        plot_id: &format!("{prefix}-plot-{slot}"),
        plot_h: PLOT_H,
    };
    let groups = match fx.rack {
        EditorRack::Group(group) => target_groups(snap, edit_all_groups, group),
        _ => Vec::new(),
    };
    let (body, edits) = fx_visual::effect_editor(ui, t, &face, fx, &mut |ui, pm, el| {
        let EditorRack::Group(group) = fx.rack else {
            return el;
        };
        let Some(target) = mod_link::effect_target(fx.slot, &pm.name) else {
            return el;
        };
        let cx = LinkCx {
            part,
            group,
            groups: &groups,
            snap,
        };
        let socket = format!("{id}-p-{}-mod", pm.id);
        mod_link::target(ui, t, cx, &mut state.mod_link, (&socket, &target), el, out)
    });
    for edit in edits {
        let tx = edit.tx(part, fx);
        emit_edit(out, part, tx, edit.op(scope, slot));
    }
    let body = if fx.bypassed {
        body.opacity(BYPASSED)
    } else {
        body
    };

    let card = ui::region(t, Plane::Panel, ui::down(t, [head, body]))
        .shrink(0)
        .id(format!("{prefix}-card-{slot}"));
    (card, fold.changed)
}

/// Bottom-of-stack `+ Add effect` trigger backed by shared searchable `ui::effect_picker`.
#[allow(clippy::too_many_arguments)]
fn add_effect_footer(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    scope: EditScope,
    prefix: &str,
    active_count: usize,
    first_free: Option<u8>,
    picked: &mut u8,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> (El, El) {
    let add_id = format!("{prefix}-add");
    let Some(free_slot) = first_free else {
        if state.fx_picker_target.is_some_and(|(s, _)| s == scope) {
            state.fx_picker.close();
            state.fx_picker_target = None;
        }
        let disabled_lbl = ui::text(t, "+ Add effect", TextSize::Body, TextTone::Secondary)
            .opacity(DISABLED)
            .id(&add_id);
        let full_hint = fact(t, "8 / 8 slots full");
        let bar = ui::head(t, Plane::Panel, disabled_lbl, full_hint)
            .shrink(0)
            .tip("All 8 effect slots are occupied");
        return (bar, row([]).overlay());
    };

    let add = ui::press(ui, t, &add_id, None, "+ Add effect", PressTone::Quiet);
    if add.changed {
        let same_open =
            state.fx_picker.open && state.fx_picker_target.is_some_and(|(s, _)| s == scope);
        if same_open {
            state.fx_picker.close();
            state.fx_picker_target = None;
        } else {
            state.fx_picker_target = Some((scope, free_slot));
            state.fx_picker.show();
        }
    }

    let mut overlay = row([]).overlay();
    if let Some((target_scope, target_slot)) = state.fx_picker_target
        && target_scope == scope
        && state.fx_picker.open
    {
        let fallback_owned: Vec<String>;
        let names: &[String] = if snap.available_effects.is_empty() {
            fallback_owned = DEFAULT_EFFECTS.iter().map(|&s| s.to_owned()).collect();
            &fallback_owned
        } else {
            &snap.available_effects
        };
        let kinds = categorized_kinds(names);
        let (el, chosen) = ui::effect_picker(ui, t, &add_id, &mut state.fx_picker, &kinds);
        if let Some(idx) = chosen
            && let Some(kind) = kinds.get(idx)
        {
            emit_edit(
                out,
                part,
                0,
                EditOp::InsertEffect {
                    scope,
                    slot: target_slot,
                    effect_kind: kind.name.to_owned(),
                },
            );
            *picked = target_slot;
            state.selected_fx_slot = Some(usize::from(target_slot));
            state.fx_picker_target = None;
        } else if !state.fx_picker.open {
            state.fx_picker_target = None;
        } else {
            overlay = el;
        }
    }

    let count = if active_count > 0 {
        fact(t, &format!("{active_count} / {MAX_SLOTS}"))
    } else {
        row([])
    };
    let bar = ui::head(t, Plane::Panel, add.el, count).shrink(0);
    (bar, overlay)
}

fn fact(t: &Tokens, s: &str) -> El {
    ui::text(t, s, TextSize::Caption, TextTone::Secondary)
}

/// Slot index badge (`01`, `02`, ...; with `pre` / `post` side of the amp for Group slots).
#[must_use]
pub(super) fn slot_badge(rack: EditorRack, slot: u8) -> String {
    let stage = match rack {
        EditorRack::Group(_) if slot < 4 => " pre",
        EditorRack::Group(_) => " post",
        _ => "",
    };
    format!("{:02}{stage}", slot + 1)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn slot_badge_labels_group_pre_and_post_amplifier() {
        assert_eq!(slot_badge(EditorRack::Group(1), 0), "01 pre");
        assert_eq!(slot_badge(EditorRack::Group(1), 3), "04 pre");
        assert_eq!(slot_badge(EditorRack::Group(1), 4), "05 post");
        assert_eq!(slot_badge(EditorRack::Bus(0), 3), "04");
    }
}
