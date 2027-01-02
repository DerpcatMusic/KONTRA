//! Numbered source banks share one full-size modulator editor. Each number
//! selects a source and its adjacent handle starts a route.

use std::sync::Arc;

use kontra_design::icons::{Icon, glyph};
use kontra_design::ui::{self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, HAIR, MICRO, NOTCH, SPACE, TIGHT, a11y_button};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEnvelope, EditorLfo, EditorMacro, EditorModEnvelope, EditorModRoute,
    EditorSelection, EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{ScalarValue, Taper, Tokens, Tone, activated};
use morf_kit_curve::{CurveConstraints, CurveModel, CurveState, CurveSurface, Knot, SegmentMode};
use morf_kit_data::guide_line;
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, separator};

use super::super::Action;
use super::macros_ui;
use super::mod_link::{self, LinkCx, MAX_MOD_ENVELOPES, MAX_MOD_LFOS, SourceFace};
use super::modulation::{
    LFO_CURVE_PRESETS, LFO_MODE_LABELS, MOD_SOURCES, PLOT_STEPS, RANDOM, RESPONSE_STEPS,
    SHAPER_PRESETS, SMOOTH_RANDOM, choice, editor_knots_to_model, env_outline, handle_id,
    hash_lfo_curve, is_expression, is_shapeless, lfo_fallback_knots, lfo_index, match_lfo_preset,
    model_nodes, model_points, model_to_editor_knots, mpe_to_curve, next_lfo_segment_mode, plot,
    pointer_in, random_sample, sample_mpe_5, time, typed,
};
use super::widgets::{
    LfoCurveState, ModSelection, WorkbenchUiState, drag_tx_id, emit_edit, fact, hash_val,
    source_color,
};

/// Number of columns per bank row in the unified bottom modulator dock.
const BANK_COLUMNS: usize = 8;
/// Minimum height of the precision curve canvas in the Selected Modulator Editor.
const EDITOR_CURVE_MIN_H: f32 = CONTROL * 3.5;

/// A [`ui::section`] whose body fills whatever height its parent allocates (for pinned panes
/// and bottom docks containing flex canvases or scrollable lists).
pub(super) fn filled_section(t: &Tokens, title: &str, end: El, body: El) -> El {
    let head = ui::head(
        t,
        Plane::Panel,
        ui::text(t, title, TextSize::Body, TextTone::Primary),
        end,
    );
    ui::region(
        t,
        Plane::Panel,
        ui::down(t, [head, body.flex(1.0).min_h(0)])
            .grow(1.0)
            .min_h(0),
    )
}

/// ID namespace for the shared bottom modulator bank (`Sound` vs `Mod` tabs).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BankIds {
    Sound,
    Mod,
}

/// Lane-local transient state for the modulator dock and precision editor.
pub(super) struct ModDockLocal {
    /// LFO index whose categorized 16-preset bank menu is currently open.
    pub(super) lfo_preset_menu: Option<usize>,
    /// Dedicated AHDSR `CurveSurface` so mounting `mod_dock::view` inside Setup never collides
    /// with Setup's own `state.amp_env_surface`.
    env_surface: CurveSurface,
    env_model: CurveModel,
    env_hash: u64,
    /// Dedicated AHDSR `CurveSurface` for group modulation envelopes (`Envelope 2..16`).
    mod_env_surface: CurveSurface,
    mod_env_model: CurveModel,
    mod_env_hash: u64,
}

impl Default for ModDockLocal {
    fn default() -> Self {
        let mut st = CurveState::new();
        st.ruler_height = 0.0;
        let mut mod_st = CurveState::new();
        mod_st.ruler_height = 0.0;
        Self {
            lfo_preset_menu: None,
            env_surface: CurveSurface::new(st, 0),
            env_model: env_to_curve(&EditorEnvelope::default()),
            env_hash: 0,
            mod_env_surface: CurveSurface::new(mod_st, 0),
            mod_env_model: env_to_curve(&EditorEnvelope::default()),
            mod_env_hash: 0,
        }
    }
}

/// Shared context passed across dock tiles and the single precision editor.
#[derive(Clone, Copy)]
pub(super) struct DockCtx<'a> {
    /// Sound shows the selected editor between the bank and its routes.
    pub(super) compact: bool,
    pub(super) part: usize,
    pub(super) grp: usize,
    pub(super) targets: &'a [usize],
    pub(super) routes: &'a [&'a EditorModRoute],
    pub(super) lfos: &'a [EditorLfo],
    pub(super) mod_envelopes: &'a [EditorModEnvelope],
    pub(super) snap: &'a EditorSnapshot,
}

impl<'a> DockCtx<'a> {
    fn well(self, t: &Tokens, canvas: El) -> El {
        let well = ui::region(
            t,
            Plane::Well,
            col![canvas.grow(1.0).min_h(0)]
                .align(Align::Stretch)
                .pad(TIGHT)
                .grow(1.0)
                .min_h(0),
        )
        .flex(1.0);
        if self.compact {
            well.min_h(CONTROL * 3.5)
        } else {
            well.min_h(EDITOR_CURVE_MIN_H)
        }
    }

    fn curve_editor(
        self,
        t: &Tokens,
        title: &str,
        end: El,
        canvas: El,
        min_col: f32,
        fields: Vec<El>,
    ) -> El {
        if self.compact {
            let title = ui::text(t, title, TextSize::Body, TextTone::Primary);
            let header = ui::head(t, Plane::Panel, title, end);
            let rail = col(fields)
                .align(Align::Stretch)
                .justify(Justify::Center)
                .full_h();
            let body = ui::rail(t, CONTROL * 5.75, rail, canvas.pad(TIGHT))
                .flex(1.0)
                .min_h(0);
            return ui::down(t, [header, body]).full_h();
        }
        let params = ui::fields(t, min_col, fields).shrink(0);
        filled_section(t, title, end, ui::down(t, [self.well(t, canvas), params]))
    }

    #[must_use]
    pub(super) fn link_cx(&self) -> LinkCx<'a> {
        LinkCx {
            part: self.part,
            group: self.grp,
            groups: self.targets,
            snap: self.snap,
        }
    }
}

/// Resolves the currently active modulator name from `state.selected_mod`.
#[must_use]
pub(super) fn active_source_name(cx: DockCtx<'_>, state: &WorkbenchUiState) -> String {
    match &state.selected_mod {
        ModSelection::Source(name) if !name.is_empty() => name.clone(),
        ModSelection::Route { group, route } => cx
            .routes
            .iter()
            .find(|r| r.group == *group && r.index == *route)
            .map(|r| r.source.clone())
            .unwrap_or_else(|| default_source_name(cx)),
        _ => default_source_name(cx),
    }
}

fn default_source_name(cx: DockCtx<'_>) -> String {
    if !cx.lfos.is_empty() {
        "LFO 1".to_owned()
    } else {
        MOD_SOURCES[2].to_owned()
    }
}

/// Parses `"Envelope N"` / `"Env N"` (`N >= 2`) into its 0-based `Group::envelopes` index (`>= 1`).
#[must_use]
pub(super) fn mod_env_index(source: &str) -> Option<usize> {
    let rest = source
        .trim()
        .strip_prefix("Envelope ")
        .or_else(|| source.trim().strip_prefix("Env "))?;
    let n: usize = rest.trim().parse().ok()?;
    (n >= 2).then_some(n - 1)
}

