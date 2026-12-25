//! KODA-Style Instrument & Engine Parameters Table + Live Macro Performance Deck.
//!
//! Layout modeled on KODA's Parameters stage within MORF 2 Eight Laws:
//! 1. Top: Instrument Amplifier summary + Live Interactive Macro Performance Deck
//!    (rotary dials or toggle switches wired to `EditOp::SetMacroValue`, target badge,
//!    reset & hide/re-sync).
//! 2. Middle: Searchable `Instrument Parameters` table (`TYPE | NAME | TARGET | HOST |
//!    MIN | MAX | DEFAULT | CURRENT`) with `+ Add Parameter` (`EditOp::AddMacro`) and
//!    selected-parameter 1-to-N target binding editor (`EditOp::BindMacro`).
//! 3. Bottom: `Engine Parameters` quick reference table (`Dynamics CC1`, `Expression CC11`,
//!    `Sustain Pedal CC64`, `PitchBend`, `Aftertouch`, `MPE Slide CC74`) showing live
//!    modulation wiring and one-click `+ Route` (`EditOp::AddModRoute`).

use std::collections::{HashMap, HashSet};

use kontra_design::ScalarVal;
use kontra_protocol::edit::{EditOp, EditorMacro, EditorSnapshot};
use morf::prelude::*;
use morf_kit::container::{
    bar, block_of, card, field_row, group, section, strip, strip_nowrap, well,
};
use morf_kit::{Face, Role, Skin, Tokens, Tone, Type, activated, dot, label};
use morf_kit_controls::{ToggleStyle, Variant, button as kit_button, knob as kit_knob};
use morf_kit_entry::{EntryOpts, entry};

use super::super::Action;
use super::widgets::{
    WorkbenchUiState, drag_tx_id, emit_edit, format_pan, kit_btn_ghost, kit_btn_primary,
    kit_btn_soft, kit_slider_val, kit_toggle,
};

const MACRO_TARGET_LABELS: [&str; 10] = [
    "Instrument Volume (dB)",
    "Instrument Pan",
    "Instrument Tune (st)",
    "Group 1 Volume (dB)",
    "Group 1 Tune (st)",
    "Group 1 Env Attack (ms)",
    "Group 1 Env Release (ms)",
    "Group 1 FX 1 Cutoff / P1",
    "Group 1 FX 1 Reso / P2",
    "Insert FX 1 Mix / P1",
];

const MACRO_TARGET_IDS: [&str; 10] = [
    "editor:instrument.volume_db",
    "editor:instrument.pan",
    "editor:instrument.tune",
    "editor:group.0.volume_db",
    "editor:group.0.tune",
    "editor:group.0.env.attack_ms",
    "editor:group.0.env.release_ms",
    "editor:fx.group.0.0.param.0",
    "editor:fx.group.0.0.param.1",
    "editor:fx.inserts.0.param.0",
];

struct EngineParamSpec {
    name: &'static str,
    map_label: &'static str,
    min: f32,
    max: f32,
    default_val: f32,
    route_match: &'static str,
    route_source: &'static str,
    route_target: &'static str,
}

const ENGINE_PARAMS: [EngineParamSpec; 6] = [
    EngineParamSpec {
        name: "Dynamics",
        map_label: "CC 1",
        min: 0.0,
        max: 1.0,
        default_val: 0.80,
        route_match: "cc1",
        route_source: "Mod Wheel (CC1)",
        route_target: "Filter Cutoff",
    },
    EngineParamSpec {
        name: "Expression",
        map_label: "CC 11",
        min: 0.0,
        max: 1.0,
        default_val: 1.00,
        route_match: "cc11",
        route_source: "Expression (CC11)",
        route_target: "Volume",
    },
    EngineParamSpec {
        name: "Sustain Pedal",
        map_label: "CC 64",
        min: 0.0,
        max: 1.0,
        default_val: 0.00,
        route_match: "cc64",
        route_source: "Sustain (CC64)",
        route_target: "Env Release",
    },
    EngineParamSpec {
        name: "PitchBend",
        map_label: "PB",
        min: -1.0,
        max: 1.0,
        default_val: 0.00,
        route_match: "pitch",
        route_source: "Pitch Bend",
        route_target: "Pitch",
    },
    EngineParamSpec {
        name: "Aftertouch",
        map_label: "AT",
        min: 0.0,
        max: 1.0,
        default_val: 0.00,
        route_match: "aftertouch",
        route_source: "Aftertouch",
        route_target: "LFO Rate",
    },
    EngineParamSpec {
        name: "MPE Slide",
        map_label: "CC 74",
        min: 0.0,
        max: 1.0,
        default_val: 0.50,
        route_match: "cc74",
        route_source: "MPE Slide (CC74)",
        route_target: "Filter Resonance",
    },
];

