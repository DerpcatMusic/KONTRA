//! The editor's view state as the project keeps it ([`SavedView`]): put
//! back when the editor opens, saved again whenever it changes.

use kontra_host::state::{SavedPartView, SavedView};
use kontra_ui::app::{
    App, Format, LeftRail, LibraryFilter, LibrarySort, LibraryView, PartTab, Presentation,
    SelectionState, Shelf, Tab, Tiles, TreeFolds, View, Workspace,
};

/// A tab as saved: Report keeps index 2 beside the retired Mixer tab (1), so
/// older builds still read it and legacy `tab == 1` opens the docked mixer.
fn tab_index(tab: Tab) -> u8 {
    match tab {
        Tab::Rack => 0,
        Tab::Report => 2,
    }
}

fn tab_of(n: u8) -> Tab {
    if n == 2 { Tab::Report } else { Tab::Rack }
}

const PART_TABS: [PartTab; 7] = [
    PartTab::Interface,
    PartTab::Articulations,
    PartTab::Mapping,
    PartTab::Sound,
    PartTab::Info,
    PartTab::Scripts,
    PartTab::Editor,
];
// Saved by index: new formats go at the end.
const FORMATS: [Format; 3] = [Format::Kontakt, Format::Uvi, Format::Toontrack];
const SHELVES: [Shelf; 3] = [Shelf::All, Shelf::Favorites, Shelf::Recent];
const TILES: [Tiles; 2] = [Tiles::Grid, Tiles::Cards];
const SORTS: [LibrarySort; 4] = [
    LibrarySort::NameAsc,
    LibrarySort::NameDesc,
    LibrarySort::MostPresets,
    LibrarySort::FavoritesFirst,
];
const FILTERS: [LibraryFilter; 4] = [
    LibraryFilter::All,
    LibraryFilter::Playable,
    LibraryFilter::HasSnapshots,
    LibraryFilter::Locked,
];

fn index<T: PartialEq>(all: &[T], x: &T) -> u8 {
    all.iter()
        .position(|a| a == x)
        .and_then(|n| u8::try_from(n).ok())
        .unwrap_or(0)
}

fn pick<T: Copy + Default>(all: &[T], n: u8) -> T {
    all.get(usize::from(n)).copied().unwrap_or_default()
}

/// A look as saved: KONTRA keeps the index it had beside the retired
/// Vector look (1), so older builds still read it.
fn look_index(look: Presentation) -> u8 {
    match look {
        Presentation::Original => 0,
        Presentation::Kontra => 2,
    }
}

/// A saved look: anything but Original, the retired Vector look too, is
/// KONTRA.
fn look_of(n: u8) -> Presentation {
    if n == 0 {
        Presentation::Original
    } else {
        Presentation::Kontra
    }
}

/// A saved interface scale in percent; 1 to 3 are the steps 125 to 200 %
/// of before.
pub fn scale_of(saved: u8) -> u32 {
    match saved {
        n @ 1..=3 => [125, 150, 200]
            .get(usize::from(n) - 1)
            .copied()
            .unwrap_or(100),
        n => u32::from(n),
    }
}

fn workspace_index(ws: Workspace) -> u8 {
    match ws {
        Workspace::Perform => 0,
        Workspace::Edit => 1,
        Workspace::Mix => 2,
        Workspace::Health => 3,
    }
}

fn workspace_of(n: u8) -> Workspace {
    match n {
        1 => Workspace::Edit,
        2 => Workspace::Mix,
        3 => Workspace::Health,
        _ => Workspace::Perform,
    }
}

fn rail_index(rail: LeftRail) -> u8 {
    match rail {
        LeftRail::None => 0,
        LeftRail::Browse => 1,
        LeftRail::Parts => 2,
        LeftRail::Structure => 3,
    }
}

fn rail_of(n: u8) -> LeftRail {
    match n {
        1 => LeftRail::Browse,
        2 => LeftRail::Parts,
        3 => LeftRail::Structure,
        _ => LeftRail::None,
    }
}

