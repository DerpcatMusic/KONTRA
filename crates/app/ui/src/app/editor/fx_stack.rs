//! Canonical Phase Plant / Falcon vertical stack of active FX modules, shared by `Edit → FX` and
//! `Edit → Setup`, plus the unified 7-family effect classifier shared with the Console Mixer.
//!
//! Only populated slots are rendered as breathable `Plane::Panel` module cards separated on
//! `Plane::Stage` with serial flow connectors (`01 ↓ 02 ↓ 03`), a single searchable/writable
//! `+ Add Effect` trigger (`ui::effect_picker`) at the foot, and KURV drag-to-modulate sockets
//! (`mod_link::target`) on modulatable Group FX parameters.

use std::collections::HashSet;
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use kontra_design::icons::Icon;
use kontra_design::ui::{
    self, EffectKind, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone,
};
use kontra_design::{CONTROL, SPACE, TIGHT, a11y_button};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorParam, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::behavior::{Cx, Edit, Reorder, Target};
use morf_kit::container::{block_of, cells, strip_nowrap};
use morf_kit::{Face, Ink, ScalarValue, Tokens, Tone, Type, activated, insertion_bar, label};
use morf_kit_data::{BipolarMeter, bars, curve_filled, ruler};

use super::super::Action;
use super::mod_link::{self, LinkCx};
use super::modulation::{CURVE_WASH, plot, typed};
use super::widgets::{WorkbenchUiState, drag_tx_id, emit_edit, is_spoken, target_groups};

/// Maximum number of insert slots per rack (`0..8`).
pub(super) const MAX_SLOTS: u8 = 8;

/// Canonical family order shown in the searchable `ui::effect_picker` when the query is empty.
pub(in crate::app) const EFFECT_FAMILIES: [&str; 7] = [
    "Filter",
    "EQ",
    "Dynamics",
    "Drive",
    "Modulation",
    "Space",
    "Utility",
];

pub(super) const DEFAULT_EFFECTS: [&str; 16] = [
    "LP Filter",
    "HP Filter",
    "BP Filter",
    "Ladder Filter",
    "Solid EQ",
    "Compressor",
    "Limiter",
    "Transient Master",
    "Tape Saturator",
    "Tube Amp",
    "Chorus",
    "Flanger",
    "Phaser",
    "Delay",
    "Convolution Reverb",
    "Stereo Modeler",
];

const CURVE_SAMPLES: usize = 240;
/// Width of the left breathable parameter rail beside an effect's curve plot.
const RAIL_W: f32 = CONTROL * 7.5;
/// Above this count (e.g. multi-band EQ), parameters stand in a 3-column table beneath the curve.
const RAIL_ROWS: usize = 8;
/// Minimum height of an effect's response curve plot.
const PLOT_H: f32 = CONTROL * 4.0;
/// Opacity of a bypassed effect body.
const BYPASSED: f32 = 0.62;
/// Opacity of disabled controls (`8 / 8 slots full`, boundary reorder arrows).
const DISABLED: f32 = 0.42;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FxVisualKind {
    FilterEq,
    Dynamics,
    Waveshaper,
    Reverb,
    Delay,
    StereoImager,
    Modulation,
}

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

/// Human-readable label for a rack stage (used in empty states and breadcrumbs).
#[must_use]
pub(super) fn stage_label(snap: &EditorSnapshot, rack: EditorRack) -> String {
    match rack {
        EditorRack::Group(g) => {
            let name = snap
                .groups
                .iter()
                .find(|x| x.index == g)
                .map_or("Group", |x| x.name.as_str());
            format!("Group ({name})")
        }
        EditorRack::Bus(b) => {
            let name = snap
                .buses
                .iter()
                .find(|x| x.index == b)
                .map_or("Bus", |x| x.name.as_str());
            format!("Bus ({name})")
        }
        EditorRack::Inserts => "Inserts".to_owned(),
        EditorRack::Sends => "Sends".to_owned(),
        EditorRack::Main => "Main".to_owned(),
    }
}