#[derive(Default)]
struct ParamsTableState {
    filter: String,
    toggle_mode: HashSet<usize>,
    host_exposed: HashMap<usize, bool>,
    hidden: HashSet<usize>,
}

fn display_macro_target(target_id: &str) -> String {
    if let Some(lbl) = MACRO_TARGET_IDS
        .iter()
        .position(|&id| id == target_id)
        .and_then(|idx| MACRO_TARGET_LABELS.get(idx).copied())
    {
        return lbl.to_owned();
    }
    let trimmed = target_id
        .trim_start_matches("editor:")
        .trim_start_matches("inst.");
    if trimmed.is_empty() {
        "Unmapped".to_owned()
    } else {
        trimmed.replace('.', " · ")
    }
}

fn binding_summary(m: &EditorMacro) -> String {
    match m.bindings.as_slice() {
        [] => "Unmapped".to_owned(),
        [only] => display_macro_target(&only.target_id),
        [first, rest @ ..] => format!(
            "{} (+{})",
            display_macro_target(&first.target_id),
            rest.len()
        ),
    }
}

fn binding_bounds(m: &EditorMacro) -> (f32, f32) {
    m.bindings.first().map_or((0.0, 1.0), |b| (b.min, b.max))
}

#[allow(clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let local_id = Id::from(format!("ed-{part}-params-table-state"));
    let mut local = std::mem::take(ui.local::<ParamsTableState>(local_id));

    // --- 0. Top Add-Parameter Bar (always visible above the fold alongside Amplifier metrics) ---
    let name_opts = EntryOpts {
        placeholder: format!("Parameter {} name", snap.macros.len() + 1),
        ..EntryOpts::default()
    };
    let name_r = entry(
        ui,
        t,
        &format!("ed-{part}-macro-new-name"),
        &mut state.macro_new_name,
        &name_opts,
    );
    let (add_el, add_hit) =
        kit_btn_primary(ui, t, format!("ed-{part}-macro-add"), "+ Add Parameter");
    if add_hit || name_r.submitted {
        let name = if state.macro_new_name.trim().is_empty() {
            format!("Macro {}", snap.macros.len() + 1)
        } else {
            state.macro_new_name.trim().to_owned()
        };
        emit_edit(
            out,
            part,
            0,
            EditOp::AddMacro {
                name,
                default_value: 0.5,
            },
        );
        state.macro_new_name.clear();
        state.macro_selected = snap.macros.len();
    }

    // --- 1. Top: Live Macro Performance Deck (with Amplifier metrics + selected 1-to-N Binding bar) ---
    let visible_selected = snap
        .macros
        .iter()
        .filter(|m| !local.hidden.contains(&m.index))
        .find(|m| m.index == state.macro_selected)
        .or_else(|| {
            snap.macros
                .iter()
                .find(|m| !local.hidden.contains(&m.index))
        })
        .or_else(|| snap.macros.first());
    if let Some(m) = visible_selected {
        state.macro_selected = m.index;
    }

    let deck = performance_deck(
        ui,
        t,
        snap,
        part,
        visible_selected,
        strip_nowrap(t, [name_r.el, add_el]),
        state,
        &mut local,
        out,
    );

    // --- 2. Middle: KODA-Style Searchable `Instrument Parameters` Table ---
    let params_table = instrument_parameters_table(ui, t, snap, part, state, &mut local, out);

    // --- 3. Bottom: `Engine Parameters` Quick Reference Strip ---
    let engine_table = engine_parameters_table(ui, t, snap, part, out);

    let page: Vec<El> = vec![deck, params_table, engine_table];

    *ui.local::<ParamsTableState>(local_id) = local;
    group(t, page)
}