/// Renders the unified Mod tab chrome:
///
/// 1. Compact top bar (group picker, drag hint, `+ LFO`, `+ Env`, `+ Macro`),
/// 2. Unified bottom Modulators Dock (`source_bank` left + `selected_editor` right), matching the
///    exact bottom-dock spatial model used in `Sound`.
///
/// Returns `(top_bar, bottom_dock, popups)` where `popups` holds any hoisted preset menus.
pub(super) fn render_unified_bottom_dock(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    env: &EditorEnvelope,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> (El, El, Vec<El>) {
    let local_id = format!("kontra-mod-dock-local-{}", cx.part);
    let mut local = std::mem::take(ui.local::<ModDockLocal>(&local_id));
    let mut popups = Vec::new();

    let header = top_bar(ui, t, cx, selection, state, out);
    let before = active_source_name(cx, state);
    let bank = source_bank(ui, t, cx, &before, BankIds::Mod, state, out);
    let active = active_source_name(cx, state);
    if active != before {
        local.lfo_preset_menu = None;
        ui.request_frame();
    }
    let editor = selected_editor(ui, t, cx, env, state, &mut local, &mut popups, out);
    let bottom_dock = ui::region(
        t,
        Plane::Panel,
        ui::across(
            t,
            [
                bank.w(clamp_len(CONTROL * 8.25, 28.0, CONTROL * 13.5))
                    .shrink(0),
                editor.flex(1.0).min_w(0),
            ],
        )
        .grow(1.0)
        .min_h(0),
    );

    *ui.local::<ModDockLocal>(&local_id) = local;
    (header, bottom_dock, popups)
}

pub(super) fn add_lfo(cx: DockCtx<'_>, wave: u8, out: &mut Vec<Action>) {
    for &group in cx.targets {
        emit_edit(
            out,
            cx.part,
            0,
            EditOp::AddLfo {
                group,
                wave,
                rate_hz: if cx.compact { 2.0 } else { 1.2 },
            },
        );
    }
}

pub(super) fn add_mod_env(cx: DockCtx<'_>, out: &mut Vec<Action>) {
    for &group in cx.targets {
        emit_edit(
            out,
            cx.part,
            0,
            EditOp::AddModEnvelope {
                group,
                attack_ms: 10.0,
                hold_ms: 0.0,
                decay_ms: 300.0,
                sustain: 0.0,
                release_ms: 200.0,
            },
        );
    }
}

pub(super) fn create_macro(cx: DockCtx<'_>, state: &mut WorkbenchUiState, out: &mut Vec<Action>) {
    let next_idx = cx.snap.macros.len();
    let name = format!("Macro {}", next_idx + 1);
    state.selected_mod = ModSelection::Source(name.clone());
    state.macro_selected = next_idx;
    emit_edit(
        out,
        cx.part,
        0,
        EditOp::AddMacro {
            name,
            default_value: 0.5,
        },
    );
}

/// Compact 1-line header for the `Mod` tab: title + group picker + drag hint + `+ LFO / + Env / + Macro`.
fn top_bar(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let lfo_count = cx.lfos.len().min(MAX_MOD_LFOS);
    let extra_env_count = cx.mod_envelopes.iter().filter(|e| e.index >= 1).count();
    let hint = if let Some(held) = state.mod_link.held_source() {
        ui::text(
            t,
            format!("{held}: drag to any highlighted parameter"),
            TextSize::Caption,
            TextTone::Primary,
        )
    } else if extra_env_count > 0 {
        let count_txt = format!("{lfo_count} LFO · {extra_env_count} Env — drag + to target");
        fact(t, &count_txt)
    } else {
        let count_txt = format!("{lfo_count}/{MAX_MOD_LFOS} LFOs — drag + to target");
        fact(t, &count_txt)
    }
    .min_w(0)
    .shrink(1);
    let can_add_lfo = cx.lfos.len() < MAX_MOD_LFOS;
    let add_btn = ui::press(
        ui,
        t,
        format!("ed-{part}-mod-lfo-add"),
        None,
        "+ LFO",
        PressTone::Quiet,
    );
    if add_btn.changed && can_add_lfo {
        let next_name = format!("LFO {}", cx.lfos.len() + 1);
        state.selected_mod = ModSelection::Source(next_name);
        add_lfo(cx, 0, out);
    }
    let add_el = if can_add_lfo {
        add_btn.el
    } else {
        add_btn.el.opacity(0.4).tip("Maximum 16 LFOs per group")
    };

    let needed_env_slots = if cx.mod_envelopes.is_empty() { 2 } else { 1 };
    let can_add_env = cx.mod_envelopes.len() + needed_env_slots <= MAX_MOD_ENVELOPES;
    let add_env_btn = ui::press(
        ui,
        t,
        format!("ed-{part}-mod-env-add"),
        None,
        "+ Env",
        PressTone::Quiet,
    );
    if add_env_btn.changed && can_add_env {
        let next_num = if cx.mod_envelopes.is_empty() {
            2
        } else {
            cx.mod_envelopes.len() + 1
        };
        state.selected_mod = ModSelection::Source(format!("Envelope {next_num}"));
        add_mod_env(cx, out);
    }
    let add_env_el = if can_add_env {
        add_env_btn.el
    } else {
        add_env_btn
            .el
            .opacity(0.4)
            .tip("Maximum 16 envelopes per group")
    };

    let add_macro = ui::press(
        ui,
        t,
        format!("ed-{part}-mod-macro-add"),
        None,
        "+ Macro",
        PressTone::Quiet,
    );
    if add_macro.changed {
        create_macro(cx, state, out);
    }

    let mut head_start =
        vec![ui::text(t, "Modulation", TextSize::Body, TextTone::Primary).shrink(0)];
    if cx.snap.groups.len() > 1 {
        let group_names: Vec<std::borrow::Cow<'_, str>> = cx
            .snap
            .groups
            .iter()
            .map(|g| {
                if g.name.trim().is_empty() {
                    format!("Group {}", g.index + 1).into()
                } else {
                    g.name.as_str().into()
                }
            })
            .collect();
        let group_refs: Vec<&str> = group_names.iter().map(AsRef::as_ref).collect();
        let mut grp_pos = cx
            .snap
            .groups
            .iter()
            .position(|g| g.index == cx.grp)
            .unwrap_or(0);
        let group_pick = ui::pick(
            ui,
            t,
            &format!("ed-{part}-mod-group-pick"),
            "Active group",
            &mut grp_pos,
            &group_refs,
        );
        if group_pick.changed
            && let Some(chosen) = cx.snap.groups.get(grp_pos)
        {
            let part_u8 = u8::try_from(part).unwrap_or(0);
            selection.scope = EditScope::Group {
                part: part_u8,
                group: chosen.index,
            };
            state.last_valid_group = Some(chosen.index);
            state.explicit_root = false;
            if matches!(state.selected_mod, ModSelection::Route { .. }) {
                state.selected_mod = ModSelection::None;
            }
            ui.request_frame();
        }
        head_start.push(group_pick.el);
    }
    head_start.push(hint);

    ui::head(
        t,
        Plane::Panel,
        strip_nowrap(t, head_start),
        strip_nowrap(t, [add_el, add_env_el, add_macro.el]).align(Align::Center),
    )
}

/// Shared 4-row bottom modulator selector bank (`LFO`, `Env`, `Play`, `Mac`) used by both `Sound`
/// and `Mod`. Populated slots sit on recessed `Plane::Well` keycaps separated by 1px Panel
/// hairlines (clearly distinct from the `Plane::Panel` dock ground), the selected slot rises to
/// `Plane::Control`, and empty uncreated positions remain quiet dim numerals.
#[allow(clippy::too_many_lines)]
pub(super) fn source_bank(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    active: &str,
    ids: BankIds,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let (part, group) = (cx.part, cx.grp);
    let mut rows = Vec::new();
    let mut lane = |label: &str, columns, buttons: Vec<El>| {
        let label = row![ui::text(t, label, TextSize::Caption, TextTone::Secondary)]
            .align(Align::Center)
            .h(CONTROL)
            .w(CONTROL * 1.25);
        let cells = grid(columns, buttons).flex(1.0).min_w(0);
        rows.push(row![label, cells].align(Align::Start).shrink(0));
    };

    for (label, key, count, limit) in [
        ("LFO", "lfo", cx.lfos.len(), MAX_MOD_LFOS),
        (
            "Env",
            "env",
            cx.mod_envelopes.len().max(1),
            MAX_MOD_ENVELOPES,
        ),
        ("Mac", "macro", cx.snap.macros.len(), usize::MAX),
    ] {
        let mut buttons = Vec::new();
        let mut seen_macros = Vec::new();
        for at in 0..count {
            let m_idx = if key == "macro" {
                let Some(item) = cx.snap.macros.get(at) else {
                    continue;
                };
                if seen_macros.contains(&item.index) {
                    continue;
                }
                seen_macros.push(item.index);
                Some(item.index)
            } else {
                None
            };
            let number = (m_idx.unwrap_or(at) + 1).to_string();
            let name = match key {
                "env" if at == 0 => MOD_SOURCES[2].to_owned(),
                "env" => format!("Envelope {number}"),
                "macro" => format!("Macro {number}"),
                _ => format!("LFO {number}"),
            };
            let id = match (ids, key) {
                (BankIds::Sound, _) => format!("ed-{part}-sf-{key}-{group}-{at}-select"),
                (BankIds::Mod, "lfo") => format!("ed-{part}-mod-tile-lfo-{at}"),
                (BankIds::Mod, "env") if at == 0 => format!("ed-{part}-mod-tile-env"),
                (BankIds::Mod, "env") => {
                    let env_idx = cx.mod_envelopes.get(at).map_or(at, |e| e.index);
                    format!("ed-{part}-mod-tile-modenv-{env_idx}")
                }
                (BankIds::Mod, _) => {
                    let idx = m_idx.unwrap_or(at);
                    format!("ed-{part}-mod-chip-macro-{idx}")
                }
            };
            let mut selected = active.eq_ignore_ascii_case(&name);
            let face = if key == "env" && at == 0 {
                "A"
            } else {
                &number
            };
            let button = ui::switch(ui, t, &id, SwitchKind::Plain, face, &mut selected, true);
            if button.changed {
                state.selected_mod = ModSelection::Source(name.clone());
                if let Some(idx) = m_idx {
                    state.macro_selected = idx;
                }
            }
            if key != "macro" {
                mod_link::drag_source(ui, part, &id, &name);
            }
            let (tip, routed) = if key == "macro" {
                let Some(item) = cx.snap.macros.get(at) else {
                    continue;
                };
                (format!("{name} · {}", item.name), !item.bindings.is_empty())
            } else {
                let route_n = cx
                    .routes
                    .iter()
                    .filter(|r| r.source.eq_ignore_ascii_case(&name))
                    .count();
                (
                    format!("{name} · {route_n} routes · Drag to connect"),
                    route_n != 0,
                )
            };
            let inner_h = CONTROL - HAIR * 2.0;
            // Populated buttons sit on recessed `Plane::Well` keycaps with a 1px Panel border so
            // they are unmistakable from the background; selected rises to `Plane::Control`.
            let keycap = ui::region(
                t,
                Plane::Well,
                button
                    .el
                    .h(inner_h)
                    .grow(1.0)
                    .min_w(0)
                    .tip(tip)
                    .control(a11y_button(format!("Edit {name}"))),
            );
            let keycap = if selected {
                ui::framed(t, keycap)
            } else {
                keycap
            };
            let cell = if routed {
                let mark = ui::color_mark(source_color(t, &name))
                    .w(Len::Pct(60.0))
                    .h(NOTCH)
                    .anchor_xy(Align::Center, Align::End)
                    .pass_through();
                stack![keycap.full(), mark]
            } else {
                keycap
            };
            buttons.push(row([cell.full()]).h(CONTROL).pad(HAIR));
        }
        if count < limit {
            let id = match ids {
                BankIds::Sound => format!("ed-{part}-sf-{key}-add-{group}"),
                BankIds::Mod => format!("ed-{part}-mod-{key}-slot-add"),
            };
            let add = ui::press(
                ui,
                t,
                id,
                Some(Icon::Plus),
                &format!("Add {label} {}", count + 1),
                PressTone::Quiet,
            );
            if add.changed {
                let next = count + 1;
                match key {
                    "lfo" => {
                        add_lfo(cx, 0, out);
                        state.selected_mod = ModSelection::Source(format!("LFO {next}"));
                    }
                    "env" => {
                        add_mod_env(cx, out);
                        state.selected_mod = ModSelection::Source(format!("Envelope {next}"));
                    }
                    _ => create_macro(cx, state, out),
                }
            }
            let inner_h = CONTROL - HAIR * 2.0;
            let add_cap = ui::region(t, Plane::Well, add.el.h(inner_h).min_w(0));
            buttons.push(row([add_cap.full()]).h(CONTROL).pad(HAIR));
        }
        let positions = if key == "macro" { BANK_COLUMNS } else { limit };
        for n in buttons.len() + 1..=positions {
            let num_el = ui::text(t, n.to_string(), TextSize::Caption, TextTone::Secondary);
            buttons.push(
                row![num_el]
                    .center()
                    .h(CONTROL)
                    .opacity(0.28)
                    .pass_through(),
            );
        }
        lane(label, BANK_COLUMNS, buttons);
    }

    let mut played = Vec::new();
    for (idx, (name, short)) in [
        (MOD_SOURCES[3], "Vel"),
        (MOD_SOURCES[4], "Whl"),
        (MOD_SOURCES[5], "AT"),
        (MOD_SOURCES[6], "Key"),
        (MOD_SOURCES[9], "Bnd"),
        (MOD_SOURCES[8], "Rnd"),
        (MOD_SOURCES[7], "MPE"),
        ("Release Vel", "Rel"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = match ids {
            BankIds::Sound => format!("ed-{part}-sf-modsrc-{group}-{}", idx + 1),
            BankIds::Mod => handle_id(part, name),
        };
        let selected = active.eq_ignore_ascii_case(name);
        if activated(ui, &id) {
            state.selected_mod = ModSelection::Source(name.to_owned());
        }
        let inner_h = CONTROL - HAIR * 2.0;
        let chip = mod_link::source(
            ui,
            t,
            cx.link_cx(),
            (&id, name),
            SourceFace::Compact(short, selected),
        )
        .h(inner_h);
        let chip = if selected { ui::framed(t, chip) } else { chip };
        played.push(row([chip.full()]).h(CONTROL).pad(HAIR));
    }
    lane("Play", BANK_COLUMNS / 2, played);
    rows.swap(2, 3);
    let scroll_id = match ids {
        BankIds::Sound => format!("ed-{part}-sf-sources"),
        BankIds::Mod => format!("ed-{part}-mod-dock-scroll"),
    };
    col(rows)
        .align(Align::Stretch)
        .justify(Justify::SpaceEvenly)
        .pad((TIGHT, TIGHT))
        .scroll_y()
        .id(scroll_id)
}

/// Zone 2: Single precision editor for the currently selected modulator.
#[allow(clippy::too_many_arguments)]
pub(super) fn selected_editor(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    env: &EditorEnvelope,
    state: &mut WorkbenchUiState,
    local: &mut ModDockLocal,
    popups: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let active = active_source_name(cx, state);

    if let Some(at) = lfo_index(&active) {
        if at < cx.lfos.len() {
            return lfo_editor(ui, t, cx, at, state, local, popups, out);
        }
        // Selected LFO was removed: fall back cleanly to the last LFO if any.
        if !cx.lfos.is_empty() {
            return lfo_editor(ui, t, cx, cx.lfos.len() - 1, state, local, popups, out);
        }
    }

    if let Some(env_idx) = mod_env_index(&active) {
        if let Some(mod_env) = cx.mod_envelopes.iter().find(|e| e.index == env_idx) {
            return mod_env_editor(ui, t, cx, mod_env, state, local, out);
        }
        let add = ui::press(
            ui,
            t,
            format!("ed-{}-mod-modenv-{env_idx}-new", cx.part),
            None,
            "+ Env",
            PressTone::Primary,
        );
        if add.changed {
            add_mod_env(cx, out);
        }
        return ui::section(
            t,
            &active,
            add.el,
            row![fact(t, &format!("{active} is not present in this group"))]
                .center()
                .h(CONTROL * 3.0),
        );
    }

    if active.eq_ignore_ascii_case(MOD_SOURCES[2])
        || active.eq_ignore_ascii_case("Envelope 1")
        || active.eq_ignore_ascii_case("Env 1")
    {
        return env_editor(ui, t, cx, env, state, local, out);
    }

    if let Some(macro_idx) = macro_index(&active)
        && let Some(m) = cx.snap.macros.iter().find(|m| m.index == macro_idx)
    {
        return macro_editor(ui, t, cx, m, state, out);
    }

    played_editor(ui, t, cx, &active, state, out)
}

fn macro_index(source: &str) -> Option<usize> {
    let rest = source.strip_prefix("Macro ")?;
    let num: usize = rest.split(':').next()?.trim().parse().ok()?;
    num.checked_sub(1)
}

// --- LFO Precision Editor ---

fn random_points(wave: u8, steps: usize) -> Vec<(f64, f64)> {
    (0..=steps)
        .map(|i| {
            let x = i as f32 / steps as f32;
            let y = random_sample(wave, x).mul_add(-0.44, 0.5);
            (f64::from(x), f64::from(y))
        })
        .collect()
}

fn preset_wave(t: &Tokens, idx: usize) -> Option<El> {
    const PRESET_STEPS: usize = 36;
    let points = if let Some(preset) = LFO_CURVE_PRESETS.get(idx) {
        model_points(&editor_knots_to_model(&preset.knots()), PRESET_STEPS)
    } else {
        let wave = *[RANDOM, SMOOTH_RANDOM].get(idx.checked_sub(LFO_CURVE_PRESETS.len())?)?;
        random_points(wave, PRESET_STEPS)
    };
    Some(
        plot(t, source_color(t, "LFO"))
            .curve(points)
            .zero(0.5)
            .el()
            .size(CONTROL * 1.4, CONTROL * 0.55),
    )
}

fn lfo_preset_menu_items(t: &Tokens, selected: usize) -> Vec<MenuItem<usize>> {
    let entry = |name: &'static str, idx: usize| {
        let mut row = item(name, idx).selected(selected == idx);
        if let Some(wave) = preset_wave(t, idx) {
            let label = ui::text(t, name, TextSize::Caption, TextTone::Primary);
            let face = strip_nowrap(t, [wave, label])
                .align(Align::Center)
                .pad((SPACE, TIGHT));
            row = row.face(face);
        }
        row
    };
    let mut rows = Vec::with_capacity(LFO_CURVE_PRESETS.len() + 6);
    for (title, range) in [
        ("Classic", 0..9),
        ("Envelopes", 9..13),
        ("Steps / Gates", 13..16),
    ] {
        rows.push(heading(title));
        for (idx, preset) in LFO_CURVE_PRESETS
            .iter()
            .enumerate()
            .take(range.end)
            .skip(range.start)
        {
            rows.push(entry(preset.name, idx));
        }
    }
    rows.push(separator());
    for (i, name) in ["Random", "Smooth Rnd"].into_iter().enumerate() {
        rows.push(entry(name, LFO_CURVE_PRESETS.len() + i));
    }
    rows
}

#[allow(clippy::too_many_arguments)]
fn shape_picker(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    at: usize,
    shape: &mut usize,
    shown: &str,
    step_count: usize,
    local: &mut ModDockLocal,
    popups: &mut Vec<El>,
) -> (El, bool) {
    let before = *shape;
    let n = step_count.max(1);
    let prev_idx = if before >= n {
        n - 1
    } else {
        (before + n - 1) % n
    };
    let next_idx = if before >= n { 0 } else { (before + 1) % n };
    let mut arrow = |icon: Icon, way: &str, to: usize| {
        let key = format!("{id}-{way}");
        let name = format!("{way} shape");
        let r = ui::press(ui, t, key, Some(icon), &name, PressTone::Quiet);
        if r.changed {
            *shape = to;
            local.lfo_preset_menu = None;
        }
        r.el
    };
    let prev = arrow(Icon::Left, "previous", prev_idx);
    let next = arrow(Icon::Right, "next", next_idx);

    if activated(ui, id) {
        let open = local.lfo_preset_menu == Some(at);
        local.lfo_preset_menu = (!open).then_some(at);
    }
    let face = strip_nowrap(
        t,
        [
            preset_wave(t, *shape)
                .unwrap_or_else(|| ui::text(t, shown, TextSize::Body, TextTone::Primary)),
            glyph(Icon::Down, MICRO, Fill::from(t.tone(Tone::Dim)), false),
        ],
    )
    .pad((SPACE, 0.0))
    .h(CONTROL);
    let trigger = ui::region(t, Plane::Well, face)
        .shrink(0)
        .id(id)
        .cursor(Cursor::Pointer)
        .tip(shown)
        .control(a11y_button(format!("LFO preset {shown}")));

    let mut open = local.lfo_preset_menu == Some(at);
    let rows = if open {
        lfo_preset_menu_items(t, *shape)
    } else {
        Vec::new()
    };
    let (menu, picked) =
        action_menu_at(ui, t, id, MenuPlace::default().columns(2), &mut open, rows);
    if local.lfo_preset_menu == Some(at) && !open {
        local.lfo_preset_menu = None;
    }
    if let Some(choice) = picked {
        *shape = choice;
        local.lfo_preset_menu = None;
    }
    if open {
        popups.push(ui::frame_menu(t, menu));
    }

    (row![prev, trigger, next].shrink(0), *shape != before)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn lfo_editor(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    at: usize,
    state: &mut WorkbenchUiState,
    local: &mut ModDockLocal,
    popups: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let name = format!("LFO {}", at + 1);
    let Some(lfo) = cx.lfos.get(at) else {
        let add = ui::press(
            ui,
            t,
            format!("ed-{part}-mod-lfo-{at}-new"),
            None,
            "+ Add LFO",
            PressTone::Primary,
        );
        if add.changed {
            add_lfo(cx, 0, out);
        }
        return ui::section(
            t,
            &name,
            add.el,
            row![fact(t, "No LFOs in group")].center().h(CONTROL * 3.0),
        );
    };

    let id = |what: &str| {
        if cx.compact {
            let what = if what == "freq" { "rate" } else { what };
            format!("ed-{part}-sf-lfo-{}-{}-{what}", cx.grp, lfo.index)
        } else {
            format!("ed-{part}-mod-lfo-{at}-{what}")
        }
    };
    let lfo_key = (cx.grp, lfo.index);
    let non_curve = is_shapeless(lfo.wave);
    let ink = source_color(t, &name);

    // Sync local CurveSurface model from snapshot whenever snapshot changes (never while dragging).
    let snap_hash = hash_lfo_curve(lfo);
    let from_snap = || {
        if lfo.curve.len() >= 2 {
            editor_knots_to_model(&lfo.curve)
        } else {
            editor_knots_to_model(&lfo_fallback_knots(lfo.wave))
        }
    };
    let entry = state
        .lfo_curves
        .entry(lfo_key)
        .or_insert_with(|| LfoCurveState::new(from_snap(), snap_hash));
    if entry.snap_hash != snap_hash && !entry.surface.state.is_dragging() {
        entry.model = from_snap();
        entry.snap_hash = snap_hash;
    }

    // Drive CurveSurface interaction before reading preset match so picker updates same-frame.
    let curve_id = id("curve");
    let mut curve_edited = false;
    if !non_curve {
        let place = pointer_in(ui, &curve_id);
        let edited = entry.surface.points(
            ui,
            &curve_id,
            &mut entry.model,
            place,
            morf_kit_curve::PointSpec {
                mode: SegmentMode::Smooth,
                step: [0.02, 0.02],
                next_mode: Some(next_lfo_segment_mode),
            },
        );
        if edited.changed {
            curve_edited = true;
            let knots = model_to_editor_knots(&entry.model);
            for &group in cx.targets {
                emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 35, group, lfo.index),
                    EditOp::SetGroupLfoCurve {
                        group,
                        lfo: lfo.index,
                        knots: knots.clone(),
                    },
                );
            }
        }
    }

    // Categorized 16-preset + Random `< Preset ▾ >` picker.
    let preset_count = LFO_CURVE_PRESETS.len();
    let random_idx = preset_count;
    let mut shapes: Vec<&str> = LFO_CURVE_PRESETS.iter().map(|p| p.name).collect();
    shapes.extend(["Random", "Smooth Rnd"]);
    let mut shape = if lfo.wave == RANDOM {
        random_idx
    } else if lfo.wave == SMOOTH_RANDOM {
        random_idx + 1
    } else if matches!(lfo.wave, 6 | 7) {
        let label = if lfo.wave_name.is_empty() {
            if lfo.wave == 6 { "Multi" } else { "Chaos" }
        } else {
            lfo.wave_name.as_str()
        };
        shapes.push(label);
        shapes.len() - 1
    } else if let Some(matched) = match_lfo_preset(&entry.model) {
        matched
    } else {
        shapes.push("Custom");
        shapes.len() - 1
    };

    let shown = shapes.get(shape).copied().unwrap_or("Custom");
    let (picker, picker_changed) = shape_picker(
        ui,
        t,
        &id("wave"),
        at,
        &mut shape,
        shown,
        preset_count + 2,
        local,
        popups,
    );

    let mut mode = usize::from(!lfo.free_clock);
    let (mode_el, mode_changed) = if cx.compact {
        let mut free = lfo.free_clock;
        let [free_label, retrigger_label] = LFO_MODE_LABELS;
        let button = ui::switch(
            ui,
            t,
            id("free"),
            SwitchKind::Plain,
            if free { free_label } else { retrigger_label },
            &mut free,
            true,
        );
        mode = usize::from(!free);
        (
            button
                .el
                .tip("Free runs continuously. Retrig restarts with each note."),
            button.changed,
        )
    } else {
        choice(ui, t, &id("mode"), &mut mode, &LFO_MODE_LABELS)
    };

    let mut head_end = vec![picker];
    let del = ui::press(
        ui,
        t,
        id("del"),
        Some(Icon::Close),
        "Remove LFO",
        PressTone::Danger,
    );
    if del.changed {
        for &group in cx.targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::RemoveLfo {
                    group,
                    lfo: lfo.index,
                },
            );
        }
        if at > 0 {
            state.selected_mod = ModSelection::Source(format!("LFO {at}"));
        } else if cx.lfos.len() > 1 {
            state.selected_mod = ModSelection::Source("LFO 1".to_owned());
        } else {
            state.selected_mod = ModSelection::Source(MOD_SOURCES[2].to_owned());
        }
    }
    head_end.push(del.el);

    // Both layouts use the same parameter state and automation targets.
    let link_cx = cx.link_cx();
    let mut rate_hz = f64::from(lfo.rate_hz);
    let mut v = ScalarValue::new(id("freq"), &mut rate_hz, 0.05..=20.0)
        .label("Rate")
        .default(2.0)
        .taper(Taper::Log)
        .unit(" Hz")
        .widest_text("20.00 Hz");
    let rate = ui::param(ui, t, ParamKind::Box, &mut v, None);
    drop(v);
    let rate_target = if at == 0 {
        "LFO Rate".to_owned()
    } else {
        format!("LFO {} Rate", at + 1)
    };
    let rate_el = mod_link::target(
        ui,
        t,
        link_cx,
        &mut state.mod_link,
        (&id("freq-tgt"), &rate_target),
        rate.el,
        out,
    );

    let mut fade_ms = f64::from(lfo.fade_ms);
    let mut v = time(id("fade"), &mut fade_ms, 5000.0, 0.0).label("Fade");
    let fade = ui::param(ui, t, ParamKind::Box, &mut v, None);
    drop(v);

    let mut turn = f64::from(lfo.phase);
    let mut v = ScalarValue::new(id("phase"), &mut turn, 0.0..=1.0)
        .label("Phase")
        .default(0.0)
        .format(|v| format!("{:.0}\u{b0}", v.rem_euclid(1.0) * 360.0))
        .parse(|s| typed(s, 360.0))
        .widest_text("360\u{b0}");
    let phase = ui::param(ui, t, ParamKind::Box, &mut v, None);
    drop(v);

    let mut picked_curve_preset = false;
    if picker_changed && let Some(preset) = LFO_CURVE_PRESETS.get(shape) {
        let knots = preset.knots();
        entry.model = editor_knots_to_model(&knots);
        entry.surface.state.selected.clear();
        picked_curve_preset = true;
        for &group in cx.targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetGroupLfoCurve {
                    group,
                    lfo: lfo.index,
                    knots: knots.clone(),
                },
            );
        }
    }

    let picked_random = match shape.checked_sub(random_idx) {
        Some(0) if picker_changed => Some(RANDOM),
        Some(1) if picker_changed => Some(SMOOTH_RANDOM),
        _ => None,
    };
    if picked_random.is_some() || mode_changed || rate.changed || phase.changed || fade.changed {
        let wave = picked_random.unwrap_or(lfo.wave);
        for &group in cx.targets {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 34, group, lfo.index),
                EditOp::SetGroupLfo {
                    group,
                    lfo: lfo.index,
                    wave,
                    rate_hz: rate_hz as f32,
                    fade_ms: fade_ms as f32,
                    phase: turn as f32,
                    free_clock: mode == 0,
                },
            );
        }
    }

    let screen = if non_curve && !picked_curve_preset && !curve_edited {
        if matches!(lfo.wave, 6 | 7) {
            let msg = format!("{shown}: pick a preset to draw a custom MSEG shape");
            col![fact(t, &msg)].center()
        } else {
            let sample = random_points(lfo.wave, PLOT_STEPS);
            let quarters = vec![0.25, 0.5, 0.75];
            plot(t, ink)
                .curve(sample)
                .grid(quarters.clone(), quarters)
                .zero(0.5)
                .el()
                .tip("Random: never the same twice. Pick a preset to draw a shape")
        }
    } else {
        let native = lfo.curve.is_empty()
            && !picked_curve_preset
            && !curve_edited
            && shape == usize::from(lfo.wave);
        lfo_canvas(
            t,
            &curve_id,
            &name,
            ink,
            entry,
            lfo.phase,
            native.then_some(lfo.wave),
        )
    };

    let note = "Tempo-synced (editing Rate switches to Hz)";
    let rate_el = rate_el.when(lfo.synced && cx.compact, |el| el.tip(note));
    let mut fields = vec![rate_el, fade.el, phase.el, mode_el];
    if lfo.synced && !cx.compact {
        fields.push(row![fact(t, note)].align(Align::Center).h(CONTROL));
    }

    let drag_id = if cx.compact {
        id("drag")
    } else {
        handle_id(part, &name)
    };
    head_end.insert(
        1,
        mod_link::source(ui, t, cx.link_cx(), (&drag_id, &name), SourceFace::Numbered),
    );
    let title = if cx.compact {
        name
    } else {
        format!("{name} — {shown}")
    };
    cx.curve_editor(
        t,
        &title,
        ui::across(t, head_end),
        screen,
        CONTROL * 5.0,
        fields,
    )
}