/// Maps any Kontakt / KONTRA effect name into one of the 7 canonical studio families:
/// `Filter`, `EQ`, `Dynamics`, `Drive`, `Modulation`, `Space`, `Utility`.
#[must_use]
pub(in crate::app) fn effect_family(kind: &str) -> &'static str {
    let k = kind.to_ascii_lowercase();
    if k.contains("eq") {
        "EQ"
    } else if k.contains("filter")
        || k.contains("formant")
        || k.contains("ladder")
        || k.contains("svf")
        || k.contains("wah")
        || k.contains("spectral")
        || k.starts_with("lp ")
        || k.starts_with("hp ")
        || k.starts_with("bp ")
        || k.contains("notch")
        || k.contains("pole")
    {
        "Filter"
    } else if k.contains("comp")
        || k.contains("limit")
        || k.contains("gate")
        || k.contains("transient")
        || k.contains("maxim")
        || k.contains("strip")
        || k.contains("expand")
        || k.contains("de-ess")
    {
        "Dynamics"
    } else if k.contains("drive")
        || k.contains("sat")
        || k.contains("tape")
        || k.contains("dist")
        || k.contains("bite")
        || k.contains("clip")
        || k.contains("shaper")
        || k.contains("tube")
        || k.contains("amp")
        || k.contains("fuzz")
        || k.contains("preamp")
        || k.contains("cabinet")
        || k.contains("chainsaw")
        || k.contains("lo-fi")
        || k.contains("lofi")
        || k.contains("crush")
        || k.contains("skream")
        || k.contains("twang")
        || k.contains("van51")
        || k.contains("jump")
        || k.contains("hot solo")
        || k.contains("ring")
    {
        "Drive"
    } else if k.contains("reverb")
        || k.contains("convol")
        || k.contains("delay")
        || k.contains("echo")
        || k.contains("grain")
        || k.contains("room")
        || k.contains("hall")
        || k.contains("plate")
        || k.contains("spring")
        || k.contains("replika")
        || k.contains("raum")
        || k.contains("psyche")
        || k.contains("flair")
    {
        "Space"
    } else if k.contains("chorus")
        || k.contains("flang")
        || k.contains("phas")
        || k.contains("rotar")
        || k.contains("vibrat")
        || k.contains("tremol")
        || k.contains("detun")
        || k.contains("gater")
        || k.contains("ensemble")
        || k.contains("comb")
        || k.contains("auto-pan")
        || k.contains("freq shift")
    {
        "Modulation"
    } else {
        "Utility"
    }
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
    if active.is_empty() {
        let stage = stage_label(snap, rack);
        let msg = row![ui::text(
            t,
            format!("No effects on {stage}"),
            TextSize::Caption,
            TextTone::Secondary,
        )]
        .align(Align::Center)
        .pad(SPACE);
        let empty_card = ui::section(t, &stage, fact(t, "0 / 8"), msg)
            .shrink(0)
            .id(format!("{prefix}-empty"));
        stack_items.push(empty_card);
    } else {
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

    // Breathing room before the + Add Effect footer on Plane::Stage.
    stack_items.push(row([]).h(SPACE).shrink(0));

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

    // Body: Response curve plot + breathable ui::fields parameters wired to mod_link::target
    let canvas = render_effect_visual(t, fx)
        .grow(1.0)
        .min_h(PLOT_H)
        .id(format!("{prefix}-plot-{slot}"));
    let params: Vec<El> = fx
        .params
        .iter()
        .map(|pm| {
            render_effect_param(
                ui,
                t,
                snap,
                part,
                scope,
                prefix,
                fx,
                pm,
                edit_all_groups,
                state,
                out,
            )
        })
        .collect();
    let params_id = format!("{prefix}-params-{slot}");

    let body = if params.is_empty() {
        ui::region(t, Plane::Well, canvas).min_h(PLOT_H)
    } else if params.len() <= RAIL_ROWS {
        let rail_params = ui::fields(t, RAIL_W - SPACE * 2.0, params).id(&params_id);
        ui::rail(t, RAIL_W, rail_params, canvas).min_h(PLOT_H)
    } else {
        // Multi-band EQ / dense effect: clean recessed curve over breathable 3-column band rows.
        let mut rows = Vec::new();
        let mut iter = params.into_iter().peekable();
        while iter.peek().is_some() {
            let mut line: Vec<El> = iter
                .by_ref()
                .take(3)
                .map(|el| el.grow(1.0).shrink(1.0).basis(0.0).min_w(0))
                .collect();
            while line.len() < 3 {
                line.push(row([]).grow(1.0).shrink(1.0).basis(0.0).min_w(0));
            }
            rows.push(cells(t, line).shrink(0));
        }
        let table = ui::region(
            t,
            Plane::Panel,
            block_of(t, rows).align(Align::Stretch).pad(SPACE),
        )
        .shrink(0)
        .id(&params_id);
        let plot_region = ui::region(t, Plane::Well, canvas).min_h(PLOT_H);
        ui::down(t, [plot_region, table])
    };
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

/// Renders one FX parameter cell using the right [`ParamKind`] (`Level`, `Box`, or `Bar`) and
/// wraps modulatable Group FX parameters with [`mod_link::target`].
#[allow(clippy::too_many_arguments)]
fn render_effect_param(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    scope: EditScope,
    prefix: &str,
    fx: &EditorEffectSlot,
    pm: &EditorParam,
    edit_all_groups: bool,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let id = format!("{prefix}-s-{}-p-{}", fx.slot, pm.id);
    let at = pm.norm;
    let readout = if pm.display.is_empty() {
        format!("{:.0}%", at * 100.0)
    } else {
        pm.display.clone()
    };
    let kind = classify_param_kind(&pm.name, &readout);
    let bipolar = kind == ParamKind::Bar && is_bipolar_param(&pm.name, &readout);
    let percent = typed(&readout, 100.0)
        .is_some_and(|n| readout.ends_with('%') && (n - f64::from(at)).abs() < 0.01);
    let mut val = f64::from(at);
    let mut sv = ScalarValue::new(&id, &mut val, 0.0..=1.0)
        .label(pm.name.clone())
        .default(f64::from(pm.default_norm))
        .bipolar(bipolar)
        .format_with(move |_| readout.clone());
    sv = if percent {
        sv.parse(|s| typed(s, 100.0))
    } else {
        sv.no_parse()
    };
    let cell = ui::param(ui, t, kind, &mut sv, None);
    drop(sv);
    if cell.changed {
        let op = EditOp::SetEffectParam {
            scope,
            slot: fx.slot,
            param: pm.id,
            value: val as f32,
        };
        let tx = drag_tx_id(part, 20, usize::from(fx.slot), usize::from(pm.id));
        emit_edit(out, part, tx, op);
    }

    if let EditorRack::Group(group) = fx.rack
        && let Some(target_name) = mod_link::effect_target(fx.slot, &pm.name)
    {
        let groups = target_groups(snap, edit_all_groups, group);
        let cx = LinkCx {
            part,
            group,
            groups: &groups,
            snap,
        };
        let sock_id = format!("{id}-mod");
        return mod_link::target(
            ui,
            t,
            cx,
            &mut state.mod_link,
            (&sock_id, &target_name),
            cell.el,
            out,
        );
    }
    cell.el
}

/// Classifies an FX parameter into `Level` (dB), `Box` (Hz/ms/ratio/Q/pitch/time), or `Bar`
/// (mix/wet/dry/depth/pan/drive/resonance).
#[must_use]
fn classify_param_kind(name: &str, readout: &str) -> ParamKind {
    let trimmed = readout.trim();
    if trimmed.ends_with("dB") || trimmed.ends_with("db") {
        return ParamKind::Level;
    }
    if is_spoken(name, readout) {
        return ParamKind::Box;
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains("gain")
        || lower.contains("level")
        || lower.contains("volume")
        || lower.contains("thresh")
        || lower.contains("ceiling")
        || lower.contains("makeup")
        || lower.contains("output")
    {
        return ParamKind::Level;
    }
    if lower.contains("freq")
        || lower.contains("cutoff")
        || lower.contains("time")
        || lower.contains("attack")
        || lower.contains("release")
        || lower.contains("hold")
        || lower.contains("decay")
        || lower.contains("ratio")
        || lower.contains("rate")
        || lower.contains("speed")
        || lower.contains("delay")
        || lower.contains("predelay")
        || lower.contains("pitch")
        || lower.contains("tune")
        || lower.contains("phase")
    {
        return ParamKind::Box;
    }
    ParamKind::Bar
}

#[must_use]
fn is_bipolar_param(name: &str, readout: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("pan")
        || lower.contains("bal")
        || lower.contains("asym")
        || lower.contains("bias")
        || lower.contains("rotate")
        || readout.starts_with('L')
        || readout.starts_with('R')
        || readout == "C"
}

/// Bottom-of-stack `+ Add Effect` trigger backed by shared searchable `ui::effect_picker`.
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
        let disabled_lbl = ui::text(t, "+ Add Effect", TextSize::Body, TextTone::Secondary)
            .opacity(DISABLED)
            .id(&add_id);
        let full_hint = fact(t, "8 / 8 slots full");
        let bar = ui::head(t, Plane::Panel, disabled_lbl, full_hint)
            .shrink(0)
            .tip("All 8 effect slots are occupied");
        return (bar, row([]).overlay());
    };

    let add = ui::press(ui, t, &add_id, None, "+ Add Effect", PressTone::Primary);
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

    let count = fact(t, &format!("{active_count} / {MAX_SLOTS}"));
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

// --- Pure Mathematical DSP Curve Evaluators (Unit-Tested) ---

const QUARTERS: [f64; 3] = [0.25, 0.5, 0.75];

fn over_axis<S: Into<String>>(
    t: &Tokens,
    plot_el: El,
    marks: impl IntoIterator<Item = (f64, S)>,
) -> El {
    let marks = marks
        .into_iter()
        .map(|(x, name)| (x as f32, name.into()))
        .collect();
    col![plot_el.flex(1.0).min_h(0), ruler(t, marks).shrink(0)].align(Align::Stretch)
}

fn hz_marks<const N: usize>(marks: [(f64, &str); N]) -> [(f64, &str); N] {
    marks.map(|(hz, name)| (freq_to_x(hz), name))
}

fn render_effect_visual(t: &Tokens, fx: &EditorEffectSlot) -> El {
    let ink = t.tone(if fx.bypassed { Tone::Dim } else { Tone::Accent });
    let quiet = t.tone(Tone::Dim);
    let hz_grid = || {
        [50.0, 100.0, 200.0, 500.0, 1e3, 2e3, 5e3, 1e4]
            .map(freq_to_x)
            .to_vec()
    };
    let (kind, params) = (&fx.kind, &fx.params);

    match classify_effect(kind) {
        FxVisualKind::FilterEq => {
            let response = plot(t, ink)
                .curve(compute_filter_eq_curve(kind, params, CURVE_SAMPLES))
                .grid([1.0, 2.0, 4.0, 5.0].map(|n| n / 6.0).to_vec(), hz_grid())
                .zero(0.5);
            let marks = [
                (20.0, "20"),
                (100.0, "100"),
                (500.0, "500"),
                (1e3, "1k"),
                (5e3, "5k"),
                (1e4, "10k"),
            ];
            over_axis(t, response.el(), hz_marks(marks))
        }
        FxVisualKind::Dynamics => {
            let data = compute_dynamics_curve(kind, params, CURVE_SAMPLES);
            let grid = [0.2, 0.4, 0.6, 0.8].to_vec();
            let transfer = plot(t, ink)
                .curve(data.transfer)
                .own(data.reference, quiet)
                .reduction(vec![data.reduction])
                .edge_color(quiet)
                .grid(grid.clone(), grid)
                .zero(0.5);
            let marks = [
                (0.0, "-60 dB"),
                (1.0 / 3.0, "-40"),
                (2.0 / 3.0, "-20"),
                (1.0, "0 dB"),
            ];
            let gr = BipolarMeter::from_tokens(t, -data.gr_preview)
                .colors(ink, ink)
                .el()
                .flex(1.0)
                .h(SPACE);
            let gr = strip_nowrap(t, [fact(t, "GR").shrink(0), gr])
                .pad((SPACE, 0.0))
                .h(CONTROL)
                .shrink(0);
            let screen = over_axis(t, transfer.el(), marks).flex(1.0).min_h(0);
            ui::down(t, [screen, gr])
        }
        FxVisualKind::Waveshaper => {
            let ws = compute_waveshaper_curve(kind, params, CURVE_SAMPLES);
            let grid = vec![0.25, 0.75];
            let transfer = plot(t, ink)
                .curve(ws.transfer)
                .own(ws.reference, quiet)
                .grid(grid.clone(), grid)
                .zero(0.5);
            let harmonics: Vec<(f32, Color)> = ws
                .harmonics
                .iter()
                .enumerate()
                .map(|(i, &level)| {
                    (
                        level,
                        if i == 0 {
                            t.tone(Tone::Hairline)
                        } else {
                            quiet
                        },
                    )
                })
                .collect();
            let harmonics = col![
                bars(t, &harmonics, Tone::Well).flex(1.0).min_h(0),
                row![fact(t, "Harmonics")].center().shrink(0)
            ]
            .align(Align::Stretch)
            .flex(1.0)
            .min_w(0);
            let transfer_col = col![transfer.el().flex(1.0).min_h(0)]
                .align(Align::Stretch)
                .flex(3.0)
                .min_w(0);
            ui::across(t, [transfer_col, harmonics]).min_h(0)
        }
        FxVisualKind::Reverb => {
            let rev = compute_reverb_decay(params, CURVE_SAMPLES);
            let decay = plot(t, ink)
                .curve(rev.lf_decay)
                .own(rev.hf_decay, quiet)
                .grid(QUARTERS.to_vec(), [0.2, 0.4, 0.6, 0.8].to_vec())
                .zero(0.96);
            let marks = [
                (0.0, "0 ms".to_owned()),
                (0.25, rev.tick_25),
                (0.5, rev.tick_50),
                (1.0, rev.tick_100),
            ];
            over_axis(t, decay.el(), marks)
        }
        FxVisualKind::Delay => {
            let dly = compute_delay_taps(kind, params);
            let (near, far) = (t.tone(Tone::Hairline), Plane::Control.color(t));
            let taps: Vec<(f32, Color)> = dly
                .taps
                .iter()
                .map(|&(level, right)| (level, if right { far } else { near }))
                .collect();
            let envelope: Arc<[(f32, f32)]> = Arc::from(dly.envelope);
            let tone = if fx.bypassed { Tone::Dim } else { Tone::Accent };
            let echoes = stack![
                bars(t, &taps, Tone::Well).full(),
                curve_filled(t, envelope, tone, t.stroke.regular, CURVE_WASH).full()
            ];
            let marks = [
                (0.0, "Dry".to_owned()),
                (0.33, dly.tick_a),
                (0.66, dly.tick_b),
                (1.0, dly.tick_c),
            ];
            over_axis(t, echoes, marks)
        }
        FxVisualKind::StereoImager => {
            let st = compute_stereo_imager(params, CURVE_SAMPLES);
            let field = plot(t, ink)
                .curve(st.field_lobe)
                .own(st.field_axis, quiet)
                .grid(QUARTERS.to_vec(), QUARTERS.to_vec())
                .zero(0.95);
            let balance = BipolarMeter::from_tokens(t, st.balance)
                .colors(ink, ink)
                .el()
                .w(Len::Fill)
                .h(SPACE)
                .shrink(0);
            let field = col![field.el().flex(1.0).min_h(0), balance]
                .align(Align::Stretch)
                .flex(2.0)
                .min_w(0);
            let width = plot(t, ink)
                .curve(st.width_curve)
                .grid(QUARTERS.to_vec(), hz_grid())
                .zero(0.5);
            let marks = [(50.0, "50"), (500.0, "500"), (5e3, "5k")];
            let width = over_axis(t, width.el(), hz_marks(marks));
            ui::across(t, [field, width.flex(3.0).min_w(0)])
        }
        FxVisualKind::Modulation => {
            let data = compute_modulation_curve(kind, params, CURVE_SAMPLES);
            let sweep = plot(t, ink)
                .curve(data.primary)
                .own(data.secondary, quiet)
                .grid(QUARTERS.to_vec(), QUARTERS.to_vec())
                .zero(0.5);
            let marks = [(0.0, data.x0), (0.5, data.x50), (1.0, data.x100)];
            over_axis(t, sweep.el(), marks)
        }
    }
}

fn classify_effect(kind: &str) -> FxVisualKind {
    let k = kind.to_ascii_lowercase();
    if k.contains("eq")
        || k.contains("filter")
        || k.contains("formant")
        || k.contains("ladder")
        || k.contains("svf")
        || k.contains("wah")
        || k.contains("cabinet")
        || k.contains("spectral")
    {
        FxVisualKind::FilterEq
    } else if k.contains("comp")
        || k.contains("limit")
        || k.contains("gate")
        || k.contains("transient")
        || k.contains("maxim")
        || k.contains("strip")
    {
        FxVisualKind::Dynamics
    } else if k.contains("drive")
        || k.contains("sat")
        || k.contains("tape")
        || k.contains("dist")
        || k.contains("bite")
        || k.contains("clip")
        || k.contains("shaper")
        || k.contains("tube")
        || k.contains("amp")
        || k.contains("fuzz")
        || k.contains("preamp")
        || k.contains("chainsaw")
        || k.contains("lo-fi")
        || k.contains("crush")
        || k.contains("ring")
    {
        FxVisualKind::Waveshaper
    } else if k.contains("reverb") || k.contains("convol") {
        FxVisualKind::Reverb
    } else if k.contains("delay") || k.contains("grain") {
        FxVisualKind::Delay
    } else if k.contains("stereo") || k.contains("imager") || k.contains("surround") {
        FxVisualKind::StereoImager
    } else {
        FxVisualKind::Modulation
    }
}

fn find_param_norm(params: &[EditorParam], needles: &[&str]) -> Option<f64> {
    for &needle in needles {
        if let Some(p) = params
            .iter()
            .find(|p| p.name.to_ascii_lowercase().contains(needle))
        {
            return Some(f64::from(p.norm).clamp(0.0, 1.0));
        }
    }
    None
}

fn log_map(norm: f64, lo: f64, hi: f64) -> f64 {
    lo * (hi / lo).powf(norm.clamp(0.0, 1.0))
}

fn freq_to_x(hz: f64) -> f64 {
    (hz.clamp(20.0, 20_000.0) / 20.0).ln() / (20_000.0_f64 / 20.0).ln()
}

fn x_to_freq(x: f64) -> f64 {
    20.0 * (20_000.0_f64 / 20.0).powf(x.clamp(0.0, 1.0))
}

fn db_to_plot_y(db: f64, span_db: f64) -> f64 {
    (0.5 - db / (2.0 * span_db)).clamp(0.03, 0.97)
}

fn bell_db(f: f64, f0: f64, gain_db: f64, q: f64) -> f64 {
    if gain_db.abs() < 1e-4 {
        return 0.0;
    }
    let r = (f / f0.max(10.0)).max(1e-6);
    let a = 10.0_f64.powf(gain_db / 40.0);
    let u = (r - 1.0 / r) * q.max(0.2);
    let mag_sq = (u * u + a * a) / (u * u + 1.0 / (a * a));
    10.0 * mag_sq.max(1e-9).log10()
}

fn compute_filter_eq_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> Vec<(f64, f64)> {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let is_eq = k.contains("eq");
    let is_formant = k.contains("formant") || k.contains("wah");

    let mut pts = Vec::with_capacity(n);
    if is_eq {
        struct EqBandDef {
            freq_keys: &'static [&'static str],
            gain_keys: &'static [&'static str],
            q_keys: &'static [&'static str],
            default_hz: f64,
        }
        const BAND_DEFS: [EqBandDef; 4] = [
            EqBandDef {
                freq_keys: &["low freq", "b1 freq"],
                gain_keys: &["low gain", "b1 gain"],
                q_keys: &["low q"],
                default_hz: 100.0,
            },
            EqBandDef {
                freq_keys: &["lomid freq", "b2 freq"],
                gain_keys: &["lomid gain", "b2 gain"],
                q_keys: &["lomid q"],
                default_hz: 450.0,
            },
            EqBandDef {
                freq_keys: &["himid freq", "b3 freq"],
                gain_keys: &["himid gain", "b3 gain"],
                q_keys: &["himid q"],
                default_hz: 2_200.0,
            },
            EqBandDef {
                freq_keys: &["high freq", "b4 freq"],
                gain_keys: &["high gain", "b4 gain"],
                q_keys: &["high q"],
                default_hz: 8_500.0,
            },
        ];
        let bands: Vec<(f64, f64, f64)> = BAND_DEFS
            .iter()
            .map(|def| {
                let f0 = find_param_norm(params, def.freq_keys)
                    .map_or(def.default_hz, |v| log_map(v, 20.0, 20_000.0));
                let g = find_param_norm(params, def.gain_keys).map_or(0.0, |v| (v - 0.5) * 48.0);
                let q = find_param_norm(params, def.q_keys).map_or(1.2, |v| log_map(v, 0.3, 12.0));
                (f0, g, q)
            })
            .collect();
        let hp_hz = find_param_norm(params, &["hp freq"])
            .filter(|&v| v > 0.01)
            .map(|v| log_map(v, 20.0, 2_000.0));
        let lp_hz = find_param_norm(params, &["lp freq"])
            .filter(|&v| v < 0.99)
            .map(|v| log_map(v, 1_000.0, 20_000.0));

        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let f = x_to_freq(x);
            let mut db = 0.0;
            for &(f0, g, q) in &bands {
                db += bell_db(f, f0, g, q);
            }
            if let Some(hp) = hp_hz {
                db -= 10.0 * (1.0 + (hp / f).powi(4)).log10();
            }
            if let Some(lp) = lp_hz {
                db -= 10.0 * (1.0 + (f / lp).powi(4)).log10();
            }
            pts.push((x, db_to_plot_y(db, 18.0)));
        }
        return pts;
    }

    if is_formant {
        let talk = find_param_norm(params, &["talk", "cutoff", "freq"]).unwrap_or(0.5);
        let sharp = find_param_norm(params, &["sharp", "res", "q"]).unwrap_or(0.5);
        let size = find_param_norm(params, &["size"]).unwrap_or(0.5);
        let scale = 0.65 + 0.7 * size;
        let f1 = (280.0 + 520.0 * (talk * PI).sin()) * scale;
        let f2 = (850.0 + 1_450.0 * talk) * scale;
        let f3 = (2_200.0 + 900.0 * (1.0 - talk)) * scale;
        let q = 2.0 + 7.5 * sharp;
        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let f = x_to_freq(x);
            let db = bell_db(f, f1, 11.0, q)
                + bell_db(f, f2, 9.5, q * 1.1)
                + bell_db(f, f3, 6.5, q * 1.2)
                - 4.0;
            pts.push((x, db_to_plot_y(db, 18.0)));
        }
        return pts;
    }

    let cutoff = find_param_norm(params, &["cutoff", "freq", "tone"])
        .map_or(2_400.0, |v| log_map(v, 20.0, 20_000.0));
    let q = find_param_norm(params, &["res", "q"]).map_or(0.85, |v| log_map(v, 0.5, 14.0));
    let gain_db = find_param_norm(params, &["gain"]).map_or(0.0, |v| (v - 0.5) * 24.0);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(1.0);
    let is_hp = k.contains("hp") || k.contains("high");
    let is_bp = k.contains("bp") || k.contains("band");
    let steep = k.contains("ladder") || k.contains("cascade") || k.contains("4p");

    let d = 1.0 / q.max(0.35);
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let f = x_to_freq(x);
        let r = f / cutoff.max(20.0);
        let denom = ((1.0 - r * r).powi(2) + (r * d).powi(2)).sqrt().max(1e-6);
        let mut mag = if is_hp {
            (r * r) / denom
        } else if is_bp {
            (r * d) / denom
        } else {
            1.0 / denom
        };
        if steep {
            mag *= 1.0 / (1.0 + r.powi(4)).sqrt();
        }
        let blended = (1.0 - mix) + mix * mag;
        let db = 20.0 * blended.max(1e-3).log10() + gain_db * 0.25;
        pts.push((x, db_to_plot_y(db, 18.0)));
    }
    pts
}

