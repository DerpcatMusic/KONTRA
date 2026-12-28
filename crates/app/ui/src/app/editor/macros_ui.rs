//! Macros and parameters: live macro controls, binding inspector, and active-group engine routes.
//!
//! - Binding inspector (`macro_binding_editor`): maps a macro to instrument or active-group targets
//!   via `EditOp::BindMacro`. Mounted directly inside the unified `Mod` tool when a macro is active.
//! - Parameters & Engine routes (`view`): live macro controls, honest parameter bindings table, and
//!   MIDI/MPE engine routes respecting the active group scope (never hardcoded to group 0).

use std::collections::HashSet;

use kontra_design::ui::{
    self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone, across, dial, down, entry,
    item_focused, num, param, pick, press, region, switch, text,
};
use kontra_design::{CONTROL, HAIR, KnobSize, MARK, SPACE};
use kontra_protocol::edit::{EditOp, EditorMacro, EditorSnapshot};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Face, ScalarValue, Tokens, Tone, Type, activated, label};

use super::super::Action;
use super::widgets::{WorkbenchUiState, drag_tx_id, emit_edit};

fn macro_target_options(active_group: Option<usize>) -> Vec<(String, String)> {
    let mut opts = vec![
        (
            "Instrument Volume (dB)".to_owned(),
            "editor:instrument.volume_db".to_owned(),
        ),
        (
            "Instrument Pan".to_owned(),
            "editor:instrument.pan".to_owned(),
        ),
        (
            "Instrument Tune (st)".to_owned(),
            "editor:instrument.tune".to_owned(),
        ),
    ];
    if let Some(g) = active_group {
        let g_num = g + 1;
        opts.extend([
            (
                format!("Group {g_num} Volume (dB)"),
                format!("editor:group.{g}.volume_db"),
            ),
            (
                format!("Group {g_num} Tune (st)"),
                format!("editor:group.{g}.tune"),
            ),
            (
                format!("Group {g_num} Env Attack (ms)"),
                format!("editor:group.{g}.env.attack_ms"),
            ),
            (
                format!("Group {g_num} Env Release (ms)"),
                format!("editor:group.{g}.env.release_ms"),
            ),
            (
                format!("Group {g_num} FX 1 Cutoff / P1"),
                format!("editor:fx.group.{g}.0.param.0"),
            ),
            (
                format!("Group {g_num} FX 1 Reso / P2"),
                format!("editor:fx.group.{g}.0.param.1"),
            ),
        ]);
    }
    opts.push((
        "Insert FX 1 Mix / P1".to_owned(),
        "editor:fx.inserts.0.param.0".to_owned(),
    ));
    opts
}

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

/// The most live macros drawn as dials.
const MAX_DIALS: usize = 8;

#[derive(Default)]
struct ParamsTableState {
    filter: String,
    toggle_mode: HashSet<usize>,
}