fn lfo_canvas(
    t: &Tokens,
    id: &str,
    name: &str,
    ink: Color,
    curve: &LfoCurveState,
    phase: f32,
    native: Option<u8>,
) -> El {
    let hand = &curve.surface.state;
    let cursor = if hand.is_dragging() {
        Cursor::Grabbing
    } else if hand.hot_knot.is_some() || hand.hot_segment.is_some() {
        Cursor::Pointer
    } else {
        Cursor::Crosshair
    };
    let quarters = vec![0.25, 0.5, 0.75];
    let points = if let Some(cycle) = native.and_then(super::modulation::lfo_cycle) {
        (0..=PLOT_STEPS)
            .map(|i| {
                let x = i as f32 / PLOT_STEPS as f32;
                (
                    f64::from(x),
                    f64::from(0.5 - cycle(x.min(1.0 - f32::EPSILON)) * 0.5),
                )
            })
            .collect()
    } else {
        model_points(&curve.model, PLOT_STEPS)
    };
    let line = plot(t, ink)
        .curve(points)
        .grid(quarters.clone(), quarters)
        .zero(0.5)
        .el()
        .id(id)
        .cursor(cursor)
        .tip(
            "Drag knots or segments; double-click to add/delete; right-click segment to cycle mode",
        )
        .control(A11y::new(format!("{name} MSEG curve"), "slider"));
    let mut layers = vec![line];
    let start = phase.rem_euclid(1.0);
    if start > 1e-3 {
        let guide = guide_line(
            Arc::from([(start, 0.0), (start, 1.0)]),
            t.tone(Tone::Dim),
            t.stroke.hairline,
            true,
        );
        layers.push(guide.pass_through());
    }
    let lit = hand.selected.first().copied().or(hand.hot_knot);
    layers.push(model_nodes(t, &curve.model, lit));
    stack(layers)
}

