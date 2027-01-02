//! The structure tree: one flush `Plane::Sidebar` (`#1c1c1c`) panel of control-high rows
//! (`ui::item`), a hairline between its tiers. The rows are planned as light data; only those in the
//! window become elements, so a big instrument scrolls like a small one.
//!
//! Keyswitches, buses, groups with their zones, scripts and macros, over a `Plane::Well` filter
//! (`ui::entry`) at the foot. Solo always stands left of mute (`S M`). Right-click a bus, group
//! or zone for its framed `Plane::Popup` menu (a zone's holds `Open Sample Location`).

use std::collections::HashMap;

use kontra_design::ui::{self, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, HAIR, Icon, activated, note_name, part_color};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorGroup, EditorPillar, EditorRack, EditorSelection,
    EditorSnapshot, EditorZone,
};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Tokens, Tone, dot, rule};
use morf_kit_overlay::{MenuItem, context_menu, heading, item, separator, submenu};

use super::super::{Action, Part, TreeFolds};
use super::widgets::{
    TreeContextTarget, WorkbenchTab, WorkbenchUiState, bus_color, emit_edit, hash_val,
    resolve_group,
};

#[derive(Debug, Clone)]
enum TreeCtxAction {
    FocusBusFx(usize),
    SetBusOutput(usize, u8),
    ToggleBusMute(usize, bool),
    ToggleBusSolo(usize, bool),
    RemoveBus(usize),
    StartRenameGroup(usize, String),
    AddZoneToGroup(usize),
    ToggleGroupMute(usize, bool),
    ToggleGroupSolo(usize, bool),
    ToggleGroupPurge(usize, bool),
    OpenGroupMapping(usize),
    RemoveGroup(usize),
    EditZone(usize, usize),
    RevealSample(String),
    ToggleZonePurge(usize, usize, bool),
    RemoveZone(usize, usize),
}

struct ArticulationEntry {
    name: String,
    keyswitch: Option<String>,
    part_index: Option<usize>,
    group_index: Option<usize>,
    active: bool,
}

/// Returns `Some(raw)` when `raw` points to a real sample or container file on disk
/// (including `container.nkx::sample.ncw` or `Bank.ufs/Samples/a.wav` virtual paths).
pub(super) fn existing_sample_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .split_once("::")
        .map_or(trimmed, |(container, _)| container);
    let path = std::path::Path::new(base);
    if path.exists() {
        return Some(trimmed.to_owned());
    }
    if base.contains(['/', '\\'])
        && path
            .ancestors()
            .skip(1)
            .any(|a| !a.as_os_str().is_empty() && a.is_file())
    {
        return Some(trimmed.to_owned());
    }
    None
}

/// A tier's name and how many it holds.
fn tier(t: &Tokens, name: &str, count: usize) -> El {
    strip_nowrap(
        t,
        [
            ui::text(t, name, TextSize::Caption, TextTone::Secondary),
            ui::num(t, count.to_string(), "0"),
        ],
    )
}

fn collect_articulations(p: &Part, snap: &EditorSnapshot) -> Vec<ArticulationEntry> {
    if !p.articulations.is_empty() {
        let groups: Vec<(usize, String, String)> = snap
            .groups
            .iter()
            .map(|g| {
                let rule = g.start_rule_summary.to_ascii_lowercase();
                (g.index, g.name.to_ascii_lowercase(), rule)
            })
            .collect();
        return p
            .articulations
            .iter()
            .enumerate()
            .map(|(i, (name, ks))| {
                let lower = name.to_ascii_lowercase();
                let group_index = groups.iter().find_map(|(index, g_name, g_rule)| {
                    (g_rule.contains(&lower)
                        || g_name.contains(&lower)
                        || lower.split_whitespace().next().is_some_and(|w| {
                            w.len() >= 3 && (g_name.contains(w) || g_rule.contains(w))
                        }))
                    .then_some(*index)
                });
                ArticulationEntry {
                    name: name.clone(),
                    keyswitch: ks.map(note_name),
                    part_index: Some(i),
                    group_index,
                    active: i == p.articulation,
                }
            })
            .collect();
    }

    // Fallback: extract keyswitch articulations from group start rules (e.g. "KS C1 (Sustained)")
    let mut derived = Vec::new();
    for g in &snap.groups {
        let rule_str = g.start_rule_summary.trim();
        if let Some(rest) = rule_str
            .strip_prefix("KS ")
            .or_else(|| rule_str.strip_prefix("ks "))
        {
            let (ks_note, art_name) = match rest.split_once('(') {
                Some((note, tail)) => (
                    note.trim().to_owned(),
                    tail.trim_end_matches(')').trim().to_owned(),
                ),
                None => (rest.trim().to_owned(), g.name.clone()),
            };
            let display_name = if art_name.is_empty() {
                g.name.clone()
            } else {
                art_name
            };
            if !derived
                .iter()
                .any(|e: &ArticulationEntry| e.name.eq_ignore_ascii_case(&display_name))
            {
                derived.push(ArticulationEntry {
                    name: display_name,
                    keyswitch: (!ks_note.is_empty()).then_some(ks_note),
                    part_index: None,
                    group_index: Some(g.index),
                    active: g.fired_last_note || derived.is_empty(),
                });
            }
        }
    }
    derived
}