struct DynamicsCurveData {
    transfer: Vec<(f64, f64)>,
    reference: Vec<(f64, f64)>,
    reduction: Vec<(f64, f64)>,
    gr_preview: f32,
}

fn compute_dynamics_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> DynamicsCurveData {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let mut transfer = Vec::with_capacity(n);
    let mut reference = Vec::with_capacity(n);
    let mut reduction = Vec::with_capacity(n);

    if k.contains("transient") {
        let atk = find_param_norm(params, &["attack"]).map_or(0.0, |v| (v - 0.5) * 2.0);
        let sus = find_param_norm(params, &["sustain"]).map_or(0.0, |v| (v - 0.5) * 2.0);
        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let base = if x < 0.08 {
                (x / 0.08) * 0.78
            } else {
                0.78 * (-3.8 * (x - 0.08)).exp()
            };
            let atk_env = (-((x - 0.08) / 0.06).powi(2)).exp();
            let sus_env = if x > 0.14 {
                ((x - 0.14) / 0.2).min(1.0)
            } else {
                0.0
            };
            let shaped =
                (base * (1.0 + 0.48 * atk * atk_env + 0.45 * sus * sus_env)).clamp(0.0, 0.96);
            reference.push((x, (0.94 - base * 0.88).clamp(0.04, 0.96)));
            transfer.push((x, (0.94 - shaped * 0.88).clamp(0.04, 0.96)));
            reduction.push((x, 0.94));
        }
        return DynamicsCurveData {
            transfer,
            reference,
            reduction,
            gr_preview: (atk.abs().max(sus.abs()) * 0.7) as f32,
        };
    }

    let is_limiter = k.contains("limit") || k.contains("maxim");
    let is_gate = k.contains("gate");

    let thresh_db = if is_limiter {
        find_param_norm(params, &["ceiling", "thresh"]).map_or(-6.0, |v| -24.0 + 24.0 * v)
    } else {
        find_param_norm(params, &["thresh"]).map_or(-18.0, |v| -60.0 + 60.0 * v)
    };
    let ratio = if is_limiter {
        100.0
    } else {
        find_param_norm(params, &["ratio"]).map_or(4.0, |v| log_map(v, 1.0, 20.0))
    };
    let knee_db = if is_limiter {
        2.0
    } else {
        find_param_norm(params, &["knee"]).map_or(6.0, |v| 24.0 * v)
    };
    let input_boost = if is_limiter {
        find_param_norm(params, &["input", "drive"]).map_or(6.0, |v| 24.0 * v)
    } else {
        0.0
    };
    let makeup_db = find_param_norm(params, &["makeup", "gain"])
        .map_or(0.0, |v| -12.0 + 36.0 * v)
        .clamp(-12.0, 18.0);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(1.0);

    let mut max_gr_db = 0.0_f64;
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let in_db = -60.0 + 60.0 * x;
        let driven_db = (in_db + input_boost).min(12.0);
        let out_wet = if is_gate {
            if in_db >= thresh_db {
                in_db
            } else {
                let below = thresh_db - in_db;
                (thresh_db - below * ratio.min(12.0)).max(-60.0)
            }
        } else {
            let diff = driven_db - thresh_db;
            if knee_db > 0.01 && 2.0 * diff.abs() <= knee_db {
                let d = diff + knee_db * 0.5;
                driven_db + ((1.0 / ratio) - 1.0) * d * d / (2.0 * knee_db)
            } else if diff > 0.0 {
                thresh_db + diff / ratio
            } else {
                driven_db
            }
        };
        let out_db = (in_db + mix * (out_wet - in_db) + makeup_db * 0.35).clamp(-60.0, 0.0);
        let gr = (driven_db.min(0.0) - out_wet).max(0.0);
        max_gr_db = max_gr_db.max(gr);

        let ref_y = (1.0 - x).clamp(0.03, 0.97);
        let out_y = (1.0 - (out_db + 60.0) / 60.0).clamp(0.03, 0.97);
        let gr_y = (0.5 + (gr / 30.0) * 0.45).clamp(0.5, 0.95);

        reference.push((x, ref_y));
        transfer.push((x, out_y));
        reduction.push((x, gr_y));
    }

    DynamicsCurveData {
        transfer,
        reference,
        reduction,
        gr_preview: (max_gr_db / 24.0).clamp(0.0, 1.0) as f32,
    }
}

