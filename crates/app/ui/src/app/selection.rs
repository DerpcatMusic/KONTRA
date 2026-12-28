//! Authoritative window selection, active-part/generation targeting, display order,
//! workspace navigation (`Perform · Edit · Mix` + transient `Health`), left rail mode,
//! and per-slot focus context.
//!
//! All navigation lives strictly in the UI layer (never in DSP). Display reordering
//! changes visual row order only — host rack slot IDs, MIDI channels, outputs, and
//! automation bindings remain anchored to each part's stable host slot.

use std::collections::BTreeMap;

use kontra_protocol::edit::EditorSelection;

use super::{Part, PartTab, Tab, View};

/// Primary musical destinations plus transient diagnostic Health view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Workspace {
    /// Play, tweak macros/articulations, and perform on the active part.
    #[default]
    Perform,
    /// Deep instrument editing (Map, Sound, Mod, Script) for the active part.
    Edit,
    /// Full console and patch mixer stage.
    Mix,
    /// Transient diagnostics, profiler, script faults, and report export.
    Health,
}

impl Workspace {
    /// The three primary musical destinations shown in the masthead.
    pub const PRIMARY: [(Self, &'static str, &'static str); 3] = [
        (Self::Perform, "Perform", "tab-Perform"),
        (Self::Edit, "Edit", "tab-Edit"),
        (Self::Mix, "Mix", "tab-Mix"),
    ];

    /// Human-readable name for return breadcrumbs and tooltips.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Perform => "Perform",
            Self::Edit => "Edit",
            Self::Mix => "Mix",
            Self::Health => "Health",
        }
    }

    /// True for the three primary musical destinations.
    #[must_use]
    pub const fn is_musical(self) -> bool {
        !matches!(self, Self::Health)
    }
}

/// Shared collapsible left rail surface: only one left panel owns the edge at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LeftRail {
    /// Left rail collapsed; active canvas owns the full width.
    None,
    /// Library & preset browser.
    #[default]
    Browse,
    /// Compact rack parts list (stable slot numbers, S/M, activity, display reorder).
    Parts,
    /// Instrument structure navigator (Edit workspace).
    Structure,
}

/// Presentation inside the [`Workspace::Perform`] canvas for the active part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PerformMode {
    /// Imported or authored instrument face.
    #[default]
    Interface,
    /// Native performance deck (live macros, articulations, quick sound, range summary).
    Controls,
}

/// Validated `(slot, generation)` snapshot stamped onto part-scoped commands before dispatch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SlotTarget {
    /// Stable host rack slot ID (`0..MAX_PARTS`).
    pub slot: usize,
    /// Monotonic load generation of the occupant in `slot`.
    pub generation: u64,
}

/// Per-slot focus context preserved across part switches and invalidated on slot replacement.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartFocus {
    /// Generation when this focus context was last validated.
    pub generation: u64,
    /// Last Perform presentation chosen for this slot (`Interface` vs `Controls`).
    pub perform_mode: PerformMode,
    /// Last Editor selection cursor for this slot.
    pub edit_selection: EditorSelection,
    /// Currently inspected group index in Perform → Controls.
    pub sound_group: usize,
    /// Explicit multi-group edit scope (`false` = One group by default).
    pub sound_all: bool,
}

/// Single source of truth for window-level targeting and navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionState {
    /// Validated active host slot (`None` only when rack is empty).
    pub active_slot: Option<usize>,
    /// Validated generation of [`Self::active_slot`].
    pub active_generation: u64,
    /// User display order of stable host slots (presentation only; never mutates host slot IDs).
    pub display_order: Vec<usize>,
    /// Current top-level workspace (`Perform | Edit | Mix | Health`).
    pub workspace: Workspace,
    /// Musical workspace to return to when leaving [`Workspace::Health`].
    pub previous_workspace: Workspace,
    /// Active left rail (`None | Browse | Parts | Structure`).
    pub left_rail: LeftRail,
    /// Rail to restore when toggling [`LeftRail::Browse`] closed.
    pub last_non_browse_rail: LeftRail,
    /// Explicit Perform-only comparison mode showing multiple open faces simultaneously.
    pub compare_parts: bool,
    /// Per-slot preserved focus state keyed by stable host slot ID.
    pub per_slot: BTreeMap<usize, PartFocus>,
    /// Tracks whether initial sync from legacy [`View`] fields has run.
    initialized: bool,
    /// Last synced legacy `View::tab` to detect external mutations (e.g. legacy tests/banners).
    last_tab: Tab,
    /// Last synced legacy `View::browser_hidden` to detect external mutations.
    last_browser_hidden: bool,
    /// Last synced active part's `Part::tab` to detect external mutations.
    last_active_part_tab: Option<(usize, PartTab)>,
    /// Whether the docked mixer was open before entering [`Workspace::Mix`] or [`Workspace::Health`].
    dock_before_workspace: bool,
}