fn group_matches_art(g: &EditorGroup, art: &ArticulationEntry) -> bool {
    if art.group_index == Some(g.index) {
        return true;
    }
    let needle = art.name.to_ascii_lowercase();
    let g_name = g.name.to_ascii_lowercase();
    let g_rule = g.start_rule_summary.to_ascii_lowercase();
    if g_rule.contains(&needle) || g_name.contains(&needle) {
        return true;
    }
    if let Some(ks) = &art.keyswitch
        && g_rule.contains(&ks.to_ascii_lowercase())
    {
        return true;
    }
    needle
        .split_whitespace()
        .filter(|w| w.len() >= 3)
        .any(|w| g_name.contains(w) || g_rule.contains(w))
}

/// One line of the tree. The whole list is planned as these every frame; only the lines in the window
/// become elements.
#[derive(Clone, Copy)]
enum TreeRow<'a> {
    /// The hairline between two sections.
    Seam,
    Instrument,
    ArticulationHead,
    Articulation(usize),
    BusHead,
    Bus(&'a EditorBus),
    GroupHead,
    Group {
        group: &'a EditorGroup,
        open: bool,
    },
    Zone(&'a EditorZone),
}

impl TreeRow<'_> {
    const fn height(self) -> f32 {
        match self {
            Self::Seam => HAIR,
            _ => CONTROL,
        }
    }
}

/// Rows built past each edge of the window, so that a wheel notch shows no gap.
const OVERSCAN: f32 = CONTROL * 4.0;

/// The rows of `heights` that `from..to` touches, and the room of those above and below them.
fn window(heights: &[f32], from: f32, to: f32) -> (std::ops::Range<usize>, f32, f32) {
    let (mut y, mut above, mut below) = (0.0, 0.0, 0.0);
    let (mut first, mut last) = (heights.len(), heights.len());
    for (i, h) in heights.iter().enumerate() {
        if y + h <= from {
            above += h;
        } else if y < to {
            first = first.min(i);
        } else {
            last = last.min(i);
            below += h;
        }
        y += h;
    }
    (first.min(last)..last, above, below)
}

/// The zones of every group, in one pass, and of these the ones a filter names.
#[derive(Default)]
struct GroupZones<'a> {
    all: Vec<&'a EditorZone>,
    matching: usize,
}

fn zones_by_group<'a>(snap: &'a EditorSnapshot, filter: &str) -> HashMap<usize, GroupZones<'a>> {
    let mut by_group: HashMap<usize, GroupZones<'a>> = HashMap::with_capacity(snap.groups.len());
    for z in &snap.zones {
        let zones = by_group.entry(z.group).or_default();
        zones.all.push(z);
        zones.matching += usize::from(zone_matches(z, filter));
    }
    by_group
}

fn zone_matches(z: &EditorZone, filter: &str) -> bool {
    super::widgets::contains_ascii_ci(&z.sample_name, filter)
}

/// What the plan of the rows depends on and a press in one of them can change.
fn plan_key(selection: &EditorSelection, state: &WorkbenchUiState, folds: TreeFolds) -> u64 {
    let folded: Vec<usize> = {
        let mut all: Vec<usize> = state.tree_collapsed_groups.iter().copied().collect();
        all.sort_unstable();
        all
    };
    let scope_key = match selection.scope {
        EditScope::Part(p) => (0u8, usize::from(p), 0usize),
        EditScope::Group { part, group } => (1, usize::from(part), group),
        EditScope::Zone { part, group, zone } => (2, (usize::from(part) << 16) | group, zone),
        EditScope::Rack { part, rack } => {
            let rack_id = match rack {
                EditorRack::Inserts => 0,
                EditorRack::Sends => 1,
                EditorRack::Main => 2,
                EditorRack::Bus(b) => 3 + b * 2,
                EditorRack::Group(g) => 4 + g * 2,
            };
            (3, usize::from(part), rack_id)
        }
        EditScope::Script { part, slot } => (4, usize::from(part), usize::from(slot)),
        EditScope::Bus { part, bus } => (5, usize::from(part), bus),
        EditScope::GraphNode { part, node } => (6, usize::from(part), usize::from(node)),
    };
    hash_val(&(
        scope_key,
        folded,
        (folds.buses, folds.groups, state.tree_art_filter),
        state.renaming_group,
    ))
}

/// What every row of one tree is built from.
struct TreeCx<'a> {
    t: &'a Tokens,
    snap: &'a EditorSnapshot,
    part: usize,
    part_u8: u8,
}