struct WaveshaperData {
    transfer: Vec<(f64, f64)>,
    reference: Vec<(f64, f64)>,
    harmonics: [f32; 6],
}

fn compute_waveshaper_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> WaveshaperData {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let drive_norm = find_param_norm(
        params,
        &["drive", "gain", "sustain", "sat", "amount", "bits"],
    )
    .unwrap_or(0.55);
    let asym = find_param_norm(params, &["asym", "bias"]).map_or(0.0, |v| (v - 0.5) * 0.9);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(1.0);
    let is_lofi = k.contains("lo-fi") || k.contains("crush");
    let is_clip = k.contains("clip") || k.contains("fuzz") || k.contains("bite");

    let eval_shaper = |x: f64| -> f64 {
        let wet = if is_lofi {
            let steps = (2.0 + 10.0 * (1.0 - drive_norm)).round().max(2.0);
            (x * steps).round() / steps
        } else if is_clip {
            let g = 1.0 + 11.0 * drive_norm;
            let s = g * (x + asym * x * x);
            (s / (1.0 + s.abs().powf(2.5)).powf(1.0 / 2.5)).clamp(-1.0, 1.0)
        } else {
            let g = 1.0 + 7.5 * drive_norm;
            let norm_denom = g.tanh().max(1e-4);
            ((g * (x + asym * x * x)).tanh() - (g * asym * 0.0).tanh()) / norm_denom
        };
        ((1.0 - mix) * x + mix * wet).clamp(-1.0, 1.0)
    };

    let mut transfer = Vec::with_capacity(n);
    let mut reference = Vec::with_capacity(n);
    for i in 0..n {
        let u = i as f64 / (n - 1) as f64;
        let x = u * 2.0 - 1.0;
        let y = eval_shaper(x);
        reference.push((u, (0.5 - 0.44 * x).clamp(0.04, 0.96)));
        transfer.push((u, (0.5 - 0.44 * y).clamp(0.04, 0.96)));
    }

    let mut harmonics = [0.0_f32; 6];
    let dft_n = 64;
    let mut h1 = 1e-6_f64;
    for (idx, slot) in harmonics.iter_mut().enumerate() {
        let h = (idx + 1) as f64;
        let (mut re, mut im) = (0.0, 0.0);
        for s in 0..dft_n {
            let theta = TAU * (s as f64) / (dft_n as f64);
            let y = eval_shaper(theta.sin());
            re += y * (h * theta).cos();
            im += y * (h * theta).sin();
        }
        let mag = (re * re + im * im).sqrt() / (dft_n as f64);
        if idx == 0 {
            h1 = mag.max(1e-4);
            *slot = 0.88;
        } else {
            *slot = ((mag / h1).powf(0.45) * 0.95).clamp(0.04, 0.95) as f32;
        }
    }

    WaveshaperData {
        transfer,
        reference,
        harmonics,
    }
}