impl Default for SelectionState {
    fn default() -> Self {
        Self {
            active_slot: None,
            active_generation: 0,
            display_order: Vec::new(),
            workspace: Workspace::Perform,
            previous_workspace: Workspace::Perform,
            left_rail: LeftRail::Browse,
            last_non_browse_rail: LeftRail::None,
            compare_parts: false,
            per_slot: BTreeMap::new(),
            initialized: false,
            last_tab: Tab::Rack,
            last_browser_hidden: false,
            last_active_part_tab: None,
            dock_before_workspace: false,
        }
    }
}

/// Resolves the stable slot identity for `parts[idx]`.
///
/// In live plugin sessions every part carries its host rack slot in `Part::slot`.
/// In standalone UI tests where parts are built with `Part::default()` (`slot == 0`),
/// distinct positional indices are used as fallback slot identities so multi-part
/// test fixtures never alias on slot 0.
#[must_use]
pub fn slot_id_of(parts: &[Part], idx: usize) -> usize {
    let Some(part) = parts.get(idx) else {
        return idx;
    };
    if part.slot != 0 {
        return part.slot;
    }
    let all_zero = parts.len() > 1 && parts.iter().all(|p| p.slot == 0);
    if all_zero { idx } else { part.slot }
}

/// Finds the slice index in `parts` matching stable `slot`.
#[must_use]
pub fn index_of_slot(parts: &[Part], slot: usize) -> Option<usize> {
    (0..parts.len()).find(|&i| slot_id_of(parts, i) == slot)
}

impl SelectionState {
    /// Reconciles active slot, generation, display order, and per-slot focus against `parts`.
    ///
    /// - Drops removed slots from `display_order` and `per_slot`.
    /// - Appends newly loaded slots to `display_order` without disturbing existing order.
    /// - If `active_slot` was removed, selects the nearest remaining slot in `display_order`
    ///   (or `None` when empty).
    /// - If `active_slot`'s generation changed (slot replaced), clears stale per-slot focus
    ///   (including any armed `sound_all` / `edit_all_groups`).
    pub fn reconcile(&mut self, parts: &[Part]) {
        let live_slots: Vec<(usize, u64)> = parts
            .iter()
            .enumerate()
            .map(|(i, p)| (slot_id_of(parts, i), p.generation))
            .collect();

        // Keep display_order aligned with live slots while preserving user order.
        let old_pos = self
            .active_slot
            .and_then(|s| self.display_order.iter().position(|&id| id == s));
        self.display_order
            .retain(|id| live_slots.iter().any(|&(s, _)| s == *id));
        for &(slot, _) in &live_slots {
            if !self.display_order.contains(&slot) {
                self.display_order.push(slot);
            }
        }
        // Drop per-slot focus for removed slots and invalidate replaced generations.
        self.per_slot
            .retain(|slot, _| live_slots.iter().any(|&(s, _)| s == *slot));
        for &(slot, generation) in &live_slots {
            let entry = self.per_slot.entry(slot).or_insert_with(|| PartFocus {
                generation,
                perform_mode: index_of_slot(parts, slot)
                    .and_then(|i| parts.get(i))
                    .map_or(PerformMode::Controls, default_perform_mode),
                ..PartFocus::default()
            });
            if entry.generation != generation {
                *entry = PartFocus {
                    generation,
                    perform_mode: index_of_slot(parts, slot)
                        .and_then(|i| parts.get(i))
                        .map_or(PerformMode::Controls, default_perform_mode),
                    ..PartFocus::default()
                };
            }
        }

        // Validate active_slot.
        if let Some(active) = self.active_slot {
            if let Some(&(_, generation)) = live_slots.iter().find(|&&(s, _)| s == active) {
                self.active_generation = generation;
            } else if let Some(&next_slot) = self.display_order.get(
                old_pos
                    .unwrap_or(0)
                    .min(self.display_order.len().saturating_sub(1)),
            ) {
                self.active_slot = Some(next_slot);
                self.active_generation = live_slots
                    .iter()
                    .find(|&&(s, _)| s == next_slot)
                    .map_or(0, |&(_, g)| g);
            } else {
                self.active_slot = None;
                self.active_generation = 0;
            }
        } else if let Some(&first_slot) = self.display_order.first() {
            // Pick first explicitly open part on cold bootstrap, else first in display order.
            let initial_slot = if !self.initialized {
                parts
                    .iter()
                    .enumerate()
                    .find(|(_, p)| p.open)
                    .map(|(i, _)| slot_id_of(parts, i))
                    .unwrap_or(first_slot)
            } else {
                first_slot
            };
            self.active_slot = Some(initial_slot);
            self.active_generation = live_slots
                .iter()
                .find(|&&(s, _)| s == initial_slot)
                .map_or(0, |&(_, g)| g);
        } else {
            self.active_slot = None;
            self.active_generation = 0;
        }
    }