impl TreeCx<'_> {
    fn memo_id(&self, kind: &str, a: usize, b: usize) -> u64 {
        hash_val(&("ed-tree", self.part, kind, a, b))
    }
}

/// Opens the right-click menu of `target` where the pointer is.
fn open_menu(ui: &Ui, state: &mut WorkbenchUiState, target: TreeContextTarget) {
    state.tree_menu_target = Some(target);
    state.tree_menu_open = true;
    if let Some(pos) = ui.last_pointer() {
        state.tree_menu_pos = Point::new(pos.x, pos.y);
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    p: &Part,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    folds: &mut TreeFolds,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let cx = TreeCx {
        t,
        snap,
        part,
        part_u8: u8::try_from(part).unwrap_or(0),
    };
    let filter = state.tree_filter.trim().to_ascii_lowercase();
    let articulations = collect_articulations(p, snap);

    // A press on a section's head folds it in this frame, so it comes before the plan.
    if activated(ui, fold_id(part, "buses")) {
        folds.buses = !folds.buses;
    }
    if activated(ui, fold_id(part, "groups")) {
        folds.groups = !folds.groups;
    }

    // --- The plan: every line, as light rows ---
    let mut rows = vec![TreeRow::Instrument];
    if !articulations.is_empty() {
        rows.extend([TreeRow::Seam, TreeRow::ArticulationHead]);
        rows.extend((0..articulations.len()).map(TreeRow::Articulation));
    }
    rows.extend([TreeRow::Seam, TreeRow::BusHead]);
    // A filter looks into folded sections too.
    if !folds.buses || !filter.is_empty() {
        let named =
            |b: &&EditorBus| filter.is_empty() || b.name.to_ascii_lowercase().contains(&filter);
        rows.extend(snap.buses.iter().filter(named).map(TreeRow::Bus));
    }
    rows.extend([TreeRow::Seam, TreeRow::GroupHead]);
    if !folds.groups || !filter.is_empty() {
        plan_groups(&mut rows, snap, &articulations, &filter, selection, state);
    }

    // --- The window: only its rows become elements ---
    let scroll_id = format!("ed-{part}-tree-scroll");
    let heights: Vec<f32> = rows.iter().map(|r| r.height()).collect();
    let total: f32 = heights.iter().sum();
    let view_h = ui
        .rect(scroll_id.as_str())
        .map_or(CONTROL * 40.0, |r| r.h.max(CONTROL));
    let top = ui
        .scroll_y(scroll_id.as_str())
        .clamp(0.0, (total - view_h).max(0.0));
    let (shown, above, below) = window(&heights, top - OVERSCAN, top + view_h + OVERSCAN);

    let before = plan_key(selection, state, *folds);
    let mut els = Vec::with_capacity(shown.len() + 2);
    if above > 0.0 {
        els.push(block(HAIR, above).shrink(0));
    }
    for &line in rows.get(shown).unwrap_or_default() {
        els.push(match line {
            TreeRow::Seam => rule(t).shrink(0),
            TreeRow::Instrument => instrument_row(ui, &cx, selection, state),
            TreeRow::ArticulationHead => articulation_head(ui, &cx, articulations.len(), state),
            TreeRow::Articulation(i) => match articulations.get(i) {
                Some(art) => articulation_row(ui, &cx, i, art, selection, state, out),
                None => continue,
            },
            TreeRow::BusHead => bus_head(ui, &cx, *folds, out),
            TreeRow::Bus(b) => bus_row(ui, &cx, b, selection, state, out),
            TreeRow::GroupHead => group_head(ui, &cx, *folds, selection, out),
            TreeRow::Group { group, open } => {
                group_row(ui, &cx, group, open, selection, state, out)
            }
            TreeRow::Zone(z) => zone_row(ui, &cx, z, selection, state, out),
        });
    }
    if below > 0.0 {
        els.push(block(HAIR, below).shrink(0));
    }

    // --- Pinned filter at the foot (`Plane::Well` via `ui::entry`) ---
    let filter_r = ui::entry(
        ui,
        t,
        &format!("ed-{part}-tree-filter"),
        "Filter",
        &mut state.tree_filter,
    );
    let filter_bar = if state.tree_filter.is_empty() {
        filter_r.el
    } else {
        let clr = ui::press(
            ui,
            t,
            format!("ed-{part}-tree-filter-clear"),
            Some(Icon::Close),
            "Clear filter",
            PressTone::Quiet,
        );
        if clr.changed {
            state.tree_filter.clear();
        }
        strip_nowrap(t, [filter_r.el.grow(1.0), clr.el])
    };

    // --- Right-click menu (`Plane::Popup` framed via `ui::frame_menu`) ---
    let menu_items = build_context_menu_items(p, snap, state.tree_menu_target);
    let (menu_el, picked_action) = context_menu(
        ui,
        t,
        format!("ed-{part}-tree-ctx"),
        state.tree_menu_pos,
        &mut state.tree_menu_open,
        menu_items,
    );
    let menu_el = ui::frame_menu(t, menu_el);
    if let Some(action) = picked_action {
        apply_context_action(action, part, cx.part_u8, selection, state, out);
    }

    // A press opened or closed a group after the rows were planned: plan them again.
    if plan_key(selection, state, *folds) != before
        || state.tree_filter.trim().to_ascii_lowercase() != filter
    {
        ui.request_frame();
    }

    let scroll_tree = col(els)
        .align(Align::Stretch)
        .shrink(1.0)
        // Clear of the scroll thumb.
        .pad((0.0, t.space.s, 0.0, 0.0))
        .grow(1.0)
        .min_h(0)
        .scroll_y()
        .id(scroll_id);

    let panel_col = ui::down(t, [scroll_tree, filter_bar.shrink(0)])
        .w(Len::Pct(100.0))
        .min_w(0)
        .h(Len::Pct(100.0));
    stack![ui::region(t, Plane::Sidebar, panel_col), menu_el]
}

/// The groups the filters leave, each with its zones under it while it is open.
fn plan_groups<'a>(
    rows: &mut Vec<TreeRow<'a>>,
    snap: &'a EditorSnapshot,
    articulations: &[ArticulationEntry],
    filter: &str,
    selection: &EditorSelection,
    state: &WorkbenchUiState,
) {
    let zones = zones_by_group(snap, filter);
    let art = state
        .tree_art_filter
        .and_then(|i| articulations.get(i))
        .filter(|art| snap.groups.iter().any(|g| group_matches_art(g, art)));
    let current = resolve_group(snap, selection, state);
    for g in &snap.groups {
        if art.is_some_and(|art| !group_matches_art(g, art)) {
            continue;
        }
        let zones = zones.get(&g.index);
        let named = filter.is_empty()
            || g.name.to_ascii_lowercase().contains(filter)
            || g.start_rule_summary.to_ascii_lowercase().contains(filter);
        if !named && zones.is_none_or(|z| z.matching == 0) {
            continue;
        }
        let open = (current == Some(g.index) || !filter.is_empty())
            && !state.tree_collapsed_groups.contains(&g.index);
        rows.push(TreeRow::Group { group: g, open });
        if let Some(zones) = zones.filter(|_| open) {
            // A group found by its own name shows every zone.
            let shown = |z: &&&EditorZone| named || zone_matches(z, filter);
            rows.extend(zones.all.iter().filter(shown).map(|z| TreeRow::Zone(z)));
        }
    }
}