struct ReverbDecayData {
    lf_decay: Vec<(f64, f64)>,
    hf_decay: Vec<(f64, f64)>,
    tick_25: String,
    tick_50: String,
    tick_100: String,
}

fn compute_reverb_decay(params: &[EditorParam], n_pts: usize) -> ReverbDecayData {
    let n = n_pts.max(8);
    let decay_s =
        find_param_norm(params, &["decay", "time", "size"]).map_or(2.2, |v| log_map(v, 0.15, 12.0));
    let predelay_ms = find_param_norm(params, &["pre"]).map_or(18.0, |v| 250.0 * v);
    let damping = find_param_norm(params, &["damp"]).unwrap_or(0.45);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(0.45);

    let total_s = (decay_s + predelay_ms / 1000.0).max(0.25);
    let pre_frac = ((predelay_ms / 1000.0) / total_s).clamp(0.0, 0.35);

    let mut lf_decay = Vec::with_capacity(n);
    let mut hf_decay = Vec::with_capacity(n);
    let hf_tau = (decay_s * (1.0 - 0.72 * damping)).max(0.05);

    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let t_s = x * total_s;
        let (lf, hf) = if x < pre_frac {
            let er = if i == 0 { 0.85 } else { 0.08 * mix };
            (er, er * 0.9)
        } else {
            let dt = (t_s - predelay_ms / 1000.0).max(0.0);
            let scale = 0.35 + 0.62 * mix;
            let a_lf = scale * (-2.6 * dt / decay_s).exp();
            let a_hf = scale * (-2.6 * dt / hf_tau).exp();
            (a_lf, a_hf)
        };
        lf_decay.push((x, (0.94 - 0.86 * lf).clamp(0.05, 0.95)));
        hf_decay.push((x, (0.94 - 0.86 * hf).clamp(0.05, 0.95)));
    }

    let fmt_s = |s: f64| {
        if s < 1.0 {
            format!("{:.0} ms", s * 1000.0)
        } else {
            format!("{s:.1} s")
        }
    };
    ReverbDecayData {
        lf_decay,
        hf_decay,
        tick_25: fmt_s(total_s * 0.25),
        tick_50: fmt_s(total_s * 0.5),
        tick_100: fmt_s(total_s),
    }
}