    /// Returns the validated slice index of the active part in `parts`.
    #[must_use]
    pub fn active_index(&self, parts: &[Part]) -> Option<usize> {
        let slot = self.active_slot?;
        let idx = index_of_slot(parts, slot)?;
        let part = parts.get(idx)?;
        // Reject stale generation mismatch.
        if part.generation != self.active_generation && self.active_generation != 0 {
            return None;
        }
        Some(idx)
    }

    /// Snapshots the active `(slot, generation)` pair before dispatching a command.
    #[must_use]
    pub fn active_target(&self, parts: &[Part]) -> Option<SlotTarget> {
        let idx = self.active_index(parts)?;
        let part = parts.get(idx)?;
        Some(SlotTarget {
            slot: slot_id_of(parts, idx),
            generation: part.generation,
        })
    }

    /// Snapshots `(slot, generation)` for a specific slice index `idx`.
    #[must_use]
    pub fn target_for_index(parts: &[Part], idx: usize) -> Option<SlotTarget> {
        let part = parts.get(idx)?;
        Some(SlotTarget {
            slot: slot_id_of(parts, idx),
            generation: part.generation,
        })
    }

    /// Returns indices into `parts` ordered according to user display order.
    #[must_use]
    pub fn ordered_indices(&self, parts: &[Part]) -> Vec<usize> {
        let mut out = Vec::with_capacity(parts.len());
        for &slot in &self.display_order {
            if let Some(idx) = index_of_slot(parts, slot)
                && !out.contains(&idx)
            {
                out.push(idx);
            }
        }
        for idx in 0..parts.len() {
            if !out.contains(&idx) {
                out.push(idx);
            }
        }
        out
    }

    /// Activates `slot` directly, clearing any armed group-wide batch scope on part change.
    pub fn select_slot(&mut self, parts: &[Part], slot: usize) -> bool {
        let Some(idx) = index_of_slot(parts, slot) else {
            return false;
        };
        let Some(part) = parts.get(idx) else {
            return false;
        };
        let switching = self.active_slot != Some(slot);
        if switching
            && let Some(prev) = self.active_slot
            && let Some(focus) = self.per_slot.get_mut(&prev)
        {
            focus.sound_all = false;
            focus.edit_selection.edit_all_groups = false;
        }
        self.active_slot = Some(slot);
        self.active_generation = part.generation;
        self.per_slot.entry(slot).or_insert_with(|| PartFocus {
            generation: part.generation,
            perform_mode: default_perform_mode(part),
            ..PartFocus::default()
        });
        if switching && let Some(focus) = self.per_slot.get_mut(&slot) {
            focus.sound_all = false;
            focus.edit_selection.edit_all_groups = false;
        }
        true
    }

    /// Activates the part currently at slice index `idx`.
    pub fn select_index(&mut self, parts: &[Part], idx: usize) -> bool {
        if idx >= parts.len() {
            return false;
        }
        self.select_slot(parts, slot_id_of(parts, idx))
    }