// --- Envelope Precision Editor (Interactive AHDSR CurveSurface + Single Breathable Row) ---

fn env_to_curve(env: &EditorEnvelope) -> CurveModel {
    let total = (env.attack_ms + env.hold_ms + env.decay_ms + env.release_ms).max(10.0);
    let held = (total * 0.25).max(10.0);
    let span = total + held;
    let a = (env.attack_ms / span).clamp(0.01, 0.35);
    let h = (a + env.hold_ms / span).clamp(a + 0.01, 0.55);
    let d = (h + env.decay_ms / span).clamp(h + 0.01, 0.80);
    let s = env.sustain.clamp(0.0, 1.0);
    let r = (d + held / span).clamp(d + 0.05, 0.92);
    CurveModel::new(
        vec![
            Knot::new(0.0, 0.0, SegmentMode::Smooth),
            Knot::new(a, 1.0, SegmentMode::Linear),
            Knot::new(h, 1.0, SegmentMode::Smooth),
            Knot::new(d, s, SegmentMode::Linear),
            Knot::new(r, s, SegmentMode::Smooth),
            Knot::new(1.0, 0.0, SegmentMode::Linear),
        ],
        CurveConstraints::envelope(),
    )
}

fn curve_to_env(model: &CurveModel, base: &EditorEnvelope) -> EditorEnvelope {
    let [_, k1, k2, k3, k4, ..] = model.knots() else {
        return *base;
    };
    let total = (base.attack_ms + base.hold_ms + base.decay_ms + base.release_ms).max(400.0);
    let span = total * 1.25;
    let a = (k1.x * span).clamp(0.0, 5000.0);
    let h = ((k2.x - k1.x).max(0.0) * span).clamp(0.0, 5000.0);
    let d = ((k3.x - k2.x).max(0.0) * span).clamp(0.0, 8000.0);
    let s = k3.y.clamp(0.0, 1.0);
    let r = ((1.0 - k4.x).max(0.0) * span).clamp(0.0, 8000.0);
    EditorEnvelope {
        attack_ms: a,
        hold_ms: h,
        decay_ms: d,
        sustain: s,
        release_ms: r,
    }
}