fn fold_id(part: usize, what: &str) -> String {
    format!("ed-{part}-tree-{what}-head")
}

/// A section's title that folds it, for the start of a head: what stands beside it does not.
fn tier_head(ui: &mut Ui, cx: &TreeCx<'_>, what: &str, open: bool, title: El) -> El {
    let name = if what == "buses" { "Buses" } else { "Groups" };
    ui::fold(ui, cx.t, fold_id(cx.part, what), name, open, title).el
}

fn instrument_row(
    ui: &mut Ui,
    cx: &TreeCx<'_>,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
) -> El {
    let id = format!("ed-{}-tree-inst", cx.part);
    if activated(ui, &id) {
        selection.scope = EditScope::Part(cx.part_u8);
        state.tree_art_filter = None;
        state.explicit_root = true;
        state.clear_zone_selection(None);
    }
    let name = if cx.snap.library_name.is_empty() {
        "Instrument"
    } else {
        cx.snap.library_name.as_str()
    };
    ui::item_focused(
        ui,
        cx.t,
        &id,
        matches!(selection.scope, EditScope::Part(_)),
        None,
        ui::text(cx.t, name, TextSize::Body, TextTone::Primary),
        row([]),
    )
    .control(A11y::new("Select instrument root", "button"))
}

fn articulation_head(
    ui: &mut Ui,
    cx: &TreeCx<'_>,
    count: usize,
    state: &mut WorkbenchUiState,
) -> El {
    let t = cx.t;
    let end = if state.tree_art_filter.is_some() {
        let id = format!("ed-{}-tree-art-clear", cx.part);
        let clear = ui::press(ui, t, id, None, "All", PressTone::Quiet);
        if clear.changed {
            state.tree_art_filter = None;
        }
        clear.el
    } else {
        row([])
    };
    ui::head(t, Plane::Sidebar, tier(t, "Keyswitches", count), end)
}