fn amplifier_metrics(t: &Tokens, snap: &EditorSnapshot) -> El {
    let vol = format!("{:+.1} dB", snap.instrument_volume_db);
    let pan = format_pan(f64::from(snap.instrument_pan));
    let tune = format!("{:+.2} st", snap.instrument_tune_semitones);
    strip_nowrap(
        t,
        [
            metric_chip(t, "Vol", &vol),
            metric_chip(t, "Pan", &pan),
            metric_chip(t, "Tune", &tune),
        ],
    )
}

fn metric_chip(t: &Tokens, name: &str, value: &str) -> El {
    Skin::new(Role::Inset).apply(
        t,
        strip_nowrap(
            t,
            [
                label(t, name).ty(Type::Caption).tone(Tone::Dim).el(),
                label(t, value)
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Ink)
                    .el(),
            ],
        )
        .pad((t.space.xs, t.space.m)),
    )
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn performance_deck(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selected: Option<&EditorMacro>,
    add_controls: El,
    state: &mut WorkbenchUiState,
    local: &mut ParamsTableState,
    out: &mut Vec<Action>,
) -> El {
    let head = bar(
        t,
        [strip_nowrap(
            t,
            [
                label(t, "Macro Performance Deck")
                    .ty(Type::Title)
                    .tone(Tone::Ink)
                    .el(),
                amplifier_metrics(t, snap),
            ],
        )],
        [add_controls],
    );

    let visible: Vec<&EditorMacro> = snap
        .macros
        .iter()
        .filter(|m| !local.hidden.contains(&m.index))
        .collect();
    if visible.is_empty() {
        return card(
            t,
            [
                head,
                well(
                    t,
                    [label(
                        t,
                        "No active macros — add a parameter below or click Re-Sync to build a live Performance Deck.",
                    )
                    .ty(Type::Body)
                    .tone(Tone::Dim)
                    .el()],
                ),
            ],
        );
    }

    let mut cells: Vec<El> = Vec::with_capacity(visible.len());
    for m in visible {
        let cur = state
            .macro_live_vals
            .get(&m.index)
            .copied()
            .unwrap_or(m.value);
        let is_toggle = local.toggle_mode.contains(&m.index);
        let control_id = format!("ed-{part}-macro-live-{}", m.index);

        let control_el = if is_toggle {
            let on = cur >= 0.5;
            let (tog_el, tog_hit) = kit_toggle(
                ui,
                t,
                control_id,
                if on { "On" } else { "Off" },
                on,
                ToggleStyle::latch(Tone::Accent),
            );
            if tog_hit {
                let next = if on { 0.0 } else { 1.0 };
                state.macro_live_vals.insert(m.index, next);
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 20, m.index, 0),
                    EditOp::SetMacroValue {
                        macro_index: m.index,
                        value: next,
                    },
                );
            }
            block_of(
                t,
                [
                    label(t, m.name.as_str())
                        .ty(Type::Caption)
                        .tone(Tone::Ink)
                        .el(),
                    tog_el,
                ],
            )
            .align(Align::Center)
        } else {
            let readout = format!("{:.0}%", cur * 100.0);
            let mut val = ScalarVal::new(
                control_id,
                &m.name,
                f64::from(cur),
                0.0,
                1.0,
                f64::from(m.default_value),
                &readout,
            );
            let knob_el = kit_knob(ui, t, &mut val).el();
            if val.changed {
                let next = val.value as f32;
                state.macro_live_vals.insert(m.index, next);
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 20, m.index, 0),
                    EditOp::SetMacroValue {
                        macro_index: m.index,
                        value: next,
                    },
                );
            }
            knob_el
        };

        let sel_id = format!("ed-{part}-macro-sel-{}", m.index);
        if activated(ui, &sel_id) {
            state.macro_selected = m.index;
        }
        let is_sel = state.macro_selected == m.index;
        let bind_badge = label(t, binding_summary(m))
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(if is_sel { Tone::Accent } else { Tone::Dim })
            .el()
            .lines(1)
            .id(&sel_id)
            .control(A11y::new(
                format!("Inspect bindings for {}", m.name),
                "button",
            ));

        let (rm_el, rm_hit) = kit_btn_ghost(
            ui,
            t,
            format!("ed-{part}-macro-deck-rm-{}", m.index),
            "Remove",
        );
        if rm_hit {
            local.hidden.insert(m.index);
            state.macro_live_vals.insert(m.index, m.default_value);
            emit_edit(
                out,
                part,
                0,
                EditOp::SetMacroValue {
                    macro_index: m.index,
                    value: m.default_value,
                },
            );
        }

        let cell = block_of(t, [control_el, bind_badge, rm_el])
            .align(Align::Center)
            .pad(t.space.m);
        cells.push(Skin::new(if is_sel { Role::Control } else { Role::Inset }).apply(t, cell));
    }

    let mut items = vec![head, strip(t, cells)];
    if let Some(m) = selected {
        items.push(macro_binding_editor(ui, t, part, m, state, out));
    }
    card(t, items)
}