struct DelayTapsData {
    taps: Vec<(f32, bool)>,
    envelope: Vec<(f32, f32)>,
    tick_a: String,
    tick_b: String,
    tick_c: String,
}

fn compute_delay_taps(kind: &str, params: &[EditorParam]) -> DelayTapsData {
    let k = kind.to_ascii_lowercase();
    let is_dual = k.contains("dual");
    let time_ms =
        find_param_norm(params, &["time l", "time"]).map_or(280.0, |v| log_map(v, 10.0, 1500.0));
    let fb_l = find_param_norm(params, &["fb l", "feedback"]).map_or(0.45, |v| v * 0.92);
    let fb_r = find_param_norm(params, &["fb r", "cross"]).map_or(fb_l * 0.88, |v| v * 0.92);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(0.4);

    let tap_count = 12usize;
    let mut taps = Vec::with_capacity(tap_count);
    let mut envelope = Vec::with_capacity(tap_count);
    for i in 0..tap_count {
        let is_right = is_dual && i % 2 == 1;
        let lvl = if i == 0 {
            0.92
        } else {
            let fb = if is_right { fb_r } else { fb_l };
            let exp_i = if is_dual { i.div_ceil(2) } else { i };
            ((0.35 + 0.65 * mix) * fb.powi(exp_i as i32)).clamp(0.03, 0.92)
        };
        taps.push((lvl as f32, is_right));
        envelope.push((
            i as f32 / (tap_count - 1) as f32,
            (0.95 - lvl * 0.88).clamp(0.05, 0.95) as f32,
        ));
    }

    let fmt_ms = |ms: f64| {
        if ms >= 1000.0 {
            format!("{:.2} s", ms / 1000.0)
        } else {
            format!("{ms:.0} ms")
        }
    };
    DelayTapsData {
        taps,
        envelope,
        tick_a: fmt_ms(time_ms),
        tick_b: fmt_ms(time_ms * 3.0),
        tick_c: fmt_ms(time_ms * 6.0),
    }
}