    /// Moves `slot` up (`delta < 0`) or down (`delta > 0`) in visual display order only.
    /// Does not modify host slot IDs, MIDI routing, outputs, or automation bindings.
    pub fn move_display(&mut self, slot: usize, delta: isize) -> bool {
        let Some(pos) = self.display_order.iter().position(|&s| s == slot) else {
            return false;
        };
        let target = pos.saturating_add_signed(delta);
        if target == pos || target >= self.display_order.len() {
            return false;
        }
        let item = self.display_order.remove(pos);
        self.display_order.insert(target, item);
        true
    }

    /// Reorders `display_order` from `from_pos` to `to_pos` (presentation only).
    pub fn reorder_display(&mut self, from_pos: usize, to_pos: usize) -> bool {
        if from_pos == to_pos
            || from_pos >= self.display_order.len()
            || to_pos >= self.display_order.len()
        {
            return false;
        }
        let item = self.display_order.remove(from_pos);
        self.display_order.insert(to_pos, item);
        true
    }

    /// Switches workspace, preserving `previous_workspace` when entering `Health`.
    pub fn set_workspace(&mut self, next: Workspace) {
        if self.workspace == next {
            return;
        }
        if next == Workspace::Health && self.workspace.is_musical() {
            self.previous_workspace = self.workspace;
        } else if next.is_musical() {
            self.previous_workspace = next;
        }
        self.workspace = next;
    }

    /// Returns from [`Workspace::Health`] to the initiating musical workspace.
    pub fn leave_health(&mut self) {
        if self.workspace == Workspace::Health {
            let back = if self.previous_workspace.is_musical() {
                self.previous_workspace
            } else {
                Workspace::Perform
            };
            self.workspace = back;
        }
    }

    /// Toggles a left rail mode, keeping only one left rail open at a time.
    pub fn toggle_left_rail(&mut self, rail: LeftRail) {
        if self.left_rail == rail {
            if rail == LeftRail::Browse {
                self.left_rail = self.last_non_browse_rail;
            } else {
                self.left_rail = LeftRail::None;
                self.last_non_browse_rail = LeftRail::None;
            }
        } else {
            if rail == LeftRail::Browse && self.left_rail != LeftRail::Browse {
                self.last_non_browse_rail = self.left_rail;
            } else if rail != LeftRail::Browse {
                self.last_non_browse_rail = rail;
            }
            self.left_rail = rail;
        }
    }

    /// Sets the active slot's Perform presentation (`Interface` vs `Controls`).
    pub fn set_perform_mode(&mut self, mode: PerformMode) {
        if let Some(slot) = self.active_slot
            && let Some(focus) = self.per_slot.get_mut(&slot)
        {
            focus.perform_mode = mode;
        }
    }

    /// Returns the active slot's Perform presentation.
    #[must_use]
    pub fn perform_mode(&self, parts: &[Part]) -> PerformMode {
        let Some(slot) = self.active_slot else {
            return PerformMode::Controls;
        };
        self.per_slot
            .get(&slot)
            .map(|f| f.perform_mode)
            .unwrap_or_else(|| {
                index_of_slot(parts, slot)
                    .and_then(|i| parts.get(i))
                    .map_or(PerformMode::Controls, default_perform_mode)
            })
    }