fn articulation_row(
    ui: &mut Ui,
    cx: &TreeCx<'_>,
    i: usize,
    art: &ArticulationEntry,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let t = cx.t;
    let id = format!("ed-{}-tree-art-{i}", cx.part);
    let filtered = state.tree_art_filter == Some(i);
    if activated(ui, &id) {
        if let Some(at) = art.part_index {
            out.push(Action::Articulation(cx.part, at));
        }
        if filtered {
            state.tree_art_filter = None;
        } else {
            state.tree_art_filter = Some(i);
            if let Some(group) = art.group_index {
                selection.scope = EditScope::Group {
                    part: cx.part_u8,
                    group,
                };
            }
        }
    }
    let active = art.active || filtered;
    let key = hash_val(&(&art.name, &art.keyswitch, active));
    ui.memo(cx.memo_id("art", i, 0), key, |_| {
        let tone = if active {
            TextTone::Primary
        } else {
            TextTone::Secondary
        };
        let end = art
            .keyswitch
            .as_deref()
            .map_or_else(|| row([]), |ks| ui::num(t, ks, "C#-2"));
        let name = ui::text(t, &art.name, TextSize::Body, tone);
        let said = A11y::new(format!("Select articulation {}", art.name), "button");
        ui::item(t, &id, active, Some(part_color(i)), name, end).control(said)
    })
}

fn bus_head(ui: &mut Ui, cx: &TreeCx<'_>, folds: TreeFolds, out: &mut Vec<Action>) -> El {
    let (t, part, count) = (cx.t, cx.part, cx.snap.buses.len());
    let id = format!("ed-{part}-tree-add-bus");
    let add = ui::press(ui, t, id, Some(Icon::Plus), "Add bus", PressTone::Quiet);
    if add.changed {
        let name = format!("Bus {}", count + 1);
        emit_edit(out, part, 0, EditOp::AddBus { name });
    }
    let title = tier_head(ui, cx, "buses", !folds.buses, tier(t, "Buses", count));
    ui::head(t, Plane::Sidebar, title, add.el)
}

/// A bus by name with its `S M`. Its level, pan, output and removal are in Setup's bus rows and in
/// the right-click menu.
fn bus_row(
    ui: &mut Ui,
    cx: &TreeCx<'_>,
    b: &EditorBus,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let (t, part) = (cx.t, cx.part);
    let id = format!("ed-{part}-tree-bus-{}", b.index);
    if activated(ui, &id) {
        selection.scope = EditScope::Bus {
            part: cx.part_u8,
            bus: b.index,
        };
        selection.active_rack = EditorRack::Bus(b.index);
        state.explicit_root = false;
        state.clear_zone_selection(None);
    }
    if ui.clicked_with(&id, Button::Secondary) {
        open_menu(ui, state, TreeContextTarget::Bus(b.index));
    }
    let picked = matches!(selection.scope, EditScope::Bus { bus, .. } if bus == b.index);
    let switches = bus_switches(ui, t, part, &id, b, out);
    let (mark, tone) = if b.muted {
        (t.tone(Tone::Dim), TextTone::Secondary)
    } else {
        (bus_color(b.index), TextTone::Primary)
    };
    let name = ui::text(t, &b.name, TextSize::Body, tone);
    ui::item_focused(ui, t, &id, picked, Some(mark), name, ui::tight(switches))
        .control(A11y::new(format!("Select bus {}", b.name), "button"))
}

/// The `S M` of a bus: solo stands left of mute, always. `id` is the row they stand in.
pub(super) fn bus_switches(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    id: &str,
    b: &EditorBus,
    out: &mut Vec<Action>,
) -> [El; 2] {
    let bus = b.index;
    let (mut solo, mut muted) = (b.solo, b.muted);
    let s = format!("{id}-s");
    let s = ui::switch(ui, t, s, SwitchKind::Solo, "Solo bus", &mut solo, true);
    if s.changed {
        emit_edit(out, part, 0, EditOp::SetBusSolo { bus, solo });
    }
    let m = format!("{id}-m");
    let m = ui::switch(ui, t, m, SwitchKind::Mute, "Mute bus", &mut muted, true);
    if m.changed {
        emit_edit(out, part, 0, EditOp::SetBusMute { bus, muted });
    }
    [s.el, m.el]
}

fn group_head(
    ui: &mut Ui,
    cx: &TreeCx<'_>,
    folds: TreeFolds,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let (t, part, count) = (cx.t, cx.part, cx.snap.groups.len());
    let id = format!("ed-{part}-tree-add-grp");
    let add = ui::press(ui, t, id, Some(Icon::Plus), "Add group", PressTone::Quiet);
    if add.changed {
        let name = format!("Group {}", count + 1);
        emit_edit(out, part, 0, EditOp::AddGroup { name });
    }
    let mut title = vec![tier(t, "Groups", count)];
    if selection.edit_all_groups {
        title.push(dot(t, Tone::Warning));
    }
    let all = ui::switch(
        ui,
        t,
        format!("ed-{part}-edit-all-groups"),
        SwitchKind::Plain,
        "All",
        &mut selection.edit_all_groups,
        true,
    );
    let title = tier_head(ui, cx, "groups", !folds.groups, strip_nowrap(t, title));
    let end = ui::across(t, [all.el.tip("Edits reach every group"), add.el]);
    ui::head(t, Plane::Sidebar, title, end)
}