#[allow(clippy::too_many_lines)]
fn instrument_parameters_table(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    state: &mut WorkbenchUiState,
    local: &mut ParamsTableState,
    out: &mut Vec<Action>,
) -> El {
    let filter_opts = EntryOpts {
        placeholder: "Filter parameters...".to_owned(),
        ..EntryOpts::default()
    };
    let filter_r = entry(
        ui,
        t,
        &format!("ed-{part}-params-filter"),
        &mut local.filter,
        &filter_opts,
    );

    let (resync_el, resync_hit) =
        kit_btn_soft(ui, t, format!("ed-{part}-params-resync"), "Re-Sync");
    if resync_hit {
        local.hidden.clear();
        local.filter.clear();
        state.macro_live_vals.clear();
    }

    let query = local.filter.trim().to_ascii_lowercase();
    let filtered: Vec<&EditorMacro> = snap
        .macros
        .iter()
        .filter(|m| !local.hidden.contains(&m.index))
        .filter(|m| {
            query.is_empty()
                || m.name.to_ascii_lowercase().contains(&query)
                || binding_summary(m).to_ascii_lowercase().contains(&query)
        })
        .collect();

    let col_w_sm = t.size.control * 2.4;
    let col_w_xs = t.size.control * 1.9;

    let col_header = strip_nowrap(
        t,
        [
            label(t, "TYPE")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_xs)
                .shrink(0),
            label(t, "NAME")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .grow(1.0)
                .min_w(0.0),
            label(t, "TARGET")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .grow(1.0)
                .min_w(0.0),
            label(t, "HOST")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_xs)
                .shrink(0),
            label(t, "MIN")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_xs)
                .shrink(0),
            label(t, "MAX")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_xs)
                .shrink(0),
            label(t, "DEFAULT")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_sm)
                .shrink(0),
            label(t, "CURRENT")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_sm)
                .shrink(0),
            label(t, "").ty(Type::Caption).el().w(col_w_xs).shrink(0),
        ],
    )
    .pad((t.space.xs, t.space.m));

    let mut rows: Vec<El> = vec![col_header];
    for m in &filtered {
        let is_sel = state.macro_selected == m.index;
        let is_togl = local.toggle_mode.contains(&m.index);
        let type_lbl = if is_togl { "TOGL" } else { "CONT" };
        let type_btn = kit_button(ui, t, format!("ed-{part}-param-type-{}", m.index), type_lbl)
            .label(type_lbl)
            .variant(Variant::Soft)
            .tone(Tone::Ink);
        if type_btn.clicked() {
            if is_togl {
                local.toggle_mode.remove(&m.index);
            } else {
                local.toggle_mode.insert(m.index);
            }
        }

        let name_id = format!("ed-{part}-param-row-{}", m.index);
        if activated(ui, &name_id) {
            state.macro_selected = m.index;
        }
        let name_el = label(t, m.name.as_str())
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(if is_sel { Tone::Accent } else { Tone::Ink })
            .el()
            .lines(1)
            .grow(1.0)
            .min_w(0.0)
            .id(&name_id)
            .control(A11y::new(format!("Select parameter {}", m.name), "button"));

        let target_text = binding_summary(m);
        let target_el = label(t, target_text)
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(if m.bindings.is_empty() {
                Tone::Dim
            } else {
                Tone::Ink
            })
            .el()
            .lines(1)
            .grow(1.0)
            .min_w(0.0);

        let host_on = *local.host_exposed.get(&m.index).unwrap_or(&true);
        let (host_el, host_hit) = kit_toggle(
            ui,
            t,
            format!("ed-{part}-param-host-{}", m.index),
            if host_on { "Host" } else { "Off" },
            host_on,
            ToggleStyle::neutral(),
        );
        if host_hit {
            local.host_exposed.insert(m.index, !host_on);
        }

        let (min_v, max_v) = binding_bounds(m);
        let cur = state
            .macro_live_vals
            .get(&m.index)
            .copied()
            .unwrap_or(m.value);
        let scaled_cur = min_v + cur * (max_v - min_v);
        let cur_text = format!("{scaled_cur:.2}");
        let cur_btn = kit_button(ui, t, format!("ed-{part}-param-cur-{}", m.index), &cur_text)
            .label(cur_text)
            .variant(Variant::Soft)
            .tone(Tone::Accent);
        if cur_btn.clicked() {
            state.macro_live_vals.insert(m.index, m.default_value);
            emit_edit(
                out,
                part,
                0,
                EditOp::SetMacroValue {
                    macro_index: m.index,
                    value: m.default_value,
                },
            );
        }

        let rm_btn = kit_button(ui, t, format!("ed-{part}-param-rm-{}", m.index), "Remove")
            .label("x")
            .variant(Variant::Ghost)
            .tone(Tone::Dim);
        if rm_btn.clicked() {
            local.hidden.insert(m.index);
        }

        let row_line = strip_nowrap(
            t,
            [
                type_btn.el().w(col_w_xs).shrink(0),
                name_el,
                target_el,
                host_el.w(col_w_xs).shrink(0),
                label(t, format!("{min_v:.2}"))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()
                    .w(col_w_xs)
                    .shrink(0),
                label(t, format!("{max_v:.2}"))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()
                    .w(col_w_xs)
                    .shrink(0),
                label(t, format!("{:.2}", m.default_value))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()
                    .w(col_w_sm)
                    .shrink(0),
                cur_btn
                    .el()
                    .w(col_w_sm)
                    .shrink(0)
                    .tip("Click to reset parameter to default"),
                rm_btn
                    .el()
                    .w(col_w_xs)
                    .shrink(0)
                    .tip("Hide from table (click Re-Sync to restore)"),
            ],
        )
        .pad((t.space.xs, t.space.m));

        rows.push(Skin::new(if is_sel { Role::Control } else { Role::Group }).apply(t, row_line));
    }

    if filtered.is_empty() {
        rows.push(
            label(
                t,
                if query.is_empty() {
                    "No instrument parameters yet — click + Add Parameter below."
                } else {
                    "No parameters match the current filter."
                },
            )
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el()
            .pad(t.space.m),
        );
    }

    let table_head = bar(
        t,
        [strip_nowrap(
            t,
            [
                label(t, "Instrument Parameters")
                    .ty(Type::Title)
                    .tone(Tone::Ink)
                    .el(),
                filter_r.el,
            ],
        )],
        [strip_nowrap(
            t,
            [
                label(t, format!("{} parameters", filtered.len()))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el(),
                resync_el,
            ],
        )],
    );

    card(t, [table_head, well(t, rows)])
}