    /// Synchronizes [`SelectionState`] with legacy [`View`] and [`Part`] fields in both directions.
    ///
    /// This keeps unowned sibling modules (`browser`, `editor`, `mixer`, `report`, `settings`)
    /// and existing integration tests coherent without duplicating state ownership.
    pub fn sync_from_legacy(&mut self, view: &mut View, parts: &mut [Part]) {
        self.reconcile(parts);

        if !self.initialized {
            self.initialized = true;
            // Bootstrap workspace from legacy Tab / PartTab when not explicitly pre-configured.
            if self.workspace == Workspace::Perform {
                if view.tab == Tab::Report {
                    self.workspace = Workspace::Health;
                    self.previous_workspace = Workspace::Perform;
                } else if let Some(part) = self.active_index(parts).and_then(|idx| parts.get(idx)) {
                    match part.tab {
                        PartTab::Editor | PartTab::Mapping | PartTab::Scripts => {
                            self.workspace = Workspace::Edit;
                            self.previous_workspace = Workspace::Edit;
                        }
                        PartTab::Interface => {
                            self.workspace = Workspace::Perform;
                            self.previous_workspace = Workspace::Perform;
                            self.set_perform_mode(PerformMode::Interface);
                        }
                        PartTab::Sound | PartTab::Articulations | PartTab::Info => {
                            self.workspace = Workspace::Perform;
                            self.previous_workspace = Workspace::Perform;
                            self.set_perform_mode(PerformMode::Controls);
                        }
                    }
                }
            }
            if self.left_rail == LeftRail::Browse && view.browser_hidden {
                self.left_rail = LeftRail::None;
            }
            self.dock_before_workspace = view.mixer_open;
            if let Some(slot) = self.active_slot
                && let Some(focus) = self.per_slot.get_mut(&slot)
            {
                focus.edit_selection = view.editor_selection;
                focus.sound_group = view.sound_group;
                focus.sound_all = view.sound_all;
            }
        } else {
            // Detect external mutations from unowned modules or tests.
            if view.tab != self.last_tab {
                match view.tab {
                    Tab::Report => self.set_workspace(Workspace::Health),
                    Tab::Rack => {
                        if self.workspace == Workspace::Health {
                            self.leave_health();
                        }
                    }
                }
            }
            if view.browser_hidden != self.last_browser_hidden {
                if view.browser_hidden {
                    if self.left_rail == LeftRail::Browse {
                        self.left_rail = self.last_non_browse_rail;
                    }
                } else {
                    if self.left_rail != LeftRail::Browse {
                        self.last_non_browse_rail = self.left_rail;
                    }
                    self.left_rail = LeftRail::Browse;
                }
            }
            if let Some(idx) = self.active_index(parts)
                && let Some(cur_tab) = parts.get(idx).map(|p| p.tab)
            {
                let slot = slot_id_of(parts, idx);
                if self.last_active_part_tab == Some((slot, cur_tab)) {
                    // No external change to part.tab; keep workspace authoritative.
                } else if let Some((prev_slot, _)) = self.last_active_part_tab
                    && prev_slot == slot
                {
                    // Same slot, external code mutated part.tab (e.g. "Open Map" or test).
                    match cur_tab {
                        PartTab::Editor | PartTab::Mapping | PartTab::Scripts => {
                            self.set_workspace(Workspace::Edit);
                        }
                        PartTab::Interface => {
                            self.set_workspace(Workspace::Perform);
                            self.set_perform_mode(PerformMode::Interface);
                        }
                        PartTab::Sound | PartTab::Articulations | PartTab::Info => {
                            self.set_workspace(Workspace::Perform);
                            self.set_perform_mode(PerformMode::Controls);
                        }
                    }
                }
                // Sync per-slot focus from View if user mutated view.sound_all/sound_group/editor_selection.
                if let Some(focus) = self.per_slot.get_mut(&slot) {
                    focus.edit_selection = view.editor_selection;
                    focus.sound_group = view.sound_group;
                    focus.sound_all = view.sound_all;
                }
            }
        }
    }

    /// Projects validated [`SelectionState`] back onto legacy [`View`] and [`Part`] fields
    /// so unowned modules (`browser`, `editor`, `mixer`, `report`) see the exact active target.
    pub fn sync_to_legacy(&mut self, view: &mut View, parts: &mut [Part], single: bool) {
        self.reconcile(parts);

        view.tab = match self.workspace {
            Workspace::Health => Tab::Report,
            Workspace::Perform | Workspace::Edit | Workspace::Mix => Tab::Rack,
        };
        view.browser_hidden = self.left_rail != LeftRail::Browse;

        let active_idx = self.active_index(parts);
        if let Some(idx) = active_idx {
            let slot = slot_id_of(parts, idx);
            if let Some(focus) = self.per_slot.get(&slot) {
                view.editor_selection = focus.edit_selection;
                view.sound_group = focus.sound_group;
                view.sound_all = focus.sound_all;
            }
            let (has_face, cur_tab) = parts
                .get(idx)
                .map_or((false, PartTab::Interface), |p| (p.face.is_some(), p.tab));
            let target_tab = match self.workspace {
                Workspace::Edit => PartTab::Editor,
                Workspace::Perform => match self.perform_mode(parts) {
                    PerformMode::Interface if has_face => PartTab::Interface,
                    _ => match cur_tab {
                        PartTab::Articulations | PartTab::Info => cur_tab,
                        _ => PartTab::Sound,
                    },
                },
                Workspace::Mix | Workspace::Health => cur_tab,
            };
            if !single && let Some(active_part) = parts.get_mut(idx) {
                active_part.tab = target_tab;
            }
            if !single && !self.compare_parts {
                for (i, part) in parts.iter_mut().enumerate() {
                    // Only the active part is marked `open = true`, so even unowned
                    // `browser::focused(&app.parts)` targets the validated active part!
                    part.open = i == idx;
                }
            }
            self.last_active_part_tab = parts.get(idx).map(|p| (slot, p.tab));
        } else {
            self.last_active_part_tab = None;
        }

        self.last_tab = view.tab;
        self.last_browser_hidden = view.browser_hidden;
    }