#[allow(clippy::too_many_lines)]
fn group_row(
    ui: &mut Ui,
    cx: &TreeCx<'_>,
    g: &EditorGroup,
    open: bool,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let (t, part, group) = (cx.t, cx.part, g.index);
    let scope = EditScope::Group {
        part: cx.part_u8,
        group,
    };
    let row_id = format!("ed-{part}-tree-grp-{group}");
    if activated(ui, &row_id) {
        selection.scope = scope;
        selection.active_rack = EditorRack::Group(group);
        state.last_valid_group = Some(group);
        state.explicit_root = false;
        state.clear_zone_selection(Some(group));
        state.last_zone_scope = Some(scope);
    }
    if ui.double_click(&row_id) {
        state.renaming_group = Some(group);
        state.rename_buf = g.name.clone();
    }
    if ui.clicked_with(&row_id, Button::Secondary) {
        open_menu(ui, state, TreeContextTarget::Group(group));
    }
    let picked = matches!(
        selection.scope,
        EditScope::Group { group, .. } | EditScope::Zone { group, .. } if group == g.index
    );

    let arrow = if open { Icon::Down } else { Icon::Right };
    let toggle = format!("Toggle zones for {}", g.name);
    let exp = format!("{row_id}-exp");
    let exp = ui::press(ui, t, exp, Some(arrow), &toggle, PressTone::Quiet);
    if exp.changed {
        if open {
            state.tree_collapsed_groups.insert(group);
        } else {
            state.tree_collapsed_groups.remove(&group);
            selection.scope = scope;
            selection.active_rack = EditorRack::Group(group);
            state.last_valid_group = Some(group);
            state.explicit_root = false;
            state.clear_zone_selection(Some(group));
            state.last_zone_scope = Some(scope);
        }
    }

    // S stands left of M, always.
    let (mut solo, mut muted, mut purged) = (g.solo, g.muted, g.purged);
    let s = format!("{row_id}-s");
    let s = ui::switch(ui, t, s, SwitchKind::Solo, "Solo group", &mut solo, true);
    if s.changed {
        emit_edit(out, part, 0, EditOp::SetGroupSolo { group, solo });
    }
    let m = format!("{row_id}-m");
    let m = ui::switch(ui, t, m, SwitchKind::Mute, "Mute group", &mut muted, true);
    if m.changed {
        emit_edit(out, part, 0, EditOp::SetGroupMute { group, muted });
    }
    let purge = format!("{row_id}-p");
    let purge = ui::switch(ui, t, purge, SwitchKind::Plain, "P", &mut purged, true);
    if purge.changed {
        emit_edit(out, part, 0, EditOp::SetGroupPurged { group, purged });
    }
    let del = format!("{row_id}-del");
    let del = ui::press(
        ui,
        t,
        del,
        Some(Icon::Close),
        "Remove group",
        PressTone::Danger,
    );
    if del.changed {
        emit_edit(out, part, 0, EditOp::RemoveGroup { group });
    }
    let end = ui::tight([s.el, m.el, purge.el.tip("Purge group samples"), del.el]);
    let silent = g.muted || g.purged;
    let mark = if silent {
        t.tone(Tone::Dim)
    } else {
        bus_color(g.bus)
    };

    if state.renaming_group == Some(group) {
        let rename = format!("{row_id}-rename");
        let entry = ui::entry(ui, t, &rename, "Group name", &mut state.rename_buf);
        let ok = format!("{row_id}-rename-ok");
        let ok = ui::press(ui, t, ok, None, "OK", PressTone::Primary);
        if entry.submitted || ok.changed {
            let name = state.rename_buf.trim().to_owned();
            if !name.is_empty() {
                emit_edit(out, part, 0, EditOp::RenameGroup { group, name });
            }
            state.renaming_group = None;
        }
        let lead = strip_nowrap(t, [entry.el.grow(1.0), ok.el]).grow(1.0);
        return ui::item(t, &row_id, true, Some(mark), lead, end);
    }

    let key = hash_val(&(&g.name, g.zone_count, silent));
    let label = ui.memo(cx.memo_id("group", group, 0), key, |_| {
        let tone = if silent {
            TextTone::Secondary
        } else {
            TextTone::Primary
        };
        let name = ui::text(t, &g.name, TextSize::Body, tone).id(format!("{row_id}-name"));
        let zones = ui::num(t, g.zone_count.to_string(), "00");
        // The count leaves before the name gives up a letter.
        let both = strip_nowrap(t, [name.clone(), spacer(), zones]).w(Len::Pct(100.0));
        fits![both, name].flex(1.0).min_w(0)
    });
    let lead = row([ui::tight([exp.el]), label])
        .align(Align::Center)
        .flex(1.0)
        .min_w(0);
    let selected = picked || selection.edit_all_groups;
    ui::item_focused(ui, t, &row_id, selected, Some(mark), lead, end)
        .control(A11y::new(format!("Select group {}", g.name), "button"))
}