/// Unified interactive AHDSR precision editor shared between the group Amp Envelope (`mod_idx = None`)
/// and extra modulation envelopes (`mod_idx = Some(idx)`).
#[allow(clippy::too_many_arguments)]
fn ahdsr_editor(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    env: &EditorEnvelope,
    mod_idx: Option<usize>,
    title: &str,
    head_end: El,
    ink: Color,
    surface: &mut CurveSurface,
    model: &mut CurveModel,
    model_hash: &mut u64,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let id_prefix = match mod_idx {
        None => format!("ed-{part}-mod-env"),
        Some(idx) => format!("ed-{part}-mod-modenv-{idx}"),
    };
    let env_hash = hash_val(&(
        cx.grp,
        mod_idx,
        env.attack_ms.to_bits(),
        env.hold_ms.to_bits(),
        env.decay_ms.to_bits(),
        env.sustain.to_bits(),
        env.release_ms.to_bits(),
    ));
    if *model_hash != env_hash && !surface.state.is_dragging() {
        *model = env_to_curve(env);
        *model_hash = env_hash;
    }

    let curve_id = format!("{id_prefix}-curve");
    let place = pointer_in(ui, &curve_id);
    let curve_edit = surface.points(
        ui,
        &curve_id,
        model,
        place,
        morf_kit_curve::PointSpec {
            mode: SegmentMode::Smooth,
            step: [0.02, 0.02],
            next_mode: None,
        },
    );

    let mut next = if curve_edit.changed {
        curve_to_env(model, env)
    } else {
        *env
    };
    let mut changed = curve_edit.changed;

    let link_cx = cx.link_cx();
    let is_amp = mod_idx.is_none();
    let mut cells_out = Vec::with_capacity(5);
    for (key, name, mod_tgt, kind, value, max, default) in [
        (
            "a",
            "Attack",
            is_amp.then_some("Attack Time"),
            ParamKind::Box,
            &mut next.attack_ms,
            5000.0,
            if is_amp { 0.0 } else { 10.0 },
        ),
        (
            "h",
            "Hold",
            None,
            ParamKind::Box,
            &mut next.hold_ms,
            5000.0,
            0.0,
        ),
        (
            "d",
            "Decay",
            is_amp.then_some("Decay Time"),
            ParamKind::Box,
            &mut next.decay_ms,
            8000.0,
            if is_amp { 250.0 } else { 300.0 },
        ),
        (
            "s",
            "Sustain",
            None,
            ParamKind::Level,
            &mut next.sustain,
            1.0,
            if is_amp { 1.0 } else { 0.0 },
        ),
        (
            "r",
            "Release",
            is_amp.then_some("Release Time"),
            ParamKind::Box,
            &mut next.release_ms,
            8000.0,
            if is_amp { 150.0 } else { 200.0 },
        ),
    ] {
        let id = format!("{id_prefix}-{key}");
        let mut now = f64::from(*value);
        let v = if key == "s" {
            ScalarValue::new(&id, &mut now, 0.0..=max)
                .default(default)
                .format(|v| format!("{:.0}%", v * 100.0))
                .parse(|s| typed(s, 100.0))
                .widest_text("100%")
        } else {
            time(id.clone(), &mut now, max, default)
        };
        let mut v = v.label(name).description(name);
        let cell = ui::param(ui, t, kind, &mut v, None);
        drop(v);
        if cell.changed {
            *value = now as f32;
            changed = true;
        }
        let el = if let Some(tgt) = mod_tgt {
            let tgt_id = format!("{id}-tgt");
            mod_link::target(
                ui,
                t,
                link_cx,
                &mut state.mod_link,
                (&tgt_id, tgt),
                cell.el,
                out,
            )
        } else {
            cell.el
        };
        cells_out.push(el);
    }

    if changed {
        for &group in cx.targets {
            match mod_idx {
                None => emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 4, group, 0),
                    EditOp::SetGroupEnvelope {
                        group,
                        attack_ms: next.attack_ms,
                        hold_ms: next.hold_ms,
                        decay_ms: next.decay_ms,
                        sustain: next.sustain,
                        release_ms: next.release_ms,
                    },
                ),
                Some(idx) => emit_edit(
                    out,
                    part,
                    drag_tx_id(part, 36, group, idx),
                    EditOp::SetModEnvelope {
                        group,
                        envelope: idx,
                        attack_ms: next.attack_ms,
                        hold_ms: next.hold_ms,
                        decay_ms: next.decay_ms,
                        sustain: next.sustain,
                        release_ms: next.release_ms,
                    },
                ),
            }
        }
    }

    let quarters = vec![0.25, 0.5, 0.75];
    let plot_el = plot(t, ink)
        .curve(model_points(model, PLOT_STEPS))
        .grid(quarters.clone(), quarters)
        .zero(0.96)
        .el()
        .id(&curve_id)
        .cursor(Cursor::Crosshair)
        .tip("Drag envelope knots to sculpt Attack, Hold, Decay, Sustain and Release")
        .control(A11y::new(format!("{title} AHDSR curve"), "slider"));
    let lit = surface
        .state
        .selected
        .first()
        .copied()
        .or(surface.state.hot_knot);
    let canvas = stack![plot_el, model_nodes(t, model, lit)];
    cx.curve_editor(t, title, head_end, canvas, CONTROL * 4.25, cells_out)
}

