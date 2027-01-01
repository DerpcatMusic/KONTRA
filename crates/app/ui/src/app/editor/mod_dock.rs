//! Numbered source banks share one full-size modulator editor. Each number
//! selects a source and its adjacent handle starts a route.

use std::sync::Arc;

use kontra_design::icons::{Icon, glyph};
use kontra_design::ui::{self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, MICRO, SPACE, TIGHT, a11y_button};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEnvelope, EditorLfo, EditorMacro, EditorModEnvelope, EditorModRoute,
    EditorSelection, EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::container::{cells, strip_nowrap};
use morf_kit::{ScalarValue, Taper, Tokens, Tone, activated};
use morf_kit_curve::{CurveConstraints, CurveModel, CurveState, CurveSurface, Knot, SegmentMode};
use morf_kit_data::{ResponsePlotCanvas, guide_line};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, separator};

use super::super::Action;
use super::macros_ui;
use super::mod_link::{self, LinkCx, MAX_MOD_ENVELOPES, MAX_MOD_LFOS, SourceFace};
use super::modulation::{
    CURVE_WASH, LFO_CURVE_PRESETS, LFO_MODE_LABELS, MOD_SOURCES, PLOT_STEPS, RANDOM,
    RESPONSE_STEPS, SHAPER_PRESETS, SMOOTH_RANDOM, choice, editor_knots_to_model, env_outline,
    handle_id, hash_lfo_curve, is_expression, is_shapeless, lfo_fallback_knots, lfo_index,
    match_lfo_preset, model_nodes, model_points, model_to_editor_knots, mpe_to_curve,
    next_lfo_segment_mode, played_sources, plot, pointer_in, random_sample, sample_mpe_5, time,
    typed,
};
use super::widgets::{
    LfoCurveState, ModSelection, WorkbenchUiState, drag_tx_id, emit_edit, hash_val, resolve_group,
    source_color, target_groups,
};

/// Compact tile dimensions (token-scaled, never raw pixels).
const TILE_W: f32 = CONTROL * 5.0;
const TILE_H: f32 = CONTROL * 2.6;
/// Thumbnail sample count: light enough for 16 live tiles at 60 fps, crisp at 2x DPR.
const THUMB_STEPS: usize = 64;
/// Minimum height of the precision curve canvas in the Selected Modulator Editor.
const EDITOR_CURVE_MIN_H: f32 = CONTROL * 6.0;
/// Maximum height of the precision curve canvas so the routes matrix stays visible above the fold.
const EDITOR_CURVE_MAX_H: f32 = CONTROL * 8.0;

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
                .pad(SPACE),
        )
        .flex(1.0);
        if self.compact {
            well.min_h(CONTROL * 4.0)
        } else {
            well.min_h(EDITOR_CURVE_MIN_H).max_h(EDITOR_CURVE_MAX_H)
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
            let body = ui::rail(t, CONTROL * 4.5, rail, canvas.pad(TIGHT))
                .flex(1.0)
                .min_h(0);
            return ui::down(t, [header, body]).full_h();
        }
        let params = ui::fields(t, min_col, fields);
        ui::section(t, title, end, ui::down(t, [self.well(t, canvas), params]))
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