fn zone_row(
    ui: &mut Ui,
    cx: &TreeCx<'_>,
    z: &EditorZone,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let t = cx.t;
    let id = format!("ed-{}-tree-zone-{}-{}", cx.part, z.group, z.index);
    if activated(ui, &id) {
        let ordered: Vec<usize> = cx
            .snap
            .zones
            .iter()
            .filter(|item| item.group == z.group)
            .map(|item| item.index)
            .collect();
        state.select_zone_click(ui, cx.part_u8, z.group, z.index, &ordered, selection);
        selection.pillar = EditorPillar::Components;
        state.sub_tab = WorkbenchTab::Map;
        state.last_pillar = EditorPillar::Components;
    }
    if ui.clicked_with(&id, Button::Secondary) {
        let target = TreeContextTarget::Zone {
            group: z.group,
            zone: z.index,
        };
        open_menu(ui, state, target);
    }
    let picked = (state.zone_selection_group == Some(z.group)
        && state.selected_zones.contains(&z.index))
        || matches!(
            selection.scope,
            EditScope::Zone { group, zone, .. } if group == z.group && zone == z.index
        );
    let mut purged = z.purged;
    let purge_r = ui::switch(
        ui,
        t,
        format!("{id}-p"),
        SwitchKind::Plain,
        "P",
        &mut purged,
        true,
    );
    if purge_r.changed {
        emit_edit(
            out,
            cx.part,
            0,
            EditOp::SetZonePurged {
                group: z.group,
                zone: z.index,
                purged,
            },
        );
    }
    let del_r = ui::press(
        ui,
        t,
        format!("{id}-del"),
        Some(Icon::Close),
        "Remove zone",
        PressTone::Danger,
    );
    if del_r.changed {
        emit_edit(
            out,
            cx.part,
            0,
            EditOp::RemoveZone {
                group: z.group,
                zone: z.index,
            },
        );
    }
    let name = if z.sample_name.is_empty() {
        format!("Zone {}", z.index + 1)
    } else {
        z.sample_name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&z.sample_name)
            .to_owned()
    };
    let tone = if z.purged {
        TextTone::Secondary
    } else {
        TextTone::Primary
    };
    let lead = row([ui::text(t, name, TextSize::Caption, tone)])
        .pad((0.0, 0.0, 0.0, t.space.l))
        .align(Align::Center)
        .flex(1.0)
        .min_w(0)
        .tip(z.sample_name.clone());
    let keys = format!("{} {}", note_name(z.key_lo), note_name(z.key_hi));
    let end = strip_nowrap(
        t,
        [
            ui::num(t, keys, "C-2"),
            ui::tight([purge_r.el.tip("Purge sample"), del_r.el]),
        ],
    );
    ui::item_focused(ui, t, &id, picked, None, lead, end)
        .control(A11y::new(format!("Select zone {}", z.index + 1), "button"))
}

fn build_context_menu_items(
    p: &super::Part,
    snap: &EditorSnapshot,
    target: Option<TreeContextTarget>,
) -> Vec<MenuItem<TreeCtxAction>> {
    match target {
        Some(TreeContextTarget::Bus(bus_idx)) => {
            let Some(bus) = snap.buses.iter().find(|b| b.index == bus_idx) else {
                return Vec::new();
            };
            let outs: Vec<_> = super::signal_flow::mixer_rail::output_choices(p, bus)
                .into_iter()
                .enumerate()
                .map(|(offset, name)| {
                    item(name, TreeCtxAction::SetBusOutput(bus_idx, offset as u8))
                        .selected(usize::from(bus.output) == offset)
                })
                .collect();
            let mut rows = vec![
                heading(format!("Bus: {}", bus.name)),
                item("Inspect Bus FX", TreeCtxAction::FocusBusFx(bus_idx)),
                separator(),
                item("Solo Bus", TreeCtxAction::ToggleBusSolo(bus_idx, !bus.solo)).toggle(bus.solo),
                item(
                    "Mute Bus",
                    TreeCtxAction::ToggleBusMute(bus_idx, !bus.muted),
                )
                .toggle(bus.muted),
            ];
            if !outs.is_empty() {
                rows.insert(2, submenu("Output Pair", outs));
            }
            // The main bus stays.
            if bus_idx > 0 {
                rows.push(separator());
                rows.push(item("Remove Bus", TreeCtxAction::RemoveBus(bus_idx)));
            }
            rows
        }
        Some(TreeContextTarget::Group(grp_idx)) => {
            let Some(grp) = snap.groups.iter().find(|g| g.index == grp_idx) else {
                return Vec::new();
            };
            vec![
                heading(format!("Group: {}", grp.name)),
                item(
                    "Rename Group",
                    TreeCtxAction::StartRenameGroup(grp_idx, grp.name.clone()),
                ),
                item("Open Map & Wave", TreeCtxAction::OpenGroupMapping(grp_idx)),
                item("Add Zone", TreeCtxAction::AddZoneToGroup(grp_idx)),
                separator(),
                item(
                    "Solo Group",
                    TreeCtxAction::ToggleGroupSolo(grp_idx, !grp.solo),
                )
                .toggle(grp.solo),
                item(
                    "Mute Group",
                    TreeCtxAction::ToggleGroupMute(grp_idx, !grp.muted),
                )
                .toggle(grp.muted),
                item(
                    "Purge Group Samples",
                    TreeCtxAction::ToggleGroupPurge(grp_idx, !grp.purged),
                )
                .toggle(grp.purged),
                separator(),
                item("Remove Group", TreeCtxAction::RemoveGroup(grp_idx)),
            ]
        }
        Some(TreeContextTarget::Zone { group, zone }) => {
            let Some(z) = snap
                .zones
                .iter()
                .find(|z| z.group == group && z.index == zone)
            else {
                return Vec::new();
            };
            let mut rows = vec![
                heading(format!("Zone {}: {}", z.index + 1, z.sample_name)),
                item(
                    "Inspect in Map & Wave",
                    TreeCtxAction::EditZone(group, zone),
                ),
            ];
            if let Some(sample_path) = existing_sample_path(&z.sample_name) {
                rows.push(item(
                    "Open Sample Location",
                    TreeCtxAction::RevealSample(sample_path),
                ));
            }
            rows.push(
                item(
                    "Purge Sample",
                    TreeCtxAction::ToggleZonePurge(group, zone, !z.purged),
                )
                .toggle(z.purged),
            );
            rows.push(separator());
            rows.push(item("Remove Zone", TreeCtxAction::RemoveZone(group, zone)));
            rows
        }
        None => Vec::new(),
    }
}