    /// Saves/restores `mixer_open` when entering or leaving `Workspace::Mix`.
    pub fn apply_workspace_switch(&mut self, view: &mut View, next: Workspace) {
        let prev = self.workspace;
        if prev == next {
            return;
        }
        if prev != Workspace::Mix && prev != Workspace::Health {
            self.dock_before_workspace = view.mixer_open;
        }
        self.set_workspace(next);
        match next {
            Workspace::Mix => {
                view.mixer_open = true;
            }
            Workspace::Health => {
                // Health owns the stage; suspend dock while open.
            }
            Workspace::Perform | Workspace::Edit => {
                if prev == Workspace::Mix {
                    view.mixer_open = self.dock_before_workspace;
                }
            }
        }
    }
}

fn default_perform_mode(part: &Part) -> PerformMode {
    if part.face.is_some() {
        PerformMode::Interface
    } else {
        PerformMode::Controls
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_part(slot: usize, generation: u64, name: &str) -> Part {
        Part {
            slot,
            generation,
            name: name.to_owned(),
            open: true,
            ..Part::default()
        }
    }

    #[test]
    fn active_part_and_generation_reject_stale_slot_replacement() {
        let mut sel = SelectionState::default();
        let mut parts = vec![make_part(0, 10, "A"), make_part(2, 20, "B")];
        sel.reconcile(&parts);
        assert!(sel.select_slot(&parts, 2));
        assert_eq!(
            sel.active_target(&parts),
            Some(SlotTarget {
                slot: 2,
                generation: 20
            })
        );
        // Simulate B being replaced with a new load (generation 21) before reconcile:
        parts[1].generation = 21;
        assert_eq!(
            sel.active_index(&parts),
            None,
            "stale generation must not resolve before reconcile"
        );
        // After reconcile, slot 2 updates generation and clears armed batch scope.
        if let Some(f) = sel.per_slot.get_mut(&2) {
            f.sound_all = true;
            f.sound_group = 3;
        }
        sel.reconcile(&parts);
        assert_eq!(
            sel.active_target(&parts),
            Some(SlotTarget {
                slot: 2,
                generation: 21
            })
        );
        let focus = sel.per_slot.get(&2).expect("slot 2 focus");
        assert!(!focus.sound_all, "slot replacement must clear sound_all");
        assert_eq!(focus.sound_group, 0, "slot replacement must reset group");
    }

    #[test]
    fn display_reorder_preserves_stable_slot_identity() {
        let mut sel = SelectionState::default();
        let parts = vec![
            make_part(0, 1, "Keys"),
            make_part(1, 2, "Viola"),
            make_part(3, 3, "Brass"),
        ];
        sel.reconcile(&parts);
        assert_eq!(sel.display_order, vec![0, 1, 3]);
        assert!(sel.move_display(3, -1));
        assert_eq!(sel.display_order, vec![0, 3, 1]);
        assert_eq!(sel.ordered_indices(&parts), vec![0, 2, 1]);
        // Slot IDs on parts remain completely unchanged.
        assert_eq!(parts[2].slot, 3);
    }

    #[test]
    fn health_returns_to_previous_musical_workspace() {
        let mut sel = SelectionState::default();
        sel.set_workspace(Workspace::Edit);
        sel.set_workspace(Workspace::Health);
        assert_eq!(sel.workspace, Workspace::Health);
        sel.leave_health();
        assert_eq!(sel.workspace, Workspace::Edit);
    }
}