fn env_editor(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    env: &EditorEnvelope,
    state: &mut WorkbenchUiState,
    local: &mut ModDockLocal,
    out: &mut Vec<Action>,
) -> El {
    let drag_id = if cx.compact {
        format!("ed-{}-sf-modsrc-{}-0", cx.part, cx.grp)
    } else {
        handle_id(cx.part, MOD_SOURCES[2])
    };
    let end = mod_link::source(
        ui,
        t,
        cx.link_cx(),
        (&drag_id, MOD_SOURCES[2]),
        SourceFace::Plus,
    );
    ahdsr_editor(
        ui,
        t,
        cx,
        env,
        None,
        "Amp Envelope",
        end,
        source_color(t, MOD_SOURCES[2]),
        &mut local.env_surface,
        &mut local.env_model,
        &mut local.env_hash,
        state,
        out,
    )
}

fn mod_env_editor(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    mod_env: &EditorModEnvelope,
    state: &mut WorkbenchUiState,
    local: &mut ModDockLocal,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let idx = mod_env.index;
    let env = &mod_env.envelope;
    let title = format!("Envelope {}", idx + 1);
    let ink = source_color(t, &title);

    let del = ui::press(
        ui,
        t,
        format!("ed-{part}-mod-modenv-{idx}-del"),
        Some(Icon::Close),
        "Remove Envelope",
        PressTone::Danger,
    );
    if del.changed {
        for &group in cx.targets {
            emit_edit(
                out,
                part,
                0,
                EditOp::RemoveModEnvelope {
                    group,
                    envelope: idx,
                },
            );
        }
        if idx >= 2 {
            state.selected_mod = ModSelection::Source(format!("Envelope {idx}"));
        } else {
            state.selected_mod = ModSelection::Source(MOD_SOURCES[2].to_owned());
        }
    }
    let kind_text = if mod_env.kind_label.is_empty() {
        "AHDSR"
    } else {
        mod_env.kind_label.as_str()
    };
    let drag_id = if cx.compact {
        format!("ed-{part}-sf-env-{}-{idx}-drag", cx.grp)
    } else {
        handle_id(part, &title)
    };
    let kind =
        mod_link::source(ui, t, cx.link_cx(), (&drag_id, &title), SourceFace::Plus).tip(kind_text);
    let head_end = strip_nowrap(t, [kind, del.el]).align(Align::Center);

    if !mod_env.editable_ahdsr {
        let quarters = vec![0.25, 0.5, 0.75];
        let plot_el = plot(t, ink)
            .curve(env_outline(env))
            .grid(quarters.clone(), quarters)
            .zero(0.96)
            .el()
            .id(format!("ed-{part}-mod-modenv-{idx}-curve"));
        let well = cx.well(t, plot_el);
        let note = ui::fields(
            t,
            CONTROL * 8.0,
            vec![fact(
                t,
                &format!(
                    "{kind_text} envelope is read-only — only 4-stage AHDSR envelopes are editable here"
                ),
            )],
        );
        return filled_section(t, &title, head_end, ui::down(t, [well, note.shrink(0)]));
    }

    ahdsr_editor(
        ui,
        t,
        cx,
        env,
        Some(idx),
        &title,
        head_end,
        ink,
        &mut local.mod_env_surface,
        &mut local.mod_env_model,
        &mut local.mod_env_hash,
        state,
        out,
    )
}