fn macro_binding_editor(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    m: &EditorMacro,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let tgt_r = morf_kit_overlay::select(
        ui,
        t,
        &format!("ed-{part}-macro-bind-tgt"),
        &mut state.macro_bind_target_idx,
        &MACRO_TARGET_LABELS,
    );

    let (min_el, min_val, min_chg) = kit_slider_val(
        ui,
        t,
        format!("ed-{part}-macro-bind-min"),
        "Min",
        f64::from(state.macro_bind_min),
        (0.0, 1.0, 0.0, 0),
        &format!("{:.0}%", state.macro_bind_min * 100.0),
    );
    let (max_el, max_val, max_chg) = kit_slider_val(
        ui,
        t,
        format!("ed-{part}-macro-bind-max"),
        "Max",
        f64::from(state.macro_bind_max),
        (0.0, 1.0, 1.0, 0),
        &format!("{:.0}%", state.macro_bind_max * 100.0),
    );
    if min_chg {
        state.macro_bind_min = min_val as f32;
    }
    if max_chg {
        state.macro_bind_max = max_val as f32;
    }

    let (bind_el, bind_hit) =
        kit_btn_soft(ui, t, format!("ed-{part}-macro-bind-add"), "+ Bind Target");
    if bind_hit {
        let target_id = MACRO_TARGET_IDS
            .get(state.macro_bind_target_idx)
            .copied()
            .unwrap_or("editor:instrument.volume_db")
            .to_owned();
        emit_edit(
            out,
            part,
            0,
            EditOp::BindMacro {
                macro_index: m.index,
                target_id,
                min: state.macro_bind_min,
                max: state.macro_bind_max,
            },
        );
    }

    let mut binding_rows: Vec<El> = Vec::with_capacity(m.bindings.len());
    for b in &m.bindings {
        binding_rows.push(bar(
            t,
            [label(t, display_macro_target(&b.target_id))
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el()],
            [label(t, format!("{:.2} -> {:.2}", b.min, b.max))
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Accent)
                .el()],
        ));
    }

    let bindings_body = if binding_rows.is_empty() {
        well(
            t,
            [label(
                t,
                "No parameter bindings yet — select a target and click + Bind Target.",
            )
            .ty(Type::Caption)
            .tone(Tone::Dim)
            .el()],
        )
    } else {
        well(t, binding_rows)
    };

    well(
        t,
        [
            bar(
                t,
                [label(t, format!("Bind Target · {}", m.name))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Accent)
                    .el()],
                [bind_el],
            ),
            strip(t, [field_row(t, "Target", tgt_r.el), min_el, max_el]),
            bindings_body,
        ],
    )
}