/// Reusable standalone view of the Modulator Dock + Selected Editor.
#[allow(dead_code)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let Some(grp) = resolve_group(snap, selection, state) else {
        return row![ui::text(
            t,
            "Select a group",
            TextSize::Caption,
            TextTone::Secondary
        )]
        .center()
        .h(CONTROL);
    };
    let targets = target_groups(snap, selection.edit_all_groups, grp);
    let routes: Vec<&EditorModRoute> = snap.mod_routes.iter().filter(|r| r.group == grp).collect();
    let group = snap.groups.iter().find(|g| g.index == grp);
    let env = group.map(|g| g.envelope).unwrap_or_default();
    let cx = DockCtx {
        compact: false,
        part,
        grp,
        targets: &targets,
        routes: &routes,
        lfos: group.map_or(&[], |g| g.lfos.as_slice()),
        mod_envelopes: group.map_or(&[], |g| g.mod_envelopes.as_slice()),
        snap,
    };

    let (dock_el, editor_el, popups) =
        render_dock_and_editor(ui, t, cx, &env, selection, state, out);
    let body = ui::down(t, [dock_el, editor_el]);
    if popups.is_empty() {
        body
    } else {
        let mut layers = vec![body];
        layers.extend(popups);
        stack(layers)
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

/// Renders the two core Vital / Serum 2 / Modulith zones:
///
/// 1. Numbered LFOs, amp envelope, modulation envelopes, played sources and macros,
/// 2. Selected Modulator Editor (ONE spacious `ui::section` on `Plane::Panel`).
///
/// Returns `(dock, editor, popups)` where `popups` holds any hoisted preset menus.
pub(super) fn render_dock_and_editor(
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

    let dock_el = dock_band(ui, t, cx, env, selection, state, out);
    let editor_el = selected_editor(ui, t, cx, env, state, &mut local, &mut popups, out);

    *ui.local::<ModDockLocal>(&local_id) = local;
    (dock_el, editor_el, popups)
}

fn fact(t: &Tokens, s: &str) -> El {
    ui::text(t, s, TextSize::Caption, TextTone::Secondary)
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

/// Compact live thumbnail plot: clean trace + subtle wash on `Plane::Well`, zero grid clutter.
fn thumb_plot(t: &Tokens, ink: Color, curve: Vec<(f64, f64)>, zero: f32) -> El {
    let well = Plane::Well.color(t);
    let wash = ink.with_alpha(CURVE_WASH);
    ResponsePlotCanvas::from_tokens(t)
        .backdrop(well, well)
        .fill(Color::TRANSPARENT, Color::TRANSPARENT)
        .glow(0, 0, 0.0, 0)
        .strokes(
            t.stroke.hairline,
            t.stroke.hairline,
            t.stroke.regular,
            t.stroke.hairline,
        )
        .fill_gradient(wash, wash)
        .plot_ink(ink)
        .curve(curve)
        .zero(zero)
        .el()
}

/// Zone 1: Single grouped horizontal Modulator Navigator (LFOs & Envs | Played | Macros).
#[allow(clippy::too_many_lines)]
fn dock_band(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    env: &EditorEnvelope,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let active = active_source_name(cx, state);
    let link_cx = cx.link_cx();

    // Header row: title + optional Group switcher + live drag hint + [+ LFO], [+ Env], [+ Macro].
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
        vec![ui::text(t, "Modulators", TextSize::Body, TextTone::Primary).shrink(0)];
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

    let header = ui::head(
        t,
        Plane::Panel,
        strip_nowrap(t, head_start),
        strip_nowrap(t, [add_el, add_env_el, add_macro.el]).align(Align::Center),
    );

    let mut nav_items = Vec::with_capacity(5);
    let mut bank =
        |heading: &str, prefix: &str, key: &str, indices: &mut dyn Iterator<Item = usize>| {
            let mut chips = Vec::with_capacity(indices.size_hint().0);
            for at in indices {
                let number = (at + 1).to_string();
                let name = format!("{prefix} {number}");
                let id = format!("ed-{part}-mod-tile-{key}-{at}");
                if activated(ui, &id) {
                    state.selected_mod = ModSelection::Source(name.clone());
                }
                let grip = mod_link::source(
                    ui,
                    t,
                    link_cx,
                    (&handle_id(part, &name), &name),
                    SourceFace::Numbered,
                );
                let selected = active.eq_ignore_ascii_case(&name);
                let ink = source_color(t, &name);
                let label = ui::text(t, number, TextSize::Caption, TextTone::Primary);
                // Separate hit boxes: selecting a number must never arm a drag.
                let select = ui::item(t, &id, selected, selected.then_some(ink), label, row([]))
                    .w(CONTROL * 1.75)
                    .tip(&name)
                    .control(a11y_button(format!("Edit {name}")));
                chips.push(row![select, grip].align(Align::Center).shrink(0));
            }
            chip_group_cluster(t, heading, chips)
        };
    if lfo_count > 0 {
        nav_items.push(bank("LFO", "LFO", "lfo", &mut (0..lfo_count)));
    }
    let mut envs = cx
        .mod_envelopes
        .iter()
        .map(|e| e.index)
        .filter(|&i| i > 0)
        .take(MAX_MOD_ENVELOPES.saturating_sub(1))
        .peekable();
    let envelopes = envs
        .peek()
        .is_some()
        .then(|| bank("Env", "Envelope", "modenv", &mut envs));

    // Amp Envelope tile (always present).
    {
        let name = MOD_SOURCES[2];
        let selected = active.eq_ignore_ascii_case(name);
        let tile_id = format!("ed-{part}-mod-tile-env");
        // When Amp Env is not the open precision editor, the thumbnail holds `ed-{part}-mod-env-curve`
        // on `Plane::Well` so its live preview is always inspectable on the Mod tab.
        let thumb_id = if selected {
            format!("ed-{part}-mod-tile-env-curve")
        } else {
            format!("ed-{part}-mod-env-curve")
        };
        if activated(ui, &tile_id) || activated(ui, &thumb_id) {
            state.selected_mod = ModSelection::Source(name.to_owned());
        }
        let ink = source_color(t, name);
        let preview = thumb_plot(t, ink, env_outline(env), 0.96)
            .id(&thumb_id)
            .cursor(Cursor::Pointer)
            .control(a11y_button("Select Amp Env"));
        let grip = mod_link::source(
            ui,
            t,
            link_cx,
            (&handle_id(part, name), name),
            SourceFace::Plus,
        );
        nav_items.push(mod_tile(t, &tile_id, name, ink, selected, grip, preview));
    }

    nav_items.extend(envelopes);

    // Group 2: Played Sources packed in a compact 2-row cluster aligned to `TILE_H`.
    let played_names = played_sources(cx.routes);
    if !played_names.is_empty() {
        let mut played_chips: Vec<El> = Vec::with_capacity(played_names.len());
        for name in played_names {
            let selected = active.eq_ignore_ascii_case(&name);
            let chip_id = format!("ed-{part}-mod-chip-{name}");
            if activated(ui, &chip_id) {
                state.selected_mod = ModSelection::Source(name.clone());
            }
            let grip = mod_link::source(
                ui,
                t,
                link_cx,
                (&handle_id(part, &name), &name),
                SourceFace::Plus,
            );
            played_chips.push(played_chip(t, &chip_id, &name, selected, grip));
        }
        nav_items.push(chip_group_cluster(t, "Played", played_chips));
    }

    // Group 3: Macros packed in a compact 2-row cluster aligned to `TILE_H`.
    if !cx.snap.macros.is_empty() {
        let mut macro_chips: Vec<El> = Vec::with_capacity(cx.snap.macros.len());
        for m in &cx.snap.macros {
            let label = if m.name.trim().is_empty() {
                format!("Macro {}", m.index + 1)
            } else {
                format!("Macro {}: {}", m.index + 1, m.name)
            };
            let key = format!("Macro {}", m.index + 1);
            let selected = active.eq_ignore_ascii_case(&key);
            let chip_id = format!("ed-{part}-mod-chip-macro-{}", m.index);
            if activated(ui, &chip_id) {
                state.selected_mod = ModSelection::Source(key.clone());
                state.macro_selected = m.index;
            }
            let val_badge = ui::num(t, format!("{:.0}%", m.value * 100.0), "100%");
            macro_chips.push(played_chip(t, &chip_id, &label, selected, val_badge));
        }
        nav_items.push(chip_group_cluster(t, "Macros", macro_chips));
    }

    let nav_strip = ui::region(
        t,
        Plane::Panel,
        cells(t, nav_items)
            .align(Align::Stretch)
            .pad((SPACE, TIGHT))
            .scroll_x()
            .id(format!("ed-{part}-mod-dock-scroll")),
    )
    .shrink(0);

    ui::region(t, Plane::Panel, ui::down(t, [header, nav_strip])).shrink(0)
}

/// Packs compact chips into a two-row cluster matching `TILE_H` height inside the single navigator.
fn chip_group_cluster(t: &Tokens, heading_text: &str, chips: Vec<El>) -> El {
    let mid = if chips.len() <= 4 {
        chips.len()
    } else {
        chips.len().div_ceil(2)
    };
    let mut iter = chips.into_iter();
    let row_a: Vec<El> = iter.by_ref().take(mid).collect();
    let row_b: Vec<El> = iter.collect();
    let mut rows = vec![
        row![fact(t, heading_text)],
        cells(t, row_a).align(Align::Center),
    ];
    if !row_b.is_empty() {
        rows.push(cells(t, row_b).align(Align::Center));
    }
    let body = col(rows).align(Align::Start).shrink(0);
    row![ui::vseam(t), body.pad((SPACE, 0.0))]
        .align(Align::Stretch)
        .shrink(0)
}

/// One compact live-thumbnail tile in the Modulator Dock.
fn mod_tile(
    t: &Tokens,
    select_id: &str,
    name: &str,
    ink: Color,
    selected: bool,
    grip: El,
    preview: El,
) -> El {
    let title = ui::text(t, name, TextSize::Caption, TextTone::Primary);
    let top = ui::item(t, select_id, selected, selected.then_some(ink), title, grip)
        .control(a11y_button(format!("Edit {name}")));
    let well = ui::region(t, Plane::Well, preview.grow(1.0).min_h(0))
        .flex(1.0)
        .min_h(0);
    let tile = ui::down(t, [top, well]).w(TILE_W).h(TILE_H).shrink(0);
    if selected { ui::framed(t, tile) } else { tile }
}

/// One compact chip in the Played Sources / Macros horizontal strip.
fn played_chip(t: &Tokens, select_id: &str, name: &str, selected: bool, end: El) -> El {
    let plane = if selected {
        Plane::Control
    } else {
        Plane::Well
    };
    let label = row![ui::text(t, name, TextSize::Caption, TextTone::Primary)]
        .align(Align::Center)
        .pad((SPACE, 0.0))
        .h(CONTROL)
        .id(select_id)
        .cursor(Cursor::Pointer)
        .control(a11y_button(format!("Inspect {name}")));
    let chip = ui::region(
        t,
        plane,
        row![label, end.shrink(0)].align(Align::Center).h(CONTROL),
    )
    .shrink(0);
    if selected { ui::framed(t, chip) } else { chip }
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
    let points = if let Some(preset) = LFO_CURVE_PRESETS.get(idx) {
        model_points(&editor_knots_to_model(&preset.knots()), THUMB_STEPS)
    } else {
        let wave = *[RANDOM, SMOOTH_RANDOM].get(idx.checked_sub(LFO_CURVE_PRESETS.len())?)?;
        random_points(wave, THUMB_STEPS)
    };
    Some(thumb_plot(t, source_color(t, "LFO"), points, 0.5).size(CONTROL * 1.4, CONTROL * 0.55))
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
    let (menu, picked) = action_menu_at(
        ui,
        &ui::menu(t),
        id,
        MenuPlace::default().columns(2),
        &mut open,
        rows,
    );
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

    let title = if cx.compact {
        head_end.insert(
            1,
            mod_link::source(
                ui,
                t,
                cx.link_cx(),
                (&id("drag"), &name),
                SourceFace::Numbered,
            ),
        );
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

fn env_editor(
    ui: &mut Ui,
    t: &Tokens,
    cx: DockCtx<'_>,
    env: &EditorEnvelope,
    state: &mut WorkbenchUiState,
    local: &mut ModDockLocal,
    out: &mut Vec<Action>,
) -> El {
    let part = cx.part;
    let env_hash = hash_val(&(
        cx.grp,
        env.attack_ms.to_bits(),
        env.hold_ms.to_bits(),
        env.decay_ms.to_bits(),
        env.sustain.to_bits(),
        env.release_ms.to_bits(),
    ));
    if local.env_hash != env_hash && !local.env_surface.state.is_dragging() {
        local.env_model = env_to_curve(env);
        local.env_hash = env_hash;
    }

    let curve_id = format!("ed-{part}-mod-env-curve");
    let place = pointer_in(ui, &curve_id);
    let curve_edit = local.env_surface.points(
        ui,
        &curve_id,
        &mut local.env_model,
        place,
        morf_kit_curve::PointSpec {
            mode: SegmentMode::Smooth,
            step: [0.02, 0.02],
            next_mode: None,
        },
    );

    let mut next = if curve_edit.changed {
        curve_to_env(&local.env_model, env)
    } else {
        *env
    };
    let mut changed = curve_edit.changed;

    let link_cx = cx.link_cx();
    let mut cells_out = Vec::with_capacity(5);
    for (key, name, mod_tgt, kind, value, max, default) in [
        (
            "a",
            "Attack",
            Some("Attack Time"),
            ParamKind::Box,
            &mut next.attack_ms,
            5000.0,
            0.0,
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
            Some("Decay Time"),
            ParamKind::Box,
            &mut next.decay_ms,
            8000.0,
            250.0,
        ),
        (
            "s",
            "Sustain",
            None,
            ParamKind::Level,
            &mut next.sustain,
            1.0,
            1.0,
        ),
        (
            "r",
            "Release",
            Some("Release Time"),
            ParamKind::Box,
            &mut next.release_ms,
            8000.0,
            150.0,
        ),
    ] {
        let id = format!("ed-{part}-mod-env-{key}");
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
            emit_edit(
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
            );
        }
    }

    let ink = source_color(t, MOD_SOURCES[2]);
    let quarters = vec![0.25, 0.5, 0.75];
    let plot_el = plot(t, ink)
        .curve(model_points(&local.env_model, PLOT_STEPS))
        .grid(quarters.clone(), quarters)
        .zero(0.96)
        .el()
        .id(&curve_id)
        .cursor(Cursor::Crosshair)
        .tip("Drag envelope knots to sculpt Attack, Hold, Decay, Sustain and Release")
        .control(A11y::new("Amp Envelope AHDSR curve", "slider"));
    let lit = local
        .env_surface
        .state
        .selected
        .first()
        .copied()
        .or(local.env_surface.state.hot_knot);
    let canvas = stack![plot_el, model_nodes(t, &local.env_model, lit)];
    let end = if cx.compact {
        let id = format!("ed-{part}-sf-modsrc-{}-0", cx.grp);
        mod_link::source(ui, t, link_cx, (&id, MOD_SOURCES[2]), SourceFace::Plus)
    } else {
        fact(t, "AHDSR")
    };
    cx.curve_editor(t, "Amp Envelope", end, canvas, CONTROL * 4.25, cells_out)
}

#[allow(clippy::too_many_lines)]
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
    let kind = if cx.compact {
        let id = format!("ed-{part}-sf-env-{}-{idx}-drag", cx.grp);
        mod_link::source(ui, t, cx.link_cx(), (&id, &title), SourceFace::Plus).tip(kind_text)
    } else {
        fact(t, kind_text)
    };
    let head_end = strip_nowrap(t, [kind, del.el]).align(Align::Center);
    let curve_id = format!("ed-{part}-mod-modenv-{idx}-curve");

    if !mod_env.editable_ahdsr {
        let quarters = vec![0.25, 0.5, 0.75];
        let plot_el = plot(t, ink)
            .curve(env_outline(env))
            .grid(quarters.clone(), quarters)
            .zero(0.96)
            .el()
            .id(&curve_id);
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
        return ui::section(t, &title, head_end, ui::down(t, [well, note]));
    }

    let env_hash = hash_val(&(
        cx.grp,
        idx,
        env.attack_ms.to_bits(),
        env.hold_ms.to_bits(),
        env.decay_ms.to_bits(),
        env.sustain.to_bits(),
        env.release_ms.to_bits(),
    ));
    if local.mod_env_hash != env_hash && !local.mod_env_surface.state.is_dragging() {
        local.mod_env_model = env_to_curve(env);
        local.mod_env_hash = env_hash;
    }

    let place = pointer_in(ui, &curve_id);
    let curve_edit = local.mod_env_surface.points(
        ui,
        &curve_id,
        &mut local.mod_env_model,
        place,
        morf_kit_curve::PointSpec {
            mode: SegmentMode::Smooth,
            step: [0.02, 0.02],
            next_mode: None,
        },
    );

    let mut next = if curve_edit.changed {
        curve_to_env(&local.mod_env_model, env)
    } else {
        *env
    };
    let mut changed = curve_edit.changed;

    let mut cells_out = Vec::with_capacity(5);
    for (key, name, kind, value, max, default) in [
        (
            "a",
            "Attack",
            ParamKind::Box,
            &mut next.attack_ms,
            5000.0,
            10.0,
        ),
        ("h", "Hold", ParamKind::Box, &mut next.hold_ms, 5000.0, 0.0),
        (
            "d",
            "Decay",
            ParamKind::Box,
            &mut next.decay_ms,
            8000.0,
            300.0,
        ),
        (
            "s",
            "Sustain",
            ParamKind::Level,
            &mut next.sustain,
            1.0,
            0.0,
        ),
        (
            "r",
            "Release",
            ParamKind::Box,
            &mut next.release_ms,
            8000.0,
            200.0,
        ),
    ] {
        let id = format!("ed-{part}-mod-modenv-{idx}-{key}");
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
        cells_out.push(cell.el);
    }

    if changed {
        for &group in cx.targets {
            emit_edit(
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
            );
        }
    }

    let quarters = vec![0.25, 0.5, 0.75];
    let plot_el = plot(t, ink)
        .curve(model_points(&local.mod_env_model, PLOT_STEPS))
        .grid(quarters.clone(), quarters)
        .zero(0.96)
        .el()
        .id(&curve_id)
        .cursor(Cursor::Crosshair)
        .tip("Drag envelope knots to sculpt Attack, Hold, Decay, Sustain and Release")
        .control(A11y::new(format!("{title} AHDSR curve"), "slider"));
    let lit = local
        .mod_env_surface
        .state
        .selected
        .first()
        .copied()
        .or(local.mod_env_surface.state.hot_knot);
    let canvas = stack![plot_el, model_nodes(t, &local.mod_env_model, lit)];
    cx.curve_editor(t, &title, head_end, canvas, CONTROL * 4.25, cells_out)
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
            return ui::section(
                t,
                source,
                row([]),
                ui::down(t, [well, ui::across(t, presets)]),
            );
        }
        let info = ui::fields(
            t,
            CONTROL * 6.0,
            vec![
                fact(t, &format!("Expression response curve ({count} routes)")),
                fact(t, "Drag knots to shape Aftertouch and MPE Slide response"),
            ],
        );
        return ui::section(t, source, ui::across(t, presets), ui::down(t, [well, info]));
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
        return ui::section(t, source, row([]), well.tip(desc));
    }
    let info = ui::fields(
        t,
        CONTROL * 6.0,
        vec![
            fact(t, desc),
            fact(t, &format!("{count} active route(s) in this group")),
        ],
    );
    ui::section(t, source, fact(t, kind_tag), ui::down(t, [well, info]))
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
    let well = cx
        .well(t, stack![plot_el, marker])
        .id(format!("ed-{}-mod-macro-curve-{macro_index}", cx.part));

    let bound_text = if m.bindings.is_empty() {
        "No bindings yet — pick a target below".to_owned()
    } else {
        format!("{} binding(s) linked", m.bindings.len())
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
        return ui::section(t, &title, head_end, ui::down(t, [well, slider.el]));
    }
    let params_row = ui::fields(t, CONTROL * 6.0, vec![slider.el, fact(t, &bound_text)]);
    let binding_panel =
        macros_ui::macro_binding_editor(ui, t, cx.part, Some(cx.grp), m, state, out);
    ui::section(
        t,
        &title,
        head_end,
        ui::down(t, [well, params_row, binding_panel]),
    )
}