// --- Played Source & Macro Precision Editors ---

fn played_editor(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    source: &str,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let ink = source_color(t, source);
    let count = cx
        .routes
        .iter()
        .filter(|r| r.source.eq_ignore_ascii_case(source))
        .count();

    if is_expression(source) {
        if !state.mod_shaper_init && !state.mod_shaper_surface.state.is_dragging() {
            state.mod_shaper_model = mpe_to_curve(cx.snap.mpe_curve);
            state.mod_shaper_init = true;
        }
        let curve_id = format!("ed-{part}-mod-shaper-curve");
        let place = pointer_in(ui, &curve_id);
        let edited = state.mod_shaper_surface.points(
            ui,
            &curve_id,
            &mut state.mod_shaper_model,
            place,
            morf_kit_curve::PointSpec {
                mode: SegmentMode::Smooth,
                step: [0.02, 0.02],
                next_mode: None,
            },
        );
        if edited.changed {
            let points = sample_mpe_5(&state.mod_shaper_model);
            emit_edit(
                out,
                part,
                drag_tx_id(part, 32, 0, 0),
                EditOp::SetMpeCurve { points },
            );
        }
        let now = sample_mpe_5(&state.mod_shaper_model);
        let presets: Vec<El> = SHAPER_PRESETS
            .into_iter()
            .map(|(key, name, points)| {
                let mut lit = now.iter().zip(points).all(|(a, b)| (a - b).abs() < 5e-3);
                let id = format!("ed-{part}-mod-curve-{key}");
                let cell = ui::switch(ui, t, id, SwitchKind::Plain, name, &mut lit, true);
                if cell.changed {
                    state.mod_shaper_model = mpe_to_curve(points);
                    emit_edit(out, part, 0, EditOp::SetMpeCurve { points });
                }
                cell.el
            })
            .collect();

        let quarters = vec![0.25, 0.5, 0.75];
        let line = plot(t, ink)
            .curve(model_points(&state.mod_shaper_model, RESPONSE_STEPS))
            .grid(quarters.clone(), quarters)
            .zero(1.0)
            .el()
            .id(&curve_id)
            .cursor(Cursor::Crosshair)
            .control(A11y::new("Modulation transfer shaper curve", "slider"));
        let lit = state.mod_shaper_surface.state.selected.first().copied();
        let canvas = stack![line, model_nodes(t, &state.mod_shaper_model, lit)];
        let well = cx.well(t, canvas);

        if cx.compact {
            return filled_section(
                t,
                source,
                row([]),
                ui::down(t, [well, ui::across(t, presets).shrink(0)]),
            );
        }
        let info = ui::fields(
            t,
            CONTROL * 6.0,
            vec![
                fact(t, &format!("Expression response curve ({count} routes)")),
                fact(t, "Drag knots to shape Aftertouch and MPE Slide response"),
            ],
        )
        .shrink(0);
        return filled_section(t, source, ui::across(t, presets), ui::down(t, [well, info]));
    }

    let (pts, zero, desc, kind_tag) = if !mod_link::is_routable_source(source) {
        (
            vec![(0.0, 1.0), (1.0, 0.0)],
            1.0,
            "Engine/script-controlled source — cannot be patched manually",
            "Read-only source",
        )
    } else if source.eq_ignore_ascii_case("Random") {
        let pts = (0..=RESPONSE_STEPS)
            .map(|i| {
                let x = i as f32 / RESPONSE_STEPS as f32;
                let y = random_sample(RANDOM, x).mul_add(-0.44, 0.5);
                (f64::from(x), f64::from(y))
            })
            .collect();
        (
            pts,
            0.5,
            "Per-note random value sampled at note-on",
            "Played source",
        )
    } else if source.eq_ignore_ascii_case("Pitch Bend") {
        (
            vec![(0.0, 1.0), (0.5, 0.5), (1.0, 0.0)],
            0.5,
            "Bipolar performance pitch wheel (-100% to +100%)",
            "Played source",
        )
    } else {
        (
            vec![(0.0, 1.0), (1.0, 0.0)],
            1.0,
            "Linear played source response (0% to 100%)",
            "Played source",
        )
    };
    let quarters = vec![0.25, 0.5, 0.75];
    let plot_el = plot(t, ink)
        .curve(pts)
        .grid(quarters.clone(), quarters)
        .zero(zero)
        .el();
    let well = cx.well(t, plot_el);
    if cx.compact {
        return filled_section(t, source, row([]), well.tip(desc));
    }
    let info = ui::fields(
        t,
        CONTROL * 6.0,
        vec![
            fact(t, desc),
            fact(
                t,
                &if count == 1 {
                    "1 active route in this group".to_owned()
                } else {
                    format!("{count} active routes in this group")
                },
            ),
        ],
    )
    .shrink(0);
    filled_section(t, source, fact(t, kind_tag), ui::down(t, [well, info]))
}