fn apply_context_action(
    action: TreeCtxAction,
    part: usize,
    part_u8: u8,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) {
    match action {
        TreeCtxAction::FocusBusFx(bus) => {
            selection.scope = EditScope::Bus { part: part_u8, bus };
            selection.active_rack = EditorRack::Bus(bus);
            selection.pillar = EditorPillar::Processing;
            state.sub_tab = WorkbenchTab::MixInspector;
            state.last_pillar = EditorPillar::Processing;
        }
        TreeCtxAction::SetBusOutput(bus, output) => {
            emit_edit(out, part, 0, EditOp::SetBusOutput { bus, output });
        }
        TreeCtxAction::ToggleBusMute(bus, muted) => {
            emit_edit(out, part, 0, EditOp::SetBusMute { bus, muted });
        }
        TreeCtxAction::ToggleBusSolo(bus, solo) => {
            emit_edit(out, part, 0, EditOp::SetBusSolo { bus, solo });
        }
        TreeCtxAction::RemoveBus(bus) => {
            emit_edit(out, part, 0, EditOp::RemoveBus { bus });
        }
        TreeCtxAction::StartRenameGroup(group, current_name) => {
            state.renaming_group = Some(group);
            state.rename_buf = current_name;
        }
        TreeCtxAction::AddZoneToGroup(group) => {
            emit_edit(
                out,
                part,
                0,
                EditOp::AddZone {
                    group,
                    path: format!("sample_g{}_new.wav", group + 1),
                    key_lo: 36,
                    key_hi: 84,
                    root: 60,
                    vel_lo: 1,
                    vel_hi: 127,
                },
            );
        }
        TreeCtxAction::ToggleGroupMute(group, muted) => {
            emit_edit(out, part, 0, EditOp::SetGroupMute { group, muted });
        }
        TreeCtxAction::ToggleGroupSolo(group, solo) => {
            emit_edit(out, part, 0, EditOp::SetGroupSolo { group, solo });
        }
        TreeCtxAction::ToggleGroupPurge(group, purged) => {
            emit_edit(out, part, 0, EditOp::SetGroupPurged { group, purged });
        }
        TreeCtxAction::OpenGroupMapping(group) => {
            selection.scope = EditScope::Group {
                part: part_u8,
                group,
            };
            selection.active_rack = EditorRack::Group(group);
            state.last_valid_group = Some(group);
            state.explicit_root = false;
            state.clear_zone_selection(Some(group));
            selection.pillar = EditorPillar::Components;
            state.sub_tab = WorkbenchTab::Map;
            state.last_pillar = EditorPillar::Components;
        }
        TreeCtxAction::RemoveGroup(group) => {
            emit_edit(out, part, 0, EditOp::RemoveGroup { group });
        }
        TreeCtxAction::EditZone(group, zone) => {
            state.select_zone_plain(part_u8, group, zone, selection);
            selection.pillar = EditorPillar::Components;
            state.sub_tab = WorkbenchTab::Map;
            state.last_pillar = EditorPillar::Components;
        }
        TreeCtxAction::RevealSample(path) => {
            out.push(Action::RevealPath(path));
        }
        TreeCtxAction::ToggleZonePurge(group, zone, purged) => {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetZonePurged {
                    group,
                    zone,
                    purged,
                },
            );
        }
        TreeCtxAction::RemoveZone(group, zone) => {
            emit_edit(out, part, 0, EditOp::RemoveZone { group, zone });
        }
    }
}
