//! Macros and parameters: live macro controls over two tables that share one set of columns.
//!
//! - Strip: one bar (or toggle) per macro, wired to `EditOp::SetMacroValue`.
//! - Bind row: maps the selected macro to one more target (`EditOp::BindMacro`).
//! - Parameters: every macro with its type, target, host visibility, range and value.
//! - Engine parameters: the MIDI and MPE controllers with their live route (`EditOp::AddModRoute`).

use std::collections::{HashMap, HashSet};

use kontra_design::tally;
use kontra_protocol::edit::{EditOp, EditorMacro, EditorSnapshot};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Role, Skin, Tokens, Tone, activated};
use morf_kit_controls::ToggleStyle;
use morf_kit_entry::{EntryOpts, entry};

use super::super::Action;
use super::mapping_wave::{
    caption, columns, compact_drag, flush_well, icon_btn, link, mono, panes, stacked,
};
use super::widgets::{
    WorkbenchUiState, drag_tx_id, emit_edit, hero_knob, kit_bar, kit_btn_ghost, kit_btn_soft,
    kit_toggle, plane,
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

    let name_opts = EntryOpts {
        placeholder: "New parameter".to_owned(),
        ..EntryOpts::default()
    };
    let name_r = entry(
        ui,
        t,
        &format!("ed-{part}-macro-new-name"),
        &mut state.macro_new_name,
        &name_opts,
    );
    let (add_el, add_hit) = kit_btn_ghost(ui, t, format!("ed-{part}-macro-add"), "+ Parameter");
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

    let filter_opts = EntryOpts {
        placeholder: "Filter".to_owned(),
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

    let mut page = vec![panes([
        name_r.el.flex(1.0).min_w(0),
        add_el,
        filter_r.el.flex(1.0).min_w(0),
        resync_el.tip("Show hidden parameters and drop local values"),
    ])];
    page.extend(macro_strip(ui, t, snap, part, state, &local, out));
    if let Some(m) = visible_selected.filter(|m| !local.hidden.contains(&m.index)) {
        page.push(macro_binding_editor(ui, t, part, m, state, out));
    }
    page.push(instrument_parameters_table(
        ui, t, snap, part, state, &mut local, out,
    ));
    page.push(engine_parameters_table(ui, t, snap, part, out));

    *ui.local::<ParamsTableState>(local_id) = local;
    stacked(t, page)
}

/// One table line. Both tables build their lines here, so their columns line up.
fn table_row(
    t: &Tokens,
    [name, kind, target, host, min, max, default, current, end]: [El; 9],
) -> El {
    let num = t.size.control * 2.4;
    let fixed = |el: El, w: f32| el.w(w).shrink(0);
    strip_nowrap(
        t,
        [
            name.flex(2.0).min_w(0),
            fixed(kind, num),
            target.flex(3.0).min_w(0),
            fixed(host, num),
            fixed(min, num),
            fixed(max, num),
            fixed(default, num),
            fixed(current, num),
            fixed(end, t.size.control),
        ],
    )
    .align(Align::Center)
    .pad((t.space.s, 0.0))
    .h(t.size.control)
}

fn table_header(t: &Tokens, title: &str, [kind, target, host]: [&str; 3]) -> El {
    let text = |s: &str| caption(t, s, Tone::Dim);
    let num = |s: &str| text(s).text_align(TextAlign::End);
    let head = table_row(
        t,
        [
            caption(t, title, Tone::Ink),
            text(kind),
            text(target),
            text(host),
            num("Min"),
            num("Max"),
            num("Default"),
            num("Current"),
            row![],
        ],
    );
    plane(t, Role::Group, head)
}

fn number(v: f32, tone: Tone) -> El {
    tally(format!("{v:.2}"), "-00.00", tone)
}

/// The most live macros drawn as dials.
const MAX_DIALS: usize = 8;

/// The live macro controls, equally wide. `None` when there is no macro to show.
fn macro_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    state: &mut WorkbenchUiState,
    local: &ParamsTableState,
    out: &mut Vec<Action>,
) -> Option<El> {
    let visible: Vec<&EditorMacro> = snap
        .macros
        .iter()
        .filter(|m| !local.hidden.contains(&m.index))
        .collect();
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
            strip_nowrap(t, [caption(t, &m.name, Tone::Dim), row![], tog_el])
                .align(Align::Center)
                .pad((t.space.s, 0.0))
        } else {
            let readout = format!("{:.0}%", cur * 100.0);
            let control = if dials < MAX_DIALS {
                hero_knob
            } else {
                kit_bar
            };
            dials += 1;
            let (bar_el, value, changed) = control(
                ui,
                t,
                Id::from(control_id),
                &m.name,
                f64::from(cur),
                (0.0, 1.0, f64::from(m.default_value)),
                &readout,
                None,
            );
            if changed {
                let next = value as f32;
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
            row![bar_el].justify(Justify::Center).pad((0.0, t.space.s))
        };

        cells.push(control_el);
    }

    let id = format!("ed-{part}-macro-strip");
    Some(columns(ui, t, id, t.size.control * 5.0, cells))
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
        .filter(|m| !local.hidden.contains(&m.index))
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
        let (type_el, type_hit) = link(
            ui,
            t,
            format!("ed-{part}-param-type-{}", m.index),
            format!("Control type of {}", m.name),
            type_lbl,
        );
        if type_hit {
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
        let name_el = caption(t, m.name.as_str(), Tone::Ink)
            .id(&name_id)
            .control(A11y::new(format!("Select parameter {}", m.name), "button"));
        let target_el = caption(
            t,
            binding_summary(m),
            if m.bindings.is_empty() {
                Tone::Dim
            } else {
                Tone::Ink
            },
        );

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

        let (rm_el, rm_hit) = icon_btn(
            ui,
            t,
            format!("ed-{part}-param-rm-{}", m.index),
            "Hide and reset. Re-Sync brings it back",
            "×",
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

        let line = table_row(
            t,
            [
                name_el,
                row![type_el.tip("Bar or toggle")],
                target_el,
                row![host_el],
                number(min_v, Tone::Dim),
                number(max_v, Tone::Dim),
                number(m.default_value, Tone::Dim),
                number(scaled_cur, Tone::Ink)
                    .id(&cur_id)
                    .cursor(Cursor::Pointer)
                    .control(A11y::new(format!("Reset {}", m.name), "button"))
                    .tip("Reset to default"),
                rm_el,
            ],
        );
        rows.push(if is_sel {
            Skin::new(Role::Control).apply(t, line)
        } else {
            line
        });
    }

    let header = table_header(t, "Instrument parameters", ["Type", "Target", "Host"]);
    stacked(t, [header, flush_well(t, rows)])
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

    let (min_el, min_val, min_chg) = compact_drag(
        ui,
        t,
        format!("ed-{part}-macro-bind-min"),
        "Min",
        f64::from(state.macro_bind_min),
        (0.0, 1.0, 0.0, 0),
        &format!("{:.0}%", state.macro_bind_min * 100.0),
    );
    let (max_el, max_val, max_chg) = compact_drag(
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

    let (bind_el, bind_hit) = kit_btn_soft(ui, t, format!("ed-{part}-macro-bind-add"), "+ Bind");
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

    let bind_row = panes([
        strip_nowrap(t, [caption(t, &m.name, Tone::Ink)])
            .align(Align::Center)
            .pad((t.space.s, 0.0))
            .h(t.size.control)
            .flex(1.0)
            .min_w(0),
        tgt_r.el.flex(1.0).min_w(0),
        min_el,
        max_el,
        bind_el,
    ]);
    // The table already shows a single binding.
    if m.bindings.len() < 2 {
        return bind_row;
    }
    let bound = m.bindings.iter().map(|b| {
        table_row(
            t,
            [
                row![],
                row![],
                caption(t, display_macro_target(&b.target_id), Tone::Ink),
                row![],
                number(b.min, Tone::Dim),
                number(b.max, Tone::Dim),
                row![],
                row![],
                row![],
            ],
        )
    });
    stacked(t, [bind_row, flush_well(t, bound)])
}

fn engine_parameters_table(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    out: &mut Vec<Action>,
) -> El {
    let mut rows: Vec<El> = Vec::with_capacity(ENGINE_PARAMS.len());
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
            caption(t, r.target.as_str(), Tone::Ink)
        } else {
            let (route_btn, route_hit) = link(
                ui,
                t,
                format!("ed-{part}-eng-route-{idx}"),
                format!("Route {}", ep.name),
                "+ Route",
            );
            if route_hit {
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
            row![route_btn]
        };

        rows.push(table_row(
            t,
            [
                caption(t, ep.name, Tone::Ink),
                mono(t, ep.map_label, Tone::Dim),
                route_el,
                row![],
                number(ep.min, Tone::Dim),
                number(ep.max, Tone::Dim),
                number(ep.default_val, Tone::Dim),
                tally(live_text, "-00.00", Tone::Ink),
                row![],
            ],
        ));
    }

    let header = table_header(t, "Engine parameters", ["Map", "Route", ""]);
    stacked(t, [header, flush_well(t, rows)])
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