/// What `app` shows, its parts in rack `slots`.
pub fn saved(app: &App, slots: &[usize]) -> SavedView {
    let v = &app.view;
    let sel = &v.selection;
    let effective_workspace = if v.tab == Tab::Report {
        Workspace::Health
    } else if sel.workspace == Workspace::Health {
        Workspace::Perform
    } else {
        sel.workspace
    };
    let effective_rail = if v.browser_hidden && sel.left_rail == LeftRail::Browse {
        LeftRail::None
    } else {
        sel.left_rail
    };
    SavedView {
        tab: tab_index(v.tab),
        browser_hidden: v.browser_hidden,
        keyboard_hidden: v.keyboard_hidden,
        keys_hidden: v.keys_hidden,
        mixer_open: v.mixer_open,
        mixer_height: v.mixer_height as f32,
        mixer_wide: v.mixer_wide,
        octave: v.octave,
        scale: u8::try_from(v.scale).unwrap_or(0),
        face_scale: u8::try_from(v.face_scale).unwrap_or(0),
        format: index(&FORMATS, &v.format),
        shelf: index(&SHELVES, &v.shelf),
        descending: v.sort == LibrarySort::NameDesc,
        separated: v.library_view == LibraryView::Separated,
        tiles: index(&TILES, &v.tiles),
        sort: index(&SORTS, &v.sort),
        library_filter: index(&FILTERS, &v.library_filter),
        split: v.split as f32,
        browser_width: v.browser_width as f32,
        look: look_index(v.face_look),
        buses_collapsed: v.tree_folds.buses,
        groups_collapsed: v.tree_folds.groups,
        active_slot: sel.active_slot,
        display_order: sel.display_order.clone(),
        workspace: Some(workspace_index(effective_workspace)),
        left_rail: Some(rail_index(effective_rail)),
        compare_parts: sel.compare_parts,
        parts: (app.parts.iter().zip(slots))
            .map(|(p, &part)| SavedPartView {
                part,
                open: p.open,
                tab: index(&PART_TABS, &p.tab),
                look: p.look.map_or(0, |l| look_index(l) + 1),
                velocity: p.velocity,
                default_articulation: p
                    .articulations
                    .get(p.default_articulation)
                    .and_then(|&(_, key)| key),
                articulation_order: if p.articulations_playable {
                    p.articulations.iter().filter_map(|&(_, k)| k).collect()
                } else {
                    Vec::new()
                },
            })
            .collect(),
    }
}

/// `app`'s view as `s` saved it; the parts are put back by [`parts`] as
/// they load.
pub fn apply(app: &mut App, s: &SavedView) {
    let tab = tab_of(s.tab);
    let mixer_open = s.mixer_open || s.tab == 1;
    let workspace = match s.workspace {
        Some(w) => workspace_of(w),
        None => match s.tab {
            2 => Workspace::Health,
            1 => Workspace::Mix,
            _ => Workspace::Perform,
        },
    };
    let left_rail = match s.left_rail {
        Some(r) => rail_of(r),
        None => {
            if s.browser_hidden {
                LeftRail::None
            } else {
                LeftRail::Browse
            }
        }
    };
    let mut selection = SelectionState::default();
    selection.active_slot = s.active_slot;
    selection.display_order = s.display_order.clone();
    selection.workspace = workspace;
    selection.previous_workspace = if workspace.is_musical() {
        workspace
    } else {
        Workspace::Perform
    };
    selection.left_rail = left_rail;
    selection.last_non_browse_rail = if left_rail == LeftRail::Browse {
        LeftRail::None
    } else {
        left_rail
    };
    selection.compare_parts = s.compare_parts;
    if !app.parts.is_empty() {
        selection.reconcile(&app.parts);
    }
    app.view = View {
        tab,
        browser_hidden: s.browser_hidden || left_rail != LeftRail::Browse,
        keyboard_hidden: s.keyboard_hidden,
        keys_hidden: s.keys_hidden,
        mixer_open,
        mixer_height: f64::from(s.mixer_height),
        mixer_wide: s.mixer_wide,
        octave: s.octave,
        scale: scale_of(s.scale),
        face_scale: usize::from(s.face_scale),
        library_view: if s.separated {
            LibraryView::Separated
        } else {
            LibraryView::Unified
        },
        format: pick(&FORMATS, s.format),
        shelf: pick(&SHELVES, s.shelf),
        tiles: pick(&TILES, s.tiles),
        sort: if s.sort == 0 && s.descending {
            LibrarySort::NameDesc
        } else {
            pick(&SORTS, s.sort)
        },
        library_filter: pick(&FILTERS, s.library_filter),
        split: f64::from(s.split),
        browser_width: f64::from(s.browser_width),
        face_look: look_of(s.look),
        tree_folds: TreeFolds {
            buses: s.buses_collapsed,
            groups: s.groups_collapsed,
        },
        selection,
        ..View::default()
    };
}