fn display_macro_target(target_id: &str) -> String {
    match target_id {
        "editor:instrument.volume_db" => return "Instrument Volume (dB)".to_owned(),
        "editor:instrument.pan" => return "Instrument Pan".to_owned(),
        "editor:instrument.tune" => return "Instrument Tune (st)".to_owned(),
        "editor:fx.inserts.0.param.0" => return "Insert FX 1 Mix / P1".to_owned(),
        _ => {}
    }
    if let Some(rest) = target_id.strip_prefix("editor:group.") {
        let mut parts = rest.splitn(2, '.');
        if let (Some(idx_s), Some(field)) = (parts.next(), parts.next())
            && let Ok(g) = idx_s.parse::<usize>()
        {
            let label = match field {
                "volume_db" => "Volume (dB)",
                "tune" => "Tune (st)",
                "env.attack_ms" => "Env Attack (ms)",
                "env.release_ms" => "Env Release (ms)",
                other => other,
            };
            return format!("Group {} {label}", g + 1);
        }
    }
    if let Some(rest) = target_id.strip_prefix("editor:fx.group.") {
        let segs: Vec<&str> = rest.split('.').collect();
        if let [g_s, slot_s, _, p_s, ..] = segs.as_slice()
            && let (Ok(g), Ok(slot), Ok(param_i)) = (
                g_s.parse::<usize>(),
                slot_s.parse::<usize>(),
                p_s.parse::<usize>(),
            )
        {
            let p_lbl = match param_i {
                0 => "Cutoff / P1".to_owned(),
                1 => "Reso / P2".to_owned(),
                n => format!("P{}", n + 1),
            };
            return format!("Group {} FX {} {p_lbl}", g + 1, slot + 1);
        }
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

fn parse_percent(raw: &str) -> Option<f64> {
    let trimmed = raw.trim().trim_end_matches('%').trim();
    trimmed
        .parse::<f64>()
        .ok()
        .map(|v| (v / 100.0).clamp(0.0, 1.0))
}

fn format_percent(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

#[allow(clippy::too_many_lines, dead_code)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    active_group: Option<usize>,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let local_id = Id::from(format!("ed-{part}-params-table-state"));
    let mut local = std::mem::take(ui.local::<ParamsTableState>(local_id));

    let name_r = entry(
        ui,
        t,
        &format!("ed-{part}-macro-new-name"),
        "New parameter",
        &mut state.macro_new_name,
    );
    let add_r = press(
        ui,
        t,
        format!("ed-{part}-macro-add"),
        None,
        "+ Parameter",
        PressTone::Quiet,
    );
    if add_r.changed || name_r.submitted {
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

    let visible_selected = snap
        .macros
        .iter()
        .find(|m| m.index == state.macro_selected)
        .or_else(|| snap.macros.first());
    if let Some(m) = visible_selected {
        state.macro_selected = m.index;
    }

    let filter_r = entry(
        ui,
        t,
        &format!("ed-{part}-params-filter"),
        "Filter",
        &mut local.filter,
    );
    let resync_r = press(
        ui,
        t,
        format!("ed-{part}-params-resync"),
        None,
        "Re-Sync",
        PressTone::Quiet,
    );
    if resync_r.changed {
        local.filter.clear();
        state.macro_live_vals.clear();
    }

    let top_bar = region(
        t,
        Plane::Panel,
        across(
            t,
            [
                name_r.el.flex(1.0).min_w(0),
                add_r.el,
                filter_r.el.flex(1.0).min_w(0),
                resync_r
                    .el
                    .tip("Clear filter and refresh local macro readouts"),
            ],
        ),
    );

    let mut page = vec![top_bar];
    page.extend(macro_strip(ui, t, snap, part, state, &local, out));
    if let Some(m) = visible_selected {
        page.push(macro_binding_editor(
            ui,
            t,
            part,
            active_group,
            m,
            state,
            out,
        ));
    }
    page.push(instrument_parameters_table(
        ui, t, snap, part, state, &mut local, out,
    ));
    page.push(engine_parameters_table(
        ui,
        t,
        snap,
        part,
        active_group,
        out,
    ));

    *ui.local::<ParamsTableState>(local_id) = local;
    region(t, Plane::Stage, down(t, page))
}

/// Shared column layout split into `(lead, end)` so `ui::item` aligns headers and both tables
/// to the pixel at both narrow (1000×700) and wide (1280×820) viewports.
fn table_columns(
    t: &Tokens,
    [
        name,
        kind,
        target,
        host,
        min,
        max,
        default,
        current,
        end_cell,
    ]: [El; 9],
) -> (El, El) {
    let name_w = CONTROL * 5.0;
    let col_w = CONTROL * 2.2;
    let fixed = |el: El, w: f32| el.w(w).shrink(0);
    let lead = strip_nowrap(
        t,
        [fixed(name, name_w), fixed(kind, col_w), target.min_w(0)],
    )
    .align(Align::Center);
    let end = strip_nowrap(
        t,
        [
            fixed(host, col_w),
            fixed(min, col_w),
            fixed(max, col_w),
            fixed(default, col_w),
            fixed(current, col_w),
            fixed(end_cell, CONTROL),
        ],
    )
    .align(Align::Center);
    (lead, end)
}

/// Static (non-selectable) table line sharing exact `ui::item` horizontal geometry (`MARK` + `SPACE`).
fn static_table_row(t: &Tokens, cells: [El; 9]) -> El {
    let (lead, end) = table_columns(t, cells);
    let line = strip_nowrap(t, [lead.min_w(0), spacer(), end.shrink(0)])
        .pad((SPACE, 0.0))
        .h(CONTROL);
    row![row![].w(MARK).shrink(0), line.flex(1.0).min_w(0)]
        .align(Align::Stretch)
        .h(CONTROL)
        .shrink(0)
}

fn table_header(t: &Tokens, title: &str, [kind, target, host]: [&str; 3]) -> El {
    let cap = |s: &str| text(t, s, TextSize::Caption, TextTone::Secondary);
    let num_hdr = |s: &str| cap(s).text_align(TextAlign::End);
    let row_el = static_table_row(
        t,
        [
            text(t, title, TextSize::Caption, TextTone::Primary),
            cap(kind),
            cap(target),
            cap(host),
            num_hdr("Min"),
            num_hdr("Max"),
            num_hdr("Default"),
            num_hdr("Current"),
            row![],
        ],
    );
    region(t, Plane::Panel, row_el)
}

fn dim_num(t: &Tokens, v: f32) -> El {
    label(t, format!("{v:.2}"))
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .reserve("-00.00")
        .text_align(TextAlign::End)
        .shrink(0)
}

/// The live macro controls, equally wide on `Plane::Panel`. `None` when there is no macro to show.
fn macro_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    state: &mut WorkbenchUiState,
    local: &ParamsTableState,
    out: &mut Vec<Action>,
) -> Option<El> {
    let visible: Vec<&EditorMacro> = snap.macros.iter().collect();
    if visible.is_empty() {
        return None;
    }

    let mut dials = 0;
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
            let mut on = cur >= 0.5;
            let sw = switch(
                ui,
                t,
                control_id,
                SwitchKind::Plain,
                if on { "On" } else { "Off" },
                &mut on,
                true,
            );
            if sw.changed {
                let next = if on { 1.0 } else { 0.0 };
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
            strip_nowrap(
                t,
                [
                    text(t, &m.name, TextSize::Caption, TextTone::Secondary),
                    spacer(),
                    sw.el,
                ],
            )
            .align(Align::Center)
            .pad((SPACE, 0.0))
        } else {
            let mut val = f64::from(cur);
            let resp = {
                let mut scalar = ScalarValue::new(control_id, &mut val, 0.0..=1.0)
                    .label(m.name.clone())
                    .default(f64::from(m.default_value))
                    .widest_text("100%")
                    .format(format_percent)
                    .parse(parse_percent);
                if dials < MAX_DIALS {
                    dial(ui, t, KnobSize::Hero, &mut scalar, None)
                } else {
                    param(ui, t, ParamKind::Bar, &mut scalar, None)
                }
            };
            dials += 1;
            if resp.changed {
                let next = val as f32;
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
            row![resp.el].justify(Justify::Center).pad((0.0, SPACE))
        };

        cells.push(control_el);
    }

    let id = format!("ed-{part}-macro-strip");
    let min_w = CONTROL * 5.0;
    let n = cells.len().max(1) as f32;
    let room = ui.rect(&id).map_or(0.0, |r| r.w) - (n - 1.0) * HAIR;
    let w = (room / n).max(min_w);
    let deck = across(
        t,
        cells.into_iter().map(|el| {
            row![el.flex(1.0).min_w(0)]
                .align(Align::Stretch)
                .w(w)
                .shrink(0)
        }),
    )
    .min_w(0)
    .scroll_x()
    .id(id);
    Some(region(t, Plane::Panel, deck))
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
    let query = local.filter.trim().to_ascii_lowercase();
    let filtered: Vec<&EditorMacro> = snap
        .macros
        .iter()
        .filter(|m| {
            query.is_empty()
                || m.name.to_ascii_lowercase().contains(&query)
                || binding_summary(m).to_ascii_lowercase().contains(&query)
        })
        .collect();

    let mut rows: Vec<El> = Vec::with_capacity(filtered.len());
    for m in &filtered {
        let is_sel = state.macro_selected == m.index;
        let is_togl = local.toggle_mode.contains(&m.index);
        let type_lbl = if is_togl { "Toggle" } else { "Bar" };
        let type_r = press(
            ui,
            t,
            format!("ed-{part}-param-type-{}", m.index),
            None,
            type_lbl,
            PressTone::Quiet,
        );
        if type_r.changed {
            if is_togl {
                local.toggle_mode.remove(&m.index);
            } else {
                local.toggle_mode.insert(m.index);
            }
        }

        let row_id = format!("ed-{part}-param-row-{}", m.index);
        if activated(ui, &row_id) {
            state.macro_selected = m.index;
        }
        let name_el =
            text(t, m.name.as_str(), TextSize::Caption, TextTone::Primary).tip(m.name.clone());
        let summary = binding_summary(m);
        let target_el = text(
            t,
            summary.clone(),
            TextSize::Caption,
            if m.bindings.is_empty() {
                TextTone::Secondary
            } else {
                TextTone::Primary
            },
        )
        .tip(summary);

        let bindings_el = num(t, m.bindings.len().to_string(), "99");

        let (min_v, max_v) = binding_bounds(m);
        let cur = state
            .macro_live_vals
            .get(&m.index)
            .copied()
            .unwrap_or(m.value);
        let scaled_cur = min_v + cur * (max_v - min_v);
        let cur_id = format!("ed-{part}-param-cur-{}", m.index);
        if activated(ui, &cur_id) {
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

        let (lead, end) = table_columns(
            t,
            [
                name_el,
                row![type_r.el.tip("Bar or toggle")],
                target_el,
                bindings_el,
                dim_num(t, min_v),
                dim_num(t, max_v),
                dim_num(t, m.default_value),
                num(t, format!("{scaled_cur:.2}"), "-00.00")
                    .id(&cur_id)
                    .cursor(Cursor::Pointer)
                    .control(A11y::new(format!("Reset {}", m.name), "button"))
                    .tip("Reset to default"),
                row![],
            ],
        );
        rows.push(
            item_focused(ui, t, &row_id, is_sel, None, lead, end)
                .control(A11y::new(format!("Select parameter {}", m.name), "button")),
        );
    }

    let header = table_header(t, "Instrument parameters", ["Type", "Target", "Links"]);
    region(t, Plane::Panel, down(t, [header, down(t, rows)]))
}

pub(super) fn macro_binding_editor(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    active_group: Option<usize>,
    m: &EditorMacro,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let options = macro_target_options(active_group);
    let labels: Vec<&str> = options.iter().map(|(l, _)| l.as_str()).collect();
    if state.macro_bind_target_idx >= labels.len() {
        state.macro_bind_target_idx = 0;
    }
    let tgt_r = pick(
        ui,
        t,
        &format!("ed-{part}-macro-bind-tgt"),
        "Macro target",
        &mut state.macro_bind_target_idx,
        &labels,
    );

    let mut min_val = f64::from(state.macro_bind_min);
    let min_r = param(
        ui,
        t,
        ParamKind::Bar,
        &mut ScalarValue::new(format!("ed-{part}-macro-bind-min"), &mut min_val, 0.0..=1.0)
            .label("Min")
            .default(0.0)
            .widest_text("100%")
            .format(format_percent)
            .parse(parse_percent),
        None,
    );
    if min_r.changed {
        state.macro_bind_min = min_val as f32;
    }

    let mut max_val = f64::from(state.macro_bind_max);
    let max_r = param(
        ui,
        t,
        ParamKind::Bar,
        &mut ScalarValue::new(format!("ed-{part}-macro-bind-max"), &mut max_val, 0.0..=1.0)
            .label("Max")
            .default(1.0)
            .widest_text("100%")
            .format(format_percent)
            .parse(parse_percent),
        None,
    );
    if max_r.changed {
        state.macro_bind_max = max_val as f32;
    }

    let bind_r = press(
        ui,
        t,
        format!("ed-{part}-macro-bind-add"),
        None,
        "+ Bind",
        PressTone::Primary,
    );
    if bind_r.changed {
        let target_id = options.get(state.macro_bind_target_idx).map_or_else(
            || "editor:instrument.volume_db".to_owned(),
            |(_, id)| id.clone(),
        );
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

    let bind_row = region(
        t,
        Plane::Panel,
        across(
            t,
            [
                strip_nowrap(t, [text(t, &m.name, TextSize::Caption, TextTone::Primary)])
                    .align(Align::Center)
                    .pad((SPACE, 0.0))
                    .h(CONTROL)
                    .flex(1.0)
                    .min_w(0),
                tgt_r.el.flex(1.0).min_w(0),
                min_r.el.flex(1.0),
                max_r.el.flex(1.0),
                bind_r.el,
            ],
        ),
    );
    if m.bindings.is_empty() {
        return bind_row;
    }
    let bound: Vec<El> = m
        .bindings
        .iter()
        .map(|b| {
            static_table_row(
                t,
                [
                    row![],
                    row![],
                    text(
                        t,
                        display_macro_target(&b.target_id),
                        TextSize::Caption,
                        TextTone::Primary,
                    ),
                    row![],
                    dim_num(t, b.min),
                    dim_num(t, b.max),
                    row![],
                    row![],
                    row![],
                ],
            )
        })
        .collect();
    down(t, [bind_row, region(t, Plane::Panel, down(t, bound))])
}

#[allow(dead_code)]
pub(super) fn engine_parameters_table(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    active_group: Option<usize>,
    out: &mut Vec<Action>,
) -> El {
    let mut rows: Vec<El> = Vec::with_capacity(ENGINE_PARAMS.len());
    for (idx, ep) in ENGINE_PARAMS.iter().enumerate() {
        let matched_route = active_group.and_then(|grp| {
            snap.mod_routes.iter().find(|r| {
                r.group == grp
                    && !r.bypassed
                    && r.source.to_ascii_lowercase().contains(ep.route_match)
            })
        });
        let live_text = if ep.name == "MPE Slide" {
            let mid = snap.mpe_curve.get(2).copied().unwrap_or(ep.default_val);
            format!("{mid:.2}")
        } else if let Some(r) = matched_route {
            format!("{:+.0}%", r.depth * 100.0)
        } else {
            format!("{:.2}", ep.default_val)
        };

        let route_el = if let Some(r) = matched_route {
            text(t, r.target.as_str(), TextSize::Caption, TextTone::Primary)
        } else if let Some(grp) = active_group {
            let route_r = press(
                ui,
                t,
                format!("ed-{part}-eng-route-{idx}"),
                None,
                "+ Route",
                PressTone::Quiet,
            );
            if route_r.changed {
                emit_edit(
                    out,
                    part,
                    0,
                    EditOp::AddModRoute {
                        group: grp,
                        source: ep.route_source.to_owned(),
                        target: ep.route_target.to_owned(),
                        depth: 0.5,
                    },
                );
            }
            row![
                route_r
                    .el
                    .tip(format!("Route {} in Group {}", ep.name, grp + 1))
            ]
        } else {
            text(t, "Select group", TextSize::Caption, TextTone::Secondary)
        };

        let map_el = label(t, ep.map_label)
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Dim)
            .el()
            .lines(1);

        rows.push(static_table_row(
            t,
            [
                text(t, ep.name, TextSize::Caption, TextTone::Primary),
                map_el,
                route_el,
                row![],
                dim_num(t, ep.min),
                dim_num(t, ep.max),
                dim_num(t, ep.default_val),
                ui::num(t, live_text, "-00.00"),
                row![],
            ],
        ));
    }

    let header = table_header(t, "Engine parameters", ["Map", "Route", ""]);
    region(t, Plane::Panel, down(t, [header, down(t, rows)]))
}

#[cfg(test)]
mod tests {
    use kontra_design::Look;
    use kontra_protocol::edit::EditorMacroBinding;
    use morf_kit::testing::{Bench, pixel};

    use super::*;

    fn close(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
    }

    #[test]
    fn selected_macro_row_renders_on_control_plane_lighter_than_panel() {
        let t = Look::GRAPHITE.kit();
        let snap = EditorSnapshot {
            macros: vec![
                EditorMacro {
                    index: 0,
                    name: "Dynamics".into(),
                    value: 0.72,
                    default_value: 0.5,
                    bindings: Vec::new(),
                },
                EditorMacro {
                    index: 1,
                    name: "Tightness".into(),
                    value: 0.35,
                    default_value: 0.5,
                    bindings: Vec::new(),
                },
            ],
            ..EditorSnapshot::default()
        };
        let mut state = WorkbenchUiState::default();
        let mut out = Vec::new();
        for size in [(1280.0, 820.0), (1000.0, 700.0)] {
            let mut bench = Bench::new(size);
            Look::GRAPHITE.sync(&mut bench.ui);
            let mut build = |ui: &mut Ui| {
                view(ui, &t, &snap, 0, Some(0), &mut state, &mut out)
                    .w(size.0)
                    .h(size.1)
            };
            bench.frame(Input::default(), &mut build);
            bench.frame(Input::default(), &mut build);
            let px = bench.render(1.0);
            let sel_r = bench.rect("ed-0-param-row-0");
            let unsel_r = bench.rect("ed-0-param-row-1");
            let sel_px = pixel(&px, sel_r.x + 1.0, sel_r.y + sel_r.h * 0.5);
            let unsel_px = pixel(&px, unsel_r.x + 1.0, unsel_r.y + unsel_r.h * 0.5);
            let control = Plane::Control.color(&t).to_srgb_rgba8();
            let panel = Plane::Panel.color(&t).to_srgb_rgba8();
            assert!(
                close(sel_px, control),
                "selected macro row {sel_px:?} != Control {control:?} at {size:?}"
            );
            assert!(
                close(unsel_px, panel),
                "unselected macro row {unsel_px:?} != Panel {panel:?} at {size:?}"
            );
            assert!(
                sel_px[0] > unsel_px[0],
                "selected row must be lighter than panel: {sel_px:?} vs {unsel_px:?}"
            );
        }
    }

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

    #[test]
    fn engine_parameters_route_respects_active_group_and_drops_fake_host_toggle() {
        let t = Look::GRAPHITE.kit();
        let snap = EditorSnapshot::default();
        let mut out = Vec::new();
        let mut bench = Bench::new((1000.0, 520.0));
        Look::GRAPHITE.sync(&mut bench.ui);

        let mut build = |ui: &mut Ui| {
            engine_parameters_table(ui, &t, &snap, 0, Some(3), &mut out)
                .w(1000.0)
                .h(520.0)
        };
        bench.frame(Input::default(), &mut build);
        bench.frame(Input::default(), &mut build);

        assert!(
            bench.ui.rect("ed-0-param-host-0").is_none(),
            "misleading local Host toggle must be removed"
        );
        let btn = bench.rect("ed-0-eng-route-0");
        bench.click(morf_kit::testing::centre(btn), &mut build);
        assert!(
            out.iter().any(|a| matches!(
                a,
                Action::Edit {
                    part: 0,
                    op: EditOp::AddModRoute { group: 3, .. },
                    ..
                }
            )),
            "+ Route must target active group 3, never hardcoded group 0: {out:?}"
        );

        // With no active group, + Route is not offered.
        let mut none_out = Vec::new();
        let mut bench_none = Bench::new((1000.0, 520.0));
        Look::GRAPHITE.sync(&mut bench_none.ui);
        let mut build_none = |ui: &mut Ui| {
            engine_parameters_table(ui, &t, &snap, 0, None, &mut none_out)
                .w(1000.0)
                .h(520.0)
        };
        bench_none.frame(Input::default(), &mut build_none);
        assert!(
            bench_none.ui.rect("ed-0-eng-route-0").is_none(),
            "with no active group, + Route must not silently fall back to group 0"
        );
    }
}