struct StereoImagerData {
    field_lobe: Vec<(f64, f64)>,
    field_axis: Vec<(f64, f64)>,
    width_curve: Vec<(f64, f64)>,
    balance: f32,
}

fn compute_stereo_imager(params: &[EditorParam], n_pts: usize) -> StereoImagerData {
    let n = n_pts.max(8);
    let width = find_param_norm(params, &["width", "stereo", "spread"]).unwrap_or(0.5) * 2.0;
    let balance = find_param_norm(params, &["pan", "bal", "rotate"]).map_or(0.0, |v| v * 2.0 - 1.0);
    let mono_hz =
        find_param_norm(params, &["mono", "low", "freq"]).map_or(80.0, |v| log_map(v, 20.0, 600.0));

    let spread_rad = (0.12 + 0.58 * width.clamp(0.0, 2.0)).min(1.25);
    let rot_rad = balance * 0.45;
    let r = 0.72;
    let left_a = rot_rad - spread_rad;
    let right_a = rot_rad + spread_rad;
    let tip_l = (
        (0.5 + r * left_a.sin()).clamp(0.06, 0.94),
        (0.92 - r * left_a.cos()).clamp(0.08, 0.92),
    );
    let tip_r = (
        (0.5 + r * right_a.sin()).clamp(0.06, 0.94),
        (0.92 - r * right_a.cos()).clamp(0.08, 0.92),
    );
    let tip_mid = (
        (0.5 + r * 0.85 * rot_rad.sin()).clamp(0.06, 0.94),
        (0.92 - r * 0.85 * rot_rad.cos()).clamp(0.08, 0.92),
    );
    let field_lobe = vec![(0.5, 0.92), tip_l, tip_mid, tip_r, (0.5, 0.92)];
    let field_axis = vec![(0.5, 0.92), tip_mid];

    let mut width_curve = Vec::with_capacity(n);
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let f = x_to_freq(x);
        let ratio_sq = (f / mono_hz.max(20.0)).powi(2);
        let w_at_f = width * (ratio_sq / (1.0 + ratio_sq));
        let y = (0.95 - (w_at_f / 2.0) * 0.90).clamp(0.05, 0.95);
        width_curve.push((x, y));
    }

    StereoImagerData {
        field_lobe,
        field_axis,
        width_curve,
        balance: balance as f32,
    }
}

struct ModCurveData {
    primary: Vec<(f64, f64)>,
    secondary: Vec<(f64, f64)>,
    x0: String,
    x50: String,
    x100: String,
}