/// Puts back how each part in `waiting` sat, once it is in `app` (in rack
/// `slots`); what was put back leaves `waiting` and is returned so the plugin
/// can hydrate per-slot shared state (velocity, articulation default/order).
pub fn parts(
    app: &mut App,
    slots: &[usize],
    waiting: &mut Vec<SavedPartView>,
) -> Vec<SavedPartView> {
    let mut restored = Vec::new();
    waiting.retain(|w| {
        let Some(p) = (slots.iter().position(|&s| s == w.part)).and_then(|n| app.parts.get_mut(n))
        else {
            return true;
        };
        p.open = w.open;
        p.tab = pick(&PART_TABS, w.tab);
        p.look = w.look.checked_sub(1).map(look_of);
        if w.velocity > 0 {
            p.velocity = w.velocity.min(127);
        }
        restored.push(w.clone());
        false
    });
    restored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_comes_back_as_it_was_left() {
        let mut app = App::default();
        app.view.tab = Tab::Report;
        app.view.mixer_open = true;
        app.view.mixer_height = 310.;
        app.view.browser_hidden = true;
        app.view.octave = -1;
        app.view.scale = 75;
        app.view.split = 0.3;
        app.view.browser_width = 420.;
        app.view.face_look = Presentation::Kontra;
        app.view.library_view = LibraryView::Separated;
        app.view.tiles = Tiles::Cards;
        app.view.sort = LibrarySort::MostPresets;
        app.view.library_filter = LibraryFilter::Playable;
        app.view.tree_folds.buses = true;
        app.parts = vec![kontra_ui::app::Part {
            open: false,
            tab: PartTab::Mapping,
            look: Some(Presentation::Kontra),
            ..Default::default()
        }];
        let saved = SavedView::read(&saved(&app, &[3]).write());
        let mut again = App::default();
        apply(&mut again, &saved);
        assert_eq!(
            (
                again.view.tab,
                again.view.mixer_open,
                again.view.browser_hidden
            ),
            (Tab::Report, true, true)
        );
        assert!(
            (again.view.mixer_height - 310.).abs() < 1e-3,
            "the docked mixer's height"
        );
        let folds = |buses, groups| TreeFolds { buses, groups };
        assert_eq!(again.view.tree_folds, folds(true, false));
        // Legacy project states saved on the retired Mixer tab (1) open the docked mixer.
        let legacy_mixer = SavedView::read(r#"{"tab":1}"#);
        let mut restored_mixer = App::default();
        apply(&mut restored_mixer, &legacy_mixer);
        assert_eq!(
            (restored_mixer.view.tab, restored_mixer.view.mixer_open),
            (Tab::Rack, true)
        );
        assert_eq!(restored_mixer.view.tree_folds, folds(false, false));
        assert_eq!((again.view.octave, again.view.scale), (-1, 75));
        assert!((again.view.split - 0.3).abs() < 1e-6, "the browser's split");
        assert!(
            (again.view.browser_width - 420.).abs() < 1e-3,
            "the browser's width"
        );
        assert_eq!(again.view.face_look, Presentation::Kontra);
        assert_eq!(
            (
                again.view.library_view,
                again.view.tiles,
                again.view.sort,
                again.view.library_filter,
            ),
            (
                LibraryView::Separated,
                Tiles::Cards,
                LibrarySort::MostPresets,
                LibraryFilter::Playable,
            )
        );
        // Legacy project states with `descending: true` and no `sort` field restore Z–A.
        let legacy = SavedView::read(r#"{"descending":true}"#);
        let mut restored = App::default();
        apply(&mut restored, &legacy);
        assert_eq!(restored.view.sort, LibrarySort::NameDesc);
        assert_eq!(restored.view.library_view, LibraryView::Unified);
        let mut waiting = saved.parts.clone();
        again.parts = vec![kontra_ui::app::Part::default()];
        parts(&mut again, &[0], &mut waiting);
        assert_eq!(waiting.len(), 1, "slot 3 has not loaded yet");
        parts(&mut again, &[3], &mut waiting);
        assert!(waiting.is_empty());
        assert_eq!(
            (again.parts[0].open, again.parts[0].tab, again.parts[0].look),
            (false, PartTab::Mapping, Some(Presentation::Kontra))
        );
    }

    /// Sessions saved with three looks (Original 0, Vector 1, KONTRA 2;
    /// a part's own look 1 + that) come back with Vector as KONTRA.
    #[test]
    fn a_session_saved_with_the_vector_or_kontra_look_loads_as_kontra() {
        let old = SavedView::read(
            r#"{"look":1,"parts":[{"part":0,"open":true,"tab":0,"look":2},{"part":1,"open":true,"tab":0,"look":3},{"part":2,"open":true,"tab":0,"look":1},{"part":3,"open":true,"tab":0,"look":0}]}"#,
        );
        let mut app = App::default();
        apply(&mut app, &old);
        assert_eq!(app.view.face_look, Presentation::Kontra, "Vector");
        app.parts = (0..4).map(|_| kontra_ui::app::Part::default()).collect();
        let mut waiting = old.parts.clone();
        parts(&mut app, &[0, 1, 2, 3], &mut waiting);
        let looks: Vec<_> = app.parts.iter().map(|p| p.look).collect();
        let (o, k) = (Presentation::Original, Presentation::Kontra);
        assert_eq!(looks, [Some(k), Some(k), Some(o), None]);
        // KONTRA saves where it was, so an older build reads it as KONTRA.
        let again = saved(&app, &[0, 1, 2, 3]);
        assert_eq!(again.look, 2);
        let own: Vec<_> = again.parts.iter().map(|p| p.look).collect();
        assert_eq!(own, [3, 3, 1, 0]);
    }

    #[test]
    fn workspace_selection_display_order_and_part_prefs_round_trip_and_migrate_legacy() {
        // Legacy tab=0 -> Perform, tab=1 -> Mix, tab=2 -> Health.
        for (json, expected_ws, expected_rail) in [
            (r#"{"tab":0}"#, Workspace::Perform, LeftRail::Browse),
            (
                r#"{"tab":1,"browser_hidden":true}"#,
                Workspace::Mix,
                LeftRail::None,
            ),
            (r#"{"tab":2}"#, Workspace::Health, LeftRail::Browse),
        ] {
            let mut app = App::default();
            apply(&mut app, &SavedView::read(json));
            assert_eq!(app.view.selection.workspace, expected_ws, "json={json}");
            assert_eq!(app.view.selection.left_rail, expected_rail, "json={json}");
        }

        // Modern SavedView round-trips active_slot, display_order, workspace,
        // left_rail, compare_parts, velocity, default_articulation, and articulation_order.
        let mut app = App::default();
        app.view.selection.workspace = Workspace::Edit;
        app.view.selection.left_rail = LeftRail::Parts;
        app.view.selection.active_slot = Some(2);
        app.view.selection.display_order = vec![2, 0];
        app.view.selection.compare_parts = true;
        app.parts = vec![
            kontra_ui::app::Part {
                slot: 0,
                velocity: 96,
                articulations_playable: true,
                articulations: vec![("Stacc".into(), Some(25)), ("Legato".into(), Some(24))],
                default_articulation: 1,
                ..Default::default()
            },
            kontra_ui::app::Part {
                slot: 2,
                velocity: 64,
                ..Default::default()
            },
        ];
        let encoded = saved(&app, &[0, 2]).write();
        let decoded = SavedView::read(&encoded);
        let mut restored = App::default();
        apply(&mut restored, &decoded);
        assert_eq!(restored.view.selection.workspace, Workspace::Edit);
        assert_eq!(restored.view.selection.left_rail, LeftRail::Parts);
        assert_eq!(restored.view.selection.active_slot, Some(2));
        assert_eq!(restored.view.selection.display_order, vec![2, 0]);
        assert!(restored.view.selection.compare_parts);

        restored.parts = vec![
            kontra_ui::app::Part {
                slot: 0,
                ..Default::default()
            },
            kontra_ui::app::Part {
                slot: 2,
                ..Default::default()
            },
        ];
        let mut waiting = decoded.parts.clone();
        let applied = parts(&mut restored, &[0, 2], &mut waiting);
        assert!(waiting.is_empty());
        assert_eq!(applied.len(), 2);
        assert_eq!(restored.parts[0].velocity, 96);
        assert_eq!(restored.parts[1].velocity, 64);
        assert_eq!(applied[0].default_articulation, Some(24));
        assert_eq!(applied[0].articulation_order, vec![25, 24]);
    }
}