fn engine_parameters_table(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    out: &mut Vec<Action>,
) -> El {
    let col_w_sm = t.size.control * 2.4;
    let col_w_md = t.size.control * 3.4;

    let header = strip_nowrap(
        t,
        [
            label(t, "NAME")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .grow(1.0)
                .min_w(0.0),
            label(t, "MAP")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_sm)
                .shrink(0),
            label(t, "MIN")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_sm)
                .shrink(0),
            label(t, "MAX")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_sm)
                .shrink(0),
            label(t, "DEFAULT")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_sm)
                .shrink(0),
            label(t, "CURRENT")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_md)
                .shrink(0),
            label(t, "ROUTING")
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Dim)
                .el()
                .w(col_w_md)
                .shrink(0),
        ],
    )
    .pad((t.space.xs, t.space.m));

    let mut rows: Vec<El> = vec![header];
    for (idx, ep) in ENGINE_PARAMS.iter().enumerate() {
        let matched_route = snap
            .mod_routes
            .iter()
            .find(|r| !r.bypassed && r.source.to_ascii_lowercase().contains(ep.route_match));
        let live_text = if ep.name == "MPE Slide" {
            let mid = snap.mpe_curve.get(2).copied().unwrap_or(ep.default_val);
            format!("{mid:.2}")
        } else if let Some(r) = matched_route {
            format!("{:+.0}%", r.depth * 100.0)
        } else {
            format!("{:.2}", ep.default_val)
        };

        let route_el = if let Some(r) = matched_route {
            strip_nowrap(
                t,
                [
                    dot(t, Tone::Accent),
                    label(t, r.target.as_str())
                        .ty(Type::Caption)
                        .face(Face::Mono)
                        .tone(Tone::Accent)
                        .el()
                        .lines(1),
                ],
            )
        } else {
            let btn = kit_button(ui, t, format!("ed-{part}-eng-route-{idx}"), "+ Route")
                .label("+ Route")
                .variant(Variant::Ghost)
                .tone(Tone::Ink);
            if btn.clicked() {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::AddModRoute {
                        group: 0,
                        source: ep.route_source.to_owned(),
                        target: ep.route_target.to_owned(),
                        depth: 0.5,
                    },
                );
            }
            btn.el()
        };

        let line = strip_nowrap(
            t,
            [
                label(t, ep.name)
                    .ty(Type::Caption)
                    .tone(Tone::Ink)
                    .el()
                    .grow(1.0)
                    .min_w(0.0),
                label(t, ep.map_label)
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Ink)
                    .el()
                    .w(col_w_sm)
                    .shrink(0),
                label(t, format!("{:.2}", ep.min))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()
                    .w(col_w_sm)
                    .shrink(0),
                label(t, format!("{:.2}", ep.max))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()
                    .w(col_w_sm)
                    .shrink(0),
                label(t, format!("{:.2}", ep.default_val))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Dim)
                    .el()
                    .w(col_w_sm)
                    .shrink(0),
                Skin::new(Role::Inset)
                    .apply(
                        t,
                        row![
                            label(t, live_text)
                                .ty(Type::Caption)
                                .face(Face::Mono)
                                .tone(if matched_route.is_some() {
                                    Tone::Accent
                                } else {
                                    Tone::Ink
                                })
                                .el()
                        ]
                        .pad((t.space.xs, t.space.s)),
                    )
                    .w(col_w_md)
                    .shrink(0),
                route_el.w(col_w_md).shrink(0),
            ],
        )
        .pad((t.space.xs, t.space.m));

        rows.push(Skin::new(Role::Group).apply(t, line));
    }

    section(
        t,
        "Engine Parameters",
        [card(
            t,
            [
                bar(
                    t,
                    [label(t, "MIDI & MPE Controllers")
                        .ty(Type::Label)
                        .tone(Tone::Ink)
                        .el()],
                    [label(t, "Live CC mappings & mod routes")
                        .ty(Type::Caption)
                        .tone(Tone::Dim)
                        .el()],
                ),
                well(t, rows),
            ],
        )],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_protocol::edit::EditorMacroBinding;

    #[test]
    fn parameter_summary_and_bounds_format_bindings_cleanly() {
        let mut m = EditorMacro {
            index: 0,
            name: "Dynamics".into(),
            value: 0.72,
            default_value: 0.5,
            bindings: Vec::new(),
        };
        assert_eq!(binding_summary(&m), "Unmapped");
        assert_eq!(binding_bounds(&m), (0.0, 1.0));

        m.bindings.push(EditorMacroBinding {
            target_id: "editor:instrument.volume_db".into(),
            min: -18.0,
            max: 0.0,
        });
        assert_eq!(binding_summary(&m), "Instrument Volume (dB)");
        assert_eq!(binding_bounds(&m), (-18.0, 0.0));

        m.bindings.push(EditorMacroBinding {
            target_id: "group.0.filter.cutoff".into(),
            min: 0.25,
            max: 0.95,
        });
        assert_eq!(binding_summary(&m), "Instrument Volume (dB) (+1)");
    }
}