#[allow(clippy::too_many_arguments)]
fn macro_editor(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    m: &EditorMacro,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let macro_index = m.index;
    let title = if m.name.trim().is_empty() {
        format!("Macro {}", macro_index + 1)
    } else {
        format!("Macro {}: {}", macro_index + 1, m.name)
    };
    let live_val = state
        .macro_live_vals
        .get(&macro_index)
        .copied()
        .unwrap_or(m.value);
    let mut v_num = f64::from(live_val);
    let id = format!("ed-{}-mod-macro-val-{macro_index}", cx.part);
    let mut sv = ScalarValue::new(id, &mut v_num, 0.0..=1.0)
        .label("Value")
        .default(f64::from(m.default_value))
        .format(|v| format!("{:.0}%", v * 100.0))
        .parse(|s| typed(s, 100.0))
        .widest_text("100%");
    let slider = ui::param(ui, t, ParamKind::Bar, &mut sv, None);
    drop(sv);
    if slider.changed {
        let next = v_num as f32;
        state.macro_live_vals.insert(macro_index, next);
        emit_edit(
            out,
            cx.part,
            drag_tx_id(cx.part, 40, macro_index, 0),
            EditOp::SetMacroValue {
                macro_index,
                value: next,
            },
        );
    }

    let quarters = vec![0.25, 0.5, 0.75];
    let plot_el = plot(t, t.tone(Tone::Ink))
        .curve(vec![(0.0, 1.0), (1.0, 0.0)])
        .grid(quarters.clone(), quarters)
        .zero(1.0)
        .el();
    let marker = guide_line(
        Arc::from([
            (live_val.clamp(0.0, 1.0), 0.0),
            (live_val.clamp(0.0, 1.0), 1.0),
        ]),
        t.tone(Tone::Ink),
        t.stroke.regular,
        false,
    )
    .pass_through();
    let well = if cx.compact {
        cx.well(t, stack![plot_el, marker])
    } else {
        ui::region(
            t,
            Plane::Well,
            col![stack![plot_el, marker].grow(1.0).min_h(0)]
                .align(Align::Stretch)
                .pad(TIGHT)
                .grow(1.0)
                .min_h(0),
        )
        .h(CONTROL * 2.0)
        .shrink(0)
    }
    .id(format!("ed-{}-mod-macro-curve-{macro_index}", cx.part));

    let bound_text = match m.bindings.len() {
        0 => "No bindings yet — pick a target below".to_owned(),
        1 => "1 binding linked".to_owned(),
        n => format!("{n} bindings linked"),
    };
    let del = ui::press(
        ui,
        t,
        format!("ed-{}-mod-macro-del-{macro_index}", cx.part),
        Some(Icon::Close),
        "Remove Macro",
        PressTone::Danger,
    );
    if del.changed {
        emit_edit(out, cx.part, 0, EditOp::RemoveMacro { macro_index });
        if macro_index > 0 {
            state.macro_selected = macro_index - 1;
            state.selected_mod = ModSelection::Source(format!("Macro {macro_index}"));
        } else {
            state.macro_selected = 0;
            state.selected_mod = ModSelection::None;
        }
    }
    let head_end = strip_nowrap(t, [fact(t, "Macro"), del.el]).align(Align::Center);
    if cx.compact {
        return filled_section(
            t,
            &title,
            head_end,
            ui::down(t, [well, slider.el.shrink(0)]),
        );
    }
    let params_row = ui::fields(t, CONTROL * 6.0, vec![slider.el, fact(t, &bound_text)]).shrink(0);
    let binding_panel =
        macros_ui::macro_binding_editor(ui, t, cx.part, Some(cx.grp), m, state, out)
            .flex(1.0)
            .min_h(0)
            .scroll_y();
    filled_section(
        t,
        &title,
        head_end,
        ui::down(t, [well, params_row, binding_panel]),
    )
}