fn compute_modulation_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> ModCurveData {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let rate_norm = find_param_norm(params, &["rate", "speed"]).unwrap_or(0.35);
    let depth = find_param_norm(params, &["depth", "spread", "mix"]).unwrap_or(0.55);
    let feedback = find_param_norm(params, &["feedback", "res"]).unwrap_or(0.4);

    let mut primary = Vec::with_capacity(n);
    let mut secondary = Vec::with_capacity(n);

    if k.contains("phaser") || k.contains("flanger") || k.contains("comb") {
        let center = find_param_norm(params, &["center", "freq"]).unwrap_or(0.5);
        let notches = if k.contains("flanger") || k.contains("comb") {
            6.0 + 6.0 * center
        } else {
            2.5 + 3.5 * center
        };
        let phase_shift = rate_norm * PI;
        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let comb1 = (x * notches * TAU + phase_shift).cos();
            let comb2 = (x * notches * TAU + phase_shift + 0.9).cos();
            let mag1 = 0.5 - 0.36 * depth * (0.4 + 0.6 * feedback) * comb1;
            let mag2 = 0.5 - 0.24 * depth * comb2;
            primary.push((x, mag1.clamp(0.06, 0.94)));
            secondary.push((x, mag2.clamp(0.06, 0.94)));
        }
        return ModCurveData {
            primary,
            secondary,
            x0: "20 Hz".into(),
            x50: "1 kHz".into(),
            x100: "20 kHz".into(),
        };
    }

    let cycles = 1.0 + 4.0 * rate_norm;
    let is_gater = k.contains("gater");
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let p = x * cycles * TAU;
        let w1 = if is_gater {
            if p.sin() >= 0.0 { 1.0 } else { -1.0 }
        } else {
            p.sin()
        };
        let w2 = (p + 1.25).sin();
        primary.push((x, (0.5 - 0.40 * depth * w1).clamp(0.06, 0.94)));
        secondary.push((x, (0.5 - 0.28 * depth * w2).clamp(0.06, 0.94)));
    }
    let hz = log_map(rate_norm, 0.05, 12.0);
    ModCurveData {
        primary,
        secondary,
        x0: "0°".into(),
        x50: format!("{hz:.2} Hz"),
        x100: "360°".into(),
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn make_param(id: u16, name: &str, norm: f32) -> EditorParam {
        EditorParam {
            id,
            name: name.into(),
            norm,
            default_norm: 0.5,
            display: String::new(),
            pinned: false,
        }
    }

    #[test]
    fn slot_badge_labels_group_pre_and_post_amplifier() {
        assert_eq!(slot_badge(EditorRack::Group(1), 0), "01 pre");
        assert_eq!(slot_badge(EditorRack::Group(1), 3), "04 pre");
        assert_eq!(slot_badge(EditorRack::Group(1), 4), "05 post");
        assert_eq!(slot_badge(EditorRack::Bus(0), 3), "04");
    }

    #[test]
    fn effect_family_groups_into_all_seven_categories() {
        assert_eq!(effect_family("LP Filter"), "Filter");
        assert_eq!(effect_family("Solid EQ"), "EQ");
        assert_eq!(effect_family("Compressor"), "Dynamics");
        assert_eq!(effect_family("Tape Saturator"), "Drive");
        assert_eq!(effect_family("Chorus"), "Modulation");
        assert_eq!(effect_family("Convolution Reverb"), "Space");
        assert_eq!(effect_family("Delay"), "Space");
        assert_eq!(effect_family("Stereo Modeler"), "Utility");
    }

    #[test]
    fn param_kind_separates_levels_spoken_boxes_and_shares() {
        assert_eq!(classify_param_kind("Makeup", "+3.0 dB"), ParamKind::Level);
        assert_eq!(classify_param_kind("Output", "-6.0 dB"), ParamKind::Level);
        assert_eq!(classify_param_kind("Cutoff", "2.40 kHz"), ParamKind::Box);
        assert_eq!(classify_param_kind("Attack", "12 ms"), ParamKind::Box);
        assert_eq!(classify_param_kind("Low Q", "1.41"), ParamKind::Box);
        assert_eq!(classify_param_kind("Mix", "50%"), ParamKind::Bar);
        assert_eq!(classify_param_kind("Pan", "C"), ParamKind::Bar);
    }

    #[test]
    fn filter_eq_curve_responds_to_cutoff_and_eq_boost() {
        let lp_low = compute_filter_eq_curve(
            "LP Filter",
            &[
                make_param(0, "Cutoff", 0.25),
                make_param(1, "Resonance", 0.2),
            ],
            64,
        );
        let lp_hi = compute_filter_eq_curve(
            "LP Filter",
            &[
                make_param(0, "Cutoff", 0.85),
                make_param(1, "Resonance", 0.2),
            ],
            64,
        );
        assert!(lp_low[63].1 > lp_low[0].1 + 0.25);
        assert!(lp_low[48].1 > lp_hi[48].1 + 0.15);

        let eq_flat = compute_filter_eq_curve(
            "Solid EQ",
            &[
                make_param(0, "Low Freq", 0.25),
                make_param(1, "Low Gain", 0.5),
            ],
            64,
        );
        let eq_boost = compute_filter_eq_curve(
            "Solid EQ",
            &[
                make_param(0, "Low Freq", 0.25),
                make_param(1, "Low Gain", 0.85),
            ],
            64,
        );
        assert!(eq_boost[16].1 < eq_flat[16].1 - 0.15);
    }

    #[test]
    fn dynamics_curve_shows_compression_below_unity_above_threshold() {
        let comp = compute_dynamics_curve(
            "Compressor",
            &[
                make_param(0, "Threshold", 0.5),
                make_param(1, "Ratio", 0.8),
                make_param(4, "Knee", 0.2),
            ],
            64,
        );
        assert!(comp.transfer[63].1 > comp.reference[63].1 + 0.15);
        assert!(comp.gr_preview > 0.2);
    }

    #[test]
    fn waveshaper_curve_is_nonlinear_and_generates_harmonics() {
        let low_drive = compute_waveshaper_curve(
            "Tape Saturator",
            &[
                make_param(0, "Drive", 0.05),
                make_param(1, "Asymmetry", 0.5),
            ],
            64,
        );
        let high_drive = compute_waveshaper_curve(
            "Tape Saturator",
            &[
                make_param(0, "Drive", 0.9),
                make_param(1, "Asymmetry", 0.75),
            ],
            64,
        );
        assert!(
            high_drive.harmonics[1] > low_drive.harmonics[1] + 0.05
                || high_drive.harmonics[2] > low_drive.harmonics[2] + 0.05
        );
    }

    #[test]
    fn reverb_delay_and_stereo_imager_respond_to_live_params() {
        let rev_damped = compute_reverb_decay(
            &[make_param(0, "Decay", 0.6), make_param(3, "Damping", 0.9)],
            64,
        );
        assert!(rev_damped.hf_decay[32].1 > rev_damped.lf_decay[32].1 + 0.05);

        let dly = compute_delay_taps(
            "Dual Delay",
            &[make_param(0, "Time L", 0.5), make_param(2, "FB L", 0.7)],
        );
        assert_eq!(dly.taps.len(), 12);
        assert!(dly.taps[0].0 > dly.taps[11].0);

        let wide = compute_stereo_imager(
            &[make_param(0, "Width", 0.9), make_param(1, "Mono", 0.3)],
            64,
        );
        assert!(wide.width_curve[0].1 > wide.width_curve[60].1 + 0.25);
    }
}
