//! Macros & Auto-Macro Performance UI Builder.
//!
//! Live-wired to `EditorSnapshot::macros`, `EditOp::AddMacro`, and `EditOp::BindMacro`
//! (1-to-N parameter target + min/max range), plus an interactive live preview of the
//! Auto-Macro Performance View.

use kontra_protocol::edit::{EditOp, EditorMacro, EditorSnapshot};
use morf::prelude::*;
use morf_kit::container::{bar, card, field_row, group, section, strip, strip_nowrap, well};
use morf_kit::{Face, Role, Skin, Tokens, Tone, Type, activated, label};
use morf_kit_entry::{EntryOpts, entry};

use super::super::Action;
use super::widgets::{
    EditorVal, WorkbenchUiState, emit_edit, kit_btn_primary, kit_btn_soft, kit_knob, kit_slider,
};

const MACRO_TARGETS: [&str; 10] = [
    "inst.volume",
    "inst.pan",
    "inst.tune",
    "group.0.volume",
    "group.0.tune",
    "group.0.env.attack",
    "group.0.env.release",
    "fx.0.cutoff",
    "fx.0.resonance",
    "fx.0.mix",
];

#[allow(clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    // --- 1. Add Macro Bar ---
    let name_opts = EntryOpts {
        placeholder: format!("Macro {} name", snap.macros.len() + 1),
        ..EntryOpts::default()
    };
    let name_r = entry(
        ui,
        t,
        &format!("ed-{part}-macro-new-name"),
        &mut state.macro_new_name,
        &name_opts,
    );
    let (add_el, add_hit) = kit_btn_primary(ui, t, format!("ed-{part}-macro-add"), "+ Add Macro");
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

    let header = card(
        t,
        [bar(
            t,
            [label(
                t,
                format!("Macros & Performance UI ({})", snap.macros.len()),
            )
            .ty(Type::Title)
            .tone(Tone::Ink)
            .el()],
            [strip_nowrap(t, [name_r.el, add_el])],
        )],
    );

    let mut page: Vec<El> = vec![header];

    // --- 2. Live Preview of Auto-Macro Performance View ---
    page.push(performance_preview(ui, t, snap, part, state));

    // --- 3. Selected Macro 1-to-N Binding Editor ---
    if let Some(m) = snap
        .macros
        .iter()
        .find(|m| m.index == state.macro_selected)
        .or_else(|| snap.macros.first())
    {
        state.macro_selected = m.index;
        page.push(macro_binding_editor(ui, t, part, m, state, out));
    }

    group(t, page)
}

fn performance_preview(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    state: &mut WorkbenchUiState,
) -> El {
    if snap.macros.is_empty() {
        return section(
            t,
            "Auto-Macro Performance View (Live Preview)",
            [well(
                t,
                [label(
                    t,
                    "No macros authored yet — click + Add Macro above to build a Performance UI strip.",
                )
                .ty(Type::Body)
                .tone(Tone::Dim)
                .el()],
            )],
        );
    }

    let mut macro_cells: Vec<El> = Vec::with_capacity(snap.macros.len());
    for m in &snap.macros {
        let cur = state
            .macro_live_vals
            .get(&m.index)
            .copied()
            .unwrap_or(m.value);
        let readout = format!("{:.0}%", cur * 100.0);
        let mut mv = EditorVal::new(
            format!("ed-{part}-macro-live-{}", m.index),
            &m.name,
            f64::from(cur),
            0.0,
            1.0,
            f64::from(m.default_value),
            &readout,
        );
        let knob_el = kit_knob(ui, t, &mut mv, &m.name, &readout, None);
        if mv.changed {
            state.macro_live_vals.insert(m.index, mv.value as f32);
        }

        let sel_id = format!("ed-{part}-macro-sel-{}", m.index);
        if activated(ui, &sel_id) {
            state.macro_selected = m.index;
        }
        let is_sel = state.macro_selected == m.index;
        let bind_badge = label(t, format!("{} targets", m.bindings.len()))
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(if is_sel { Tone::Accent } else { Tone::Dim })
            .el()
            .id(&sel_id)
            .control(A11y::new(
                format!("Inspect bindings for {}", m.name),
                "button",
            ));

        macro_cells.push(
            Skin::new(if is_sel { Role::Control } else { Role::Group })
                .apply(t, group(t, [knob_el, bind_badge])),
        );
    }

    section(
        t,
        "Auto-Macro Performance View (Live Preview)",
        [card(t, [strip(t, macro_cells)])],
    )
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
        &MACRO_TARGETS,
    );

    let mut min_v = EditorVal::new(
        format!("ed-{part}-macro-bind-min"),
        "Min",
        f64::from(state.macro_bind_min),
        0.0,
        1.0,
        0.0,
        format!("{:.0}%", state.macro_bind_min * 100.0),
    );
    let mut max_v = EditorVal::new(
        format!("ed-{part}-macro-bind-max"),
        "Max",
        f64::from(state.macro_bind_max),
        0.0,
        1.0,
        1.0,
        format!("{:.0}%", state.macro_bind_max * 100.0),
    );
    let min_el = kit_slider(
        ui,
        t,
        &mut min_v,
        "Min",
        &format!("{:.0}%", state.macro_bind_min * 100.0),
        None,
    );
    let max_el = kit_slider(
        ui,
        t,
        &mut max_v,
        "Max",
        &format!("{:.0}%", state.macro_bind_max * 100.0),
        None,
    );
    if min_v.changed {
        state.macro_bind_min = min_v.value as f32;
    }
    if max_v.changed {
        state.macro_bind_max = max_v.value as f32;
    }

    let (bind_el, bind_hit) =
        kit_btn_soft(ui, t, format!("ed-{part}-macro-bind-add"), "+ Bind Target");
    if bind_hit {
        let target_id = MACRO_TARGETS
            .get(state.macro_bind_target_idx)
            .copied()
            .unwrap_or("inst.volume")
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
            [label(t, &b.target_id)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .el()],
            [
                label(t, format!("{:.0}% → {:.0}%", b.min * 100.0, b.max * 100.0))
                    .ty(Type::Caption)
                    .face(Face::Mono)
                    .tone(Tone::Accent)
                    .el(),
            ],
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

    section(
        t,
        format!("Bindings · {} (1-to-N)", m.name),
        [card(
            t,
            [
                strip(
                    t,
                    [field_row(t, "Target", tgt_r.el), min_el, max_el, bind_el],
                ),
                bindings_body,
            ],
        )],
    )
}
