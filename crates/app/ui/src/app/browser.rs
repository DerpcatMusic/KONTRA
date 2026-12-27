//! The preset browser: libraries above (search, shelves, sort, filter,
//! unified/separated format view, grid/cards layout) and the selected
//! library's presets below, drilled into one folder at a time.

use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kontra_design::ui::{self, Plane, PressTone, TextSize, TextTone};
use kontra_design::{
    Icon, LookSet, Response, Tone, Type, a11y_button, activated, card_scrim, dim, edges, glyph,
    hhair, hstrip, htight, icon_button, palette, resolve_fill, tally, tinted, toggle_menu, vgroup,
    vhair, vtight,
};
use kontra_ui_model::{AssetRef, ImageMeta};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit_overlay::{
    Edge, MenuItem, MenuPlace, action_menu_at, context_menu, heading, item, separator, splitter,
};

use super::find::{self, found};
use super::{Action, App, Format, LibraryFilter, LibrarySort, LibraryView, Shelf, Tiles, tidy};
use crate::Pictures;
use crate::theme::{
    CONTROL, HAIR, MARK, MICRO, NOTCH, SIDEBAR, SMALL, SPACE, TEXT, TIGHT, ink, secondary, warning,
};
use morf_kit::container;

const SPLIT: f64 = 0.55;
const SPLIT_MIN: f64 = 0.14;
const SPLIT_MAX: f64 = 0.7;
const CARD: f64 = 4.;
const TILE: f64 = 2.;
const GRID_PAD: f32 = NOTCH;
const GRID_GAP: f32 = HAIR;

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

pub(super) fn view(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let t = app.look.kit();
    let escaping = ui.keys().iter().any(|k| k.key == Key::Escape)
        && app.view.menu.is_none()
        && app.view.sheet.is_none();
    let top = libraries(ui, &t, app, out);
    let bottom = presets(ui, &t, app, out);
    if escaping {
        let v = &mut app.view;
        if v.preset_search.is_empty() {
            v.search.clear();
        } else {
            v.preset_search.clear();
        }
    }
    let edge = split(ui, &t, app);
    let top = match (app.view.split > 0., column_height(ui)) {
        (true, _) | (false, None) => top.h(Len::Pct((shared(app.view.split) * 100.) as f32)),
        (false, Some(h)) => top
            .max_w(super::browser_width(&app.view, app.width))
            .max_h(h * SPLIT),
    }
    .shrink(0);
    col![top, edge, bottom.grow(1).min_h(0)]
        .h(Len::Pct(100.))
        .align(Align::Stretch)
        .id("browser-column")
}

fn column_height(ui: &Ui) -> Option<f64> {
    ui.rect("browser-column")
        .map(|r| f64::from(r.h))
        .filter(|&h| h > 0.)
}

fn shared(split: f64) -> f64 {
    if split > 0. {
        split.clamp(SPLIT_MIN, SPLIT_MAX)
    } else {
        SPLIT
    }
}

/// Draggable divider between libraries and presets; double-click resets.
fn split(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App) -> El {
    let id = "browser-split";
    let height = column_height(ui).unwrap_or(600.).max(1.) as f32;
    let at = if app.view.split <= 0. {
        ui.rect(id)
            .zip(ui.rect("browser-column"))
            .map_or(shared(app.view.split) as f32, |(edge, top)| {
                (edge.y - top.y) / height
            })
    } else {
        shared(app.view.split) as f32
    };
    let lo = ((1.0 - SPLIT_MAX) as f32) * height;
    let hi = ((1.0 - SPLIT_MIN) as f32) * height;
    let default_below = ((1.0 - SPLIT) as f32) * height;
    let before = ((1.0 - at) * height).clamp(lo, hi);
    let mut below = before;
    let handle = splitter(id, &mut below, Edge::Bottom, lo..=hi)
        .default_size(default_below)
        .el(ui, t)
        .tip("Drag to share out the height, double-click to reset");
    if ui.double_click(id) {
        app.view.split = 0.0;
    } else if (below - before).abs() > 0.01 {
        app.view.split = 1.0 - f64::from(below) / f64::from(height);
    }
    handle
}

/// `text` with the words of `query` highlighted.
fn marked(text: &str, query: &str, size: f64, ink_fill: Fill) -> El {
    let base_color = resolve_fill(&ink_fill);
    let hit_color = palette(LookSet::Kontra).hit;
    let piece = |s: &str, hit: bool| {
        let t = tinted(s, Type::Label, if hit { hit_color } else { base_color })
            .text_size(size)
            .lines(1)
            .shrink(0);
        if hit {
            t.axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
        } else {
            t
        }
    };
    let mut pieces = Vec::new();
    let mut at = 0;
    for Range { start, end } in find::hits(text, query) {
        if let Some(s) = text.get(at..start).filter(|s| !s.is_empty()) {
            pieces.push(piece(s, false));
        }
        if let Some(s) = text.get(start..end) {
            pieces.push(piece(s, true));
        }
        at = end;
    }
    if pieces.is_empty() {
        return tinted(text, Type::Label, base_color)
            .text_size(size)
            .lines(1)
            .min_w(0);
    }
    if let Some(s) = text.get(at..).filter(|s| !s.is_empty()) {
        pieces.push(piece(s, false).shrink(1).min_w(0));
    }
    row(pieces).align(Align::Center).min_w(0).clip()
}

/// Keeps the row at `top`, `h` tall, in view of scroll area `list`.
fn follow(ui: &mut Ui, list: &str, top: f64, h: f64) {
    let Some(shown) = ui.rect(list).map(|r| f64::from(r.h)) else {
        return;
    };
    let at = f64::from(ui.scroll_y(list));
    let y = if top < at {
        top
    } else if top + h > at + shown {
        top + h - shown
    } else {
        return;
    };
    ui.set_scroll_y(list, y.max(0.) as f32);
}

fn hash_key<T: Hash>(v: &T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn focused_keys<'a>(ui: &'a Ui, id: &str) -> &'a [KeyPress] {
    if ui.focused(id) { ui.keys() } else { &[] }
}

fn typed_on(ui: &Ui, id: &str) -> String {
    focused_keys(ui, id)
        .iter()
        .filter(|k| !k.mods.ctrl && !k.mods.alt && !k.mods.meta)
        .filter_map(|k| match k.key {
            Key::Char(c) if !c.is_control() => Some(c),
            _ => None,
        })
        .collect()
}

fn type_into(ui: &mut Ui, field_id: &str, search: &mut String, typed: &str) {
    if !typed.is_empty() {
        search.push_str(typed);
        ui.focus(field_id);
    }
}

fn in_scope(library: &super::Library, view: LibraryView, format: Format) -> bool {
    view == LibraryView::Unified || library.format == format
}

fn passes_filter(library: &super::Library, filter: LibraryFilter) -> bool {
    match filter {
        LibraryFilter::All => true,
        LibraryFilter::Playable => {
            !library.protection.is_protected() && !library.presets.is_empty()
        }
        LibraryFilter::HasSnapshots => !library.recalls.is_empty(),
        LibraryFilter::Locked => library.protection.is_protected(),
    }
}

const fn format_tag(format: Format) -> &'static str {
    format.tag()
}

#[derive(Clone, Debug)]
pub(super) enum BrowserContextTarget {
    Library(usize),
    Folder {
        library: usize,
        crumbs: Vec<String>,
        disk_path: Option<String>,
    },
    Preset {
        library: usize,
        preset: usize,
    },
}

#[derive(Default)]
struct BrowserContextState {
    open: bool,
    pos: Point,
    target: Option<BrowserContextTarget>,
}

#[derive(Clone, Debug)]
enum BrowserCtxAction {
    Reveal(String),
    StarLibrary(usize, bool),
    Locate(usize),
    OpenFolder(usize, Vec<String>),
    LoadPreset(usize, usize),
    StarPreset(usize, usize, bool),
}

pub(super) fn open_browser_context_menu(ui: &mut Ui, target: BrowserContextTarget) {
    let pos = ui
        .last_pointer()
        .map_or(Point::new(0.0, 0.0), |p| Point::new(p.x, p.y));
    let state = ui.local::<BrowserContextState>("browser-ctx-state");
    state.open = true;
    state.pos = pos;
    state.target = Some(target);
}

pub(super) fn preset_disk_path(library: &super::Library, preset: usize) -> Option<String> {
    if let Some(full) = library.preset_paths.get(preset).filter(|s| !s.is_empty()) {
        return Some(full.clone());
    }
    let rel = library.presets.get(preset)?;
    if library.dir.is_empty() {
        (!rel.is_empty()).then(|| rel.clone())
    } else {
        Some(
            std::path::Path::new(&library.dir)
                .join(rel)
                .display()
                .to_string(),
        )
    }
}

pub(super) fn folder_disk_path(
    library: &super::Library,
    crumbs: &[String],
    shown: &[tidy::Shown],
) -> Option<String> {
    let leaf = crumbs.last().map(String::as_str);
    if let Some(first_path) = shown
        .iter()
        .enumerate()
        .find(|(_, s)| s.crumbs.starts_with(crumbs))
        .and_then(|(idx, _)| preset_disk_path(library, idx))
    {
        let lib_dir = std::path::Path::new(&library.dir);
        let parent = std::path::Path::new(&first_path).parent();
        if let (Some(parent), Some(want)) = (parent, leaf) {
            let mut cur = Some(parent);
            while let Some(dir) = cur {
                if dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(want))
                {
                    return Some(dir.display().to_string());
                }
                if !library.dir.is_empty() && dir == lib_dir {
                    break;
                }
                cur = dir.parent();
            }
            return Some(parent.display().to_string());
        }
    }
    if !library.dir.is_empty() {
        let joined = crumbs.iter().fold(
            std::path::Path::new(&library.dir).to_path_buf(),
            |acc, seg| acc.join(seg),
        );
        return Some(joined.display().to_string());
    }
    None
}

/// Renders the unclipped right-click context menu for browser libraries, folders, and presets.
pub(super) fn context_menu_overlay(
    ui: &mut Ui,
    app: &mut App,
    out: &mut Vec<Action>,
) -> Option<El> {
    let (mut open, pos, target) = {
        let state = ui.local::<BrowserContextState>("browser-ctx-state");
        if !state.open {
            return None;
        }
        (state.open, state.pos, state.target.clone())
    };
    let target = target?;
    let loading = app.loading.is_some();
    let into = focused(&app.parts);
    let items: Vec<MenuItem<BrowserCtxAction>> = match &target {
        BrowserContextTarget::Library(lib_idx) => {
            let Some(l) = app.libraries.get(*lib_idx) else {
                ui.local::<BrowserContextState>("browser-ctx-state").open = false;
                return None;
            };
            let mut rows = vec![heading(tidy::library(&l.name))];
            if !l.dir.is_empty() {
                rows.push(item(
                    "Open File Location",
                    BrowserCtxAction::Reveal(l.dir.clone()),
                ));
            }
            rows.push(item(
                if l.starred {
                    "Unstar Library"
                } else {
                    "Star Library"
                },
                BrowserCtxAction::StarLibrary(*lib_idx, !l.starred),
            ));
            if l.offline.is_some() {
                rows.push(separator());
                rows.push(item("Locate\u{2026}", BrowserCtxAction::Locate(*lib_idx)));
            }
            rows
        }
        BrowserContextTarget::Folder {
            library,
            crumbs,
            disk_path,
        } => {
            let title = crumbs
                .last()
                .cloned()
                .unwrap_or_else(|| "Folder".to_owned());
            let mut rows = vec![
                heading(title),
                item(
                    "Open Folder",
                    BrowserCtxAction::OpenFolder(*library, crumbs.clone()),
                ),
            ];
            if let Some(path) = disk_path.as_ref().filter(|p| !p.is_empty()) {
                rows.push(item(
                    "Open Folder Location",
                    BrowserCtxAction::Reveal(path.clone()),
                ));
            }
            rows
        }
        BrowserContextTarget::Preset { library, preset } => {
            let Some(l) = app.libraries.get(*library) else {
                ui.local::<BrowserContextState>("browser-ctx-state").open = false;
                return None;
            };
            let Some(raw) = l.presets.get(*preset) else {
                ui.local::<BrowserContextState>("browser-ctx-state").open = false;
                return None;
            };
            let title = clean_patch_name(tidy::name(&l.name, raw));
            let fav = l.favorites.contains(preset);
            let mut rows = vec![
                heading(title),
                item(
                    "Load Preset",
                    BrowserCtxAction::LoadPreset(*library, *preset),
                )
                .disabled(loading),
                item(
                    if fav { "Unstar Preset" } else { "Star Preset" },
                    BrowserCtxAction::StarPreset(*library, *preset, !fav),
                ),
            ];
            if let Some(path) = preset_disk_path(l, *preset) {
                rows.push(separator());
                rows.push(item("Open File Location", BrowserCtxAction::Reveal(path)));
            }
            rows
        }
    };
    let t = app.look.kit();
    let (el, picked) = context_menu(ui, &ui::menu(&t), "browser-ctx-menu", pos, &mut open, items);
    if let Some(action) = picked {
        match action {
            BrowserCtxAction::Reveal(path) => out.push(Action::RevealPath(path)),
            BrowserCtxAction::StarLibrary(lib_idx, on) => {
                if let Some(l) = app.libraries.get_mut(lib_idx) {
                    l.starred = on;
                }
                out.push(Action::Star(lib_idx, on));
            }
            BrowserCtxAction::Locate(lib_idx) => out.push(Action::Locate(lib_idx)),
            BrowserCtxAction::OpenFolder(lib_idx, crumbs) => {
                app.view.library = Some(lib_idx);
                app.view.folder = crumbs;
                app.view.preset_search.clear();
            }
            BrowserCtxAction::LoadPreset(lib_idx, preset_idx) => {
                if !loading {
                    app.view.picked = Some((lib_idx, preset_idx));
                    out.push(Action::Load {
                        library: lib_idx,
                        preset: preset_idx,
                        into,
                    });
                }
            }
            BrowserCtxAction::StarPreset(lib_idx, preset_idx, on) => {
                if let Some(l) = app.libraries.get_mut(lib_idx) {
                    l.favorites.retain(|&f| f != preset_idx);
                    if on {
                        l.favorites.push(preset_idx);
                    }
                }
                out.push(Action::StarPreset(lib_idx, preset_idx, on));
            }
        }
    }
    let state = ui.local::<BrowserContextState>("browser-ctx-state");
    state.open = open;
    if !open {
        state.target = None;
        return None;
    }
    Some(ui::frame_menu(&t, el))
}

fn count_badge(n: usize) -> El {
    tally(n.to_string(), "", Tone::Dim).text_size(MICRO)
}

#[allow(clippy::too_many_arguments)]
fn shelf_chip(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    id: &str,
    icon: Option<Icon>,
    label_text: &str,
    count: Option<usize>,
    active: bool,
    tip: String,
) -> (El, bool) {
    let changed = activated(ui, id);
    let tint = if active { ink() } else { secondary() };
    let mut parts = Vec::new();
    if let Some(ic) = icon {
        parts.push(glyph(ic, SMALL, tint, active));
    }
    if !label_text.is_empty() {
        parts.push(ui::text(
            t,
            label_text,
            TextSize::Caption,
            if active {
                TextTone::Primary
            } else {
                TextTone::Secondary
            },
        ));
    }
    parts.extend(count.map(count_badge));
    let inner = row![htight(parts)]
        .align(Align::Center)
        .justify(Justify::Center)
        .pad((TIGHT * 1.5, 0.0))
        .h(CONTROL)
        .shrink(0);
    let el = if active {
        ui::region(t, Plane::Control, inner)
    } else if ui.hovered(id) {
        ui::region(t, Plane::Panel, inner)
    } else {
        inner
    }
    .cursor(Cursor::Pointer)
    .control(a11y_button(tip.clone()))
    .tip(tip)
    .id(id.to_owned());
    (el, changed)
}

fn format_chip(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    id: &str,
    label_text: &str,
    count: Option<usize>,
    current: bool,
) -> (El, bool) {
    let hit = activated(ui, id);
    let mut parts = vec![ui::text(
        t,
        label_text,
        TextSize::Caption,
        if current {
            TextTone::Primary
        } else {
            TextTone::Secondary
        },
    )];
    parts.extend(count.map(count_badge));
    let named = count.map_or_else(|| label_text.to_owned(), |n| format!("{label_text} ({n})"));
    let body = htight(parts).pad((TIGHT * 1.5, NOTCH)).shrink(0);
    let el = if current {
        ui::region(t, Plane::Control, body)
    } else if ui.hovered(id) {
        ui::region(t, Plane::Panel, body)
    } else {
        body
    }
    .cursor(Cursor::Pointer)
    .control(a11y_button(named))
    .id(id.to_owned());
    (el, hit)
}

fn framed_sectioned_menu(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    open: &mut Option<String>,
    id: &str,
    (ic, tip): (Icon, &str),
    sections: &[(&str, &[&str], usize)],
    active: bool,
) -> Response<Option<(usize, usize)>> {
    let hit = activated(ui, id);
    let is_open = toggle_menu(open, id, hit);
    let trigger = icon_button(
        ui,
        id,
        ic,
        if is_open { "" } else { tip },
        active || is_open,
    )
    .el;
    if !is_open {
        return Response {
            changed: None,
            el: trigger,
        };
    }
    let mut rows = Vec::new();
    for (section_idx, &(title, items, selected)) in sections.iter().enumerate() {
        if !title.is_empty() {
            rows.push(heading(title));
        }
        for (i, name) in items.iter().enumerate() {
            rows.push(item(*name, (section_idx, i)).selected(selected == i));
        }
    }
    let mut shown = true;
    let place = MenuPlace::default().max_height(TEXT * 24.0);
    let (menu_el, changed) = action_menu_at(ui, &ui::menu(t), id, place, &mut shown, rows);
    if !shown {
        *open = None;
    }
    let menu_el = ui::frame_menu(t, menu_el);
    Response {
        changed,
        el: stack![trigger, menu_el].shrink(0),
    }
}

fn libraries(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App, out: &mut Vec<Action>) -> El {
    let scope = |l: &super::Library| in_scope(l, app.view.library_view, app.view.format);
    let total_in_scope = app.libraries.iter().filter(|l| scope(l)).count();
    let starred_count: usize = app
        .libraries
        .iter()
        .filter(|l| scope(l))
        .map(|l| usize::from(l.starred) + l.favorites.len())
        .sum();
    let recent_count = app
        .recent
        .iter()
        .filter(|&&(lib, _)| app.libraries.get(lib).is_some_and(scope))
        .count();

    let v = &mut app.view;
    let search = super::search_entry(ui, t, "search", "Search libraries", &mut v.search);
    let folders_btn = icon_button(
        ui,
        "browser-add",
        Icon::Folder,
        "Library Folders\u{2026}",
        false,
    );
    let scanning = app.scan.clone();
    let rescan = icon_button(
        ui,
        "browser-scan-machine",
        Icon::Scan,
        if scanning.is_some() {
            "Stop rescanning"
        } else {
            "Rescan library folders"
        },
        scanning.is_some(),
    );
    if rescan.changed {
        out.push(if scanning.is_some() {
            Action::CancelScan
        } else {
            Action::Refresh
        });
    }
    let hide = icon_button(ui, "browser-hide", Icon::Left, "Hide the browser", false);
    if hide.changed {
        v.browser_hidden = true;
    }

    let mut shelf_row = Vec::with_capacity(6);
    for (shelf, id, icon, lbl, tip_name, count, toggle) in [
        (
            Shelf::All,
            "shelf-All",
            None,
            "All",
            "All libraries",
            total_in_scope,
            false,
        ),
        (
            Shelf::Favorites,
            "shelf-Favorites",
            Some(Icon::Star),
            "",
            "Favorites",
            starred_count,
            true,
        ),
        (
            Shelf::Recent,
            "shelf-Recent",
            Some(Icon::Clock),
            "",
            "Recent",
            recent_count,
            true,
        ),
    ] {
        let (chip, hit) = shelf_chip(
            ui,
            t,
            id,
            icon,
            lbl,
            (count > 0).then_some(count),
            v.shelf == shelf,
            format!("{tip_name} ({count})"),
        );
        if hit {
            v.shelf = if toggle && v.shelf == shelf {
                Shelf::All
            } else {
                shelf
            };
        }
        shelf_row.push(chip);
    }

    let sort_idx = SORTS.iter().position(|&s| s == v.sort).unwrap_or(0);
    let filter_idx = FILTERS
        .iter()
        .position(|&f| f == v.library_filter)
        .unwrap_or(0);
    let options = framed_sectioned_menu(
        ui,
        t,
        &mut v.menu,
        "filter",
        (Icon::Filter, "Sort and filter libraries"),
        &[
            (
                "Sort by",
                &["Name A–Z", "Name Z–A", "Most presets", "Favorites first"],
                sort_idx,
            ),
            (
                "Show",
                &[
                    "All libraries",
                    "Playable only",
                    "Has snapshots",
                    "Locked only",
                ],
                filter_idx,
            ),
        ],
        v.sort != LibrarySort::NameAsc || v.library_filter != LibraryFilter::All,
    );
    match options.changed {
        Some((0, i)) => v.sort = SORTS.get(i).copied().unwrap_or_default(),
        Some((_, i)) => v.library_filter = FILTERS.get(i).copied().unwrap_or_default(),
        None => {}
    }

    let (tile_icon, tile_lit, tile_tip, next_tiles) = match v.tiles {
        Tiles::Compact => (
            Icon::Unified,
            true,
            "Compact rack · click for 2-column grid",
            Tiles::Grid,
        ),
        Tiles::Grid => (
            Icon::Grid,
            false,
            "2-column grid · click for large cards",
            Tiles::Cards,
        ),
        Tiles::Cards => (
            Icon::Cards,
            false,
            "Large cards · click for compact rack",
            Tiles::Compact,
        ),
    };
    let tiles = icon_button(ui, "browser-tiles", tile_icon, tile_tip, tile_lit);
    if tiles.changed {
        v.tiles = next_tiles;
    }
    shelf_row.extend([spacer(), options.el]);

    let present_formats: Vec<(Format, usize)> = Format::ALL
        .into_iter()
        .filter_map(|format| {
            let count = app.libraries.iter().filter(|l| l.format == format).count();
            let keep =
                count > 0 || (v.library_view == LibraryView::Separated && v.format == format);
            keep.then_some((format, count))
        })
        .collect();
    let format_bar =
        (present_formats.len() > 1 || v.library_view == LibraryView::Separated).then(|| {
            let unified = v.library_view == LibraryView::Unified;
            let (all, hit) = format_chip(ui, t, "format-All", "All", None, unified);
            if hit {
                v.library_view = LibraryView::Unified;
            }
            let mut chips = vec![all];
            for (format, count) in present_formats {
                let lbl = format.label();
                let current = !unified && v.format == format;
                let (chip, hit) =
                    format_chip(ui, t, &format!("format-{lbl}"), lbl, Some(count), current);
                if hit && !current {
                    (v.library_view, v.format, v.library) = (LibraryView::Separated, format, None);
                }
                chips.push(chip);
            }
            container::strip(t, chips)
        });

    let scan_banner = app
        .scan_summary
        .as_ref()
        .filter(|s| app.view.dismissed_scan_summary != Some(s.id))
        .map(|summary| {
            let dismiss = icon_button(
                ui,
                "scan-summary-dismiss",
                Icon::Close,
                "Dismiss scan summary",
                false,
            );
            let banner_id = summary.id;
            let text = summary.format_banner();
            (dismiss, banner_id, text)
        })
        .map(|(dismiss, banner_id, text)| {
            if dismiss.changed {
                app.view.dismissed_scan_summary = Some(banner_id);
            }
            ui::region(
                t,
                Plane::Panel,
                htight([
                    ui::text(t, text.clone(), TextSize::Caption, TextTone::Secondary)
                        .grow(1)
                        .tip(text),
                    dismiss.el,
                ])
                .pad(edges(0., SPACE, 0., SPACE))
                .h(CONTROL),
            )
            .id("scan-summary-banner")
        });

    let list = match app.view.shelf {
        Shelf::Recent => recent(ui, t, app, out),
        Shelf::Favorites => favorites_view(ui, t, app, out),
        Shelf::All if app.libraries.is_empty() && app.scan.is_none() => empty(ui, t, app, out),
        Shelf::All => libraries_grid(ui, t, app),
    };
    if folders_btn.changed {
        app.shell.settings.active_tab = 1;
        app.shell.open(morf_kit_shell::ShellModal::Settings);
        out.push(Action::OpenLibrarySettings);
    }
    let progress = scanning
        .as_ref()
        .map(|s| scan_progress_strip(ui, t, s, "scan-cancel", out));
    let mut head_rows = vec![
        htight([
            search.el.grow(1).min_w(0),
            folders_btn.el,
            rescan.el,
            tiles.el,
            hide.el,
        ]),
        htight(shelf_row),
    ];
    if let Some(bar) = format_bar {
        head_rows.push(bar);
    }
    let head = vtight(head_rows)
        .pad(edges(SPACE, SPACE, TIGHT, SPACE))
        .shrink(0);
    let mut banners = Vec::new();
    if let Some(prog) = progress {
        banners.push(prog);
    }
    if let Some(banner) = scan_banner {
        banners.push(banner);
    }
    col![
        head,
        col(banners).align(Align::Stretch).shrink(0),
        list.grow(1).min_h(0),
    ]
    .align(Align::Stretch)
}

fn scan_line(s: &super::ScanProgress) -> (String, String) {
    let grouped = |n: usize| {
        let d = n.to_string();
        let mut out = String::with_capacity(d.len() + d.len() / 3);
        for (i, c) in d.chars().enumerate() {
            if i > 0 && (d.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out
    };
    let place: Vec<&str> = [
        if s.machine {
            "Auto-detecting"
        } else {
            "Scanning"
        },
        &s.folder,
    ]
    .into_iter()
    .filter(|p| !p.is_empty())
    .collect();
    (
        format!("{}\u{2026}", place.join(" ")),
        format!(
            "{} files \u{b7} {} libraries",
            grouped(s.files),
            grouped(s.found)
        ),
    )
}

/// Shared inline scan progress strip with a Cancel button (used in Browser and Settings → Library).
pub(super) fn scan_progress_strip(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    s: &super::ScanProgress,
    cancel_id: &str,
    out: &mut Vec<Action>,
) -> El {
    let cancel = ui::press(ui, t, cancel_id, None, "Cancel", PressTone::Quiet);
    if cancel.changed {
        out.push(Action::CancelScan);
    }
    let (place, counts) = scan_line(s);
    ui::region(
        t,
        Plane::Panel,
        hstrip([
            col![
                ui::text(t, place, TextSize::Caption, TextTone::Primary),
                ui::text(t, counts, TextSize::Caption, TextTone::Secondary),
            ]
            .align(Align::Start)
            .min_w(0)
            .grow(1)
            .id("scan-progress"),
            cancel.el.shrink(0),
        ])
        .pad((SPACE, TIGHT)),
    )
}

fn format_count_badge(t: &morf_kit::Tokens, format: Format, libs: usize, patches: usize) -> El {
    let tip = format!(
        "{}: {} {} \u{b7} {} {}",
        format.label(),
        libs,
        if libs == 1 { "library" } else { "libraries" },
        patches,
        if patches == 1 { "patch" } else { "patches" },
    );
    ui::region(
        t,
        Plane::Control,
        ui::text(
            t,
            format!("{} {libs}", format.folder_tag()),
            TextSize::Caption,
            TextTone::Primary,
        )
        .pad((TIGHT, NOTCH * 0.5)),
    )
    .shrink(0)
    .tip(tip)
}

/// Structured library folder row:
/// - Line 1: leaf folder name, optional `auto` tag, compact inline format badges
///   (`NK 11`, `UVI 4`, `SFZ 12`, `AMP 3`, `TT 1`), structured `libs · patches`
///   or health badge (`Missing` / `No access` / `0 libraries`), and right-side controls.
/// - Line 2: full path muted (with tooltip).
/// - Line 3 (optional): actionable hint (Flatpak override / mount permissions).
pub(super) fn scan_folder(
    t: &morf_kit::Tokens,
    f: &super::LibraryFolder,
    control: Option<El>,
) -> El {
    let mut header_items = vec![
        ui::text(t, f.leaf_name(), TextSize::Body, TextTone::Primary)
            .tip(f.path.clone())
            .shrink(1),
    ];
    if f.auto {
        header_items.push(
            ui::text(t, "auto", TextSize::Caption, TextTone::Secondary)
                .shrink(0)
                .tip("Auto-detected folder; remove to hide"),
        );
    }
    for &(fmt, libs, patches) in f.formats.iter().take(5) {
        if libs > 0 {
            header_items.push(format_count_badge(t, fmt, libs, patches));
        }
    }
    match f.effective_health() {
        super::FolderHealth::Missing => {
            header_items.push(
                htight([
                    glyph(Icon::Warning, SMALL, Fill::from(warning()), false).shrink(0),
                    ui::text(t, "Missing", TextSize::Caption, TextTone::Warning).shrink(0),
                ])
                .shrink(0),
            );
        }
        super::FolderHealth::PermissionDenied => {
            header_items.push(
                htight([
                    glyph(Icon::Warning, SMALL, Fill::from(warning()), false).shrink(0),
                    ui::text(t, "No access", TextSize::Caption, TextTone::Warning).shrink(0),
                ])
                .shrink(0),
            );
        }
        super::FolderHealth::Error(err) => {
            header_items.push(
                htight([
                    glyph(Icon::Warning, SMALL, Fill::from(warning()), false).shrink(0),
                    ui::text(t, "Error", TextSize::Caption, TextTone::Warning).shrink(0),
                ])
                .tip(err)
                .shrink(0),
            );
        }
        super::FolderHealth::Empty => {
            header_items
                .push(ui::text(t, "0 libraries", TextSize::Caption, TextTone::Secondary).shrink(0));
        }
        super::FolderHealth::Ok => {
            if f.libraries > 0 {
                let lib_word = if f.libraries == 1 { "lib" } else { "libs" };
                let patch_word = if f.patches == 1 { "patch" } else { "patches" };
                let counts = if f.patches > 0 {
                    format!(
                        "{} {lib_word} \u{b7} {} {patch_word}",
                        f.libraries, f.patches
                    )
                } else {
                    format!("{} {lib_word}", f.libraries)
                };
                header_items
                    .push(ui::text(t, counts, TextSize::Caption, TextTone::Secondary).shrink(0));
            } else if !f.status.is_empty() {
                header_items.push(
                    ui::text(t, f.status.clone(), TextSize::Caption, TextTone::Secondary).min_w(0),
                );
            }
        }
    }

    let left = container::strip(t, header_items)
        .align(Align::Center)
        .min_w(0)
        .grow(1);
    let mut top = vec![left];
    top.extend(control.map(|c| c.shrink(0)));

    let mut lines = vec![htight(top).align(Align::Center).min_w(0).w(Len::Pct(100.))];
    lines.push(
        ui::text(t, f.path.clone(), TextSize::Caption, TextTone::Secondary)
            .w(Len::Pct(100.))
            .tip(f.path.clone()),
    );
    if let Some(hint) = &f.hint {
        lines.push(dim(hint.clone()).wrap_text().w(Len::Pct(100.)).min_w(0));
    }
    vtight(lines).min_w(0).w(Len::Pct(100.))
}

fn empty(ui: &mut Ui, t: &morf_kit::Tokens, app: &App, out: &mut Vec<Action>) -> El {
    let detect = ui::press(
        ui,
        t,
        "empty-scan-machine",
        None,
        "Auto-Detect Folders",
        PressTone::Primary,
    );
    if detect.changed {
        out.push(Action::AutoDetectFolders);
    }
    let add = ui::press(
        ui,
        t,
        "empty-add-folder",
        None,
        "Add Folder\u{2026}",
        PressTone::Quiet,
    );
    if add.changed {
        out.push(Action::AddFolder);
    }
    let said = if app.folders.is_empty() {
        "No libraries yet. Auto-detect installed library folders, or add a folder."
    } else {
        "No libraries found in these folders:"
    };
    let mut rows = vec![dim(said).wrap_text().w(Len::Pct(100.)).min_w(0)];
    if !app.folders.is_empty() {
        let mut folder_items = Vec::with_capacity(app.folders.len());
        for (n, f) in app.folders.iter().enumerate() {
            let change = ui::press(
                ui,
                t,
                format!("empty-folder-replace-{n}"),
                None,
                "Change\u{2026}",
                PressTone::Quiet,
            );
            if change.changed {
                out.push(Action::ReplaceFolder(n));
            }
            let remove = ui::press(
                ui,
                t,
                format!("empty-folder-remove-{n}"),
                Some(Icon::Close),
                if f.auto {
                    "Hide this auto-detected folder"
                } else {
                    "Remove this folder"
                },
                PressTone::Quiet,
            );
            if remove.changed {
                out.push(Action::RemoveFolder(n));
            }
            let controls = htight([change.el, remove.el]).shrink(0);
            folder_items.push(ui::region(
                t,
                Plane::Panel,
                scan_folder(t, f, Some(controls)).pad((SPACE, TIGHT)),
            ));
        }
        rows.push(ui::region(
            t,
            Plane::Well,
            vhair(folder_items).align(Align::Stretch).pad(TIGHT),
        ));
    }
    rows.push(hstrip([detect.el, add.el]));
    vgroup(rows)
        .pad(SPACE * 2.)
        .w(Len::Pct(100.))
        .scroll()
        .id("library-empty")
        .min_h(0)
}

fn empty_libraries(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App, label_text: &str) -> El {
    let filtered = !app.view.search.trim().is_empty()
        || app.view.library_filter != LibraryFilter::All
        || app.view.shelf != Shelf::All;
    let mut items = vec![ui::text(
        t,
        label_text,
        TextSize::Caption,
        TextTone::Secondary,
    )];
    if filtered {
        let reset = ui::press(
            ui,
            t,
            "browser-clear-filters",
            None,
            "Clear filters",
            PressTone::Quiet,
        );
        if reset.changed {
            app.view.search.clear();
            app.view.library_filter = LibraryFilter::All;
            app.view.shelf = Shelf::All;
        }
        items.push(reset.el);
    }
    vgroup(items).align(Align::Start).pad(SPACE * 2.)
}

fn has_multiple_formats(libraries: &[super::Library]) -> bool {
    libraries
        .first()
        .is_some_and(|first| libraries.iter().any(|l| l.format != first.format))
}

struct ShownLibrary<'a> {
    index: usize,
    library: &'a super::Library,
    name_score: Option<usize>,
    preset_hits: Option<usize>,
}

#[derive(Default)]
struct LibOrderCache {
    key: u64,
    items: Vec<(usize, Option<usize>)>,
}

fn lib_order_key(
    libraries: &[super::Library],
    library_view: LibraryView,
    format: Format,
    filter: LibraryFilter,
    sort: LibrarySort,
    starred_only: bool,
    query: &str,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (
        libraries.len(),
        library_view as u8,
        format as u8,
        filter as u8,
        sort as u8,
        starred_only,
        query,
    )
        .hash(&mut h);
    for l in libraries {
        (
            l.name.as_str(),
            l.format as u8,
            l.starred,
            l.presets.len(),
            !l.recalls.is_empty(),
            l.protection.is_protected(),
        )
            .hash(&mut h);
    }
    h.finish()
}

fn browser_memo_id(tag: &str, index: usize) -> u64 {
    hash_key(&(tag, index))
}

fn match_library<'a>(
    index: usize,
    library: &'a super::Library,
    query: &str,
) -> Option<ShownLibrary<'a>> {
    if query.is_empty() {
        return Some(ShownLibrary {
            index,
            library,
            name_score: None,
            preset_hits: None,
        });
    }
    if let Some(score) = find::score(
        &[tidy::library(&library.name), library.name.as_str()],
        query,
    ) {
        return Some(ShownLibrary {
            index,
            library,
            name_score: Some(score),
            preset_hits: None,
        });
    }
    let hits = library
        .presets
        .iter()
        .filter(|p| found(&[p.as_str()], query))
        .count();
    (hits > 0).then_some(ShownLibrary {
        index,
        library,
        name_score: None,
        preset_hits: Some(hits),
    })
}

fn libraries_grid(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App) -> El {
    let Some((content, order_key)) = library_grid_content(ui, t, app, false) else {
        let msg = if app.libraries.is_empty() {
            "No libraries yet"
        } else {
            "Nothing matches"
        };
        return empty_libraries(ui, t, app, msg);
    };
    col![content]
        .scroll()
        .scroll_key(order_key)
        .id("library-list")
        .min_h(0)
        .w(Len::Pct(100.))
}

fn favorites_view(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App, out: &mut Vec<Action>) -> El {
    let libs = library_grid_content(ui, t, app, true);
    let fav_presets = favorites(ui, t, app, out);
    if libs.is_none() && fav_presets.is_empty() {
        let msg = if app.view.search.trim().is_empty() {
            "Nothing starred yet"
        } else {
            "No matching favorites"
        };
        return empty_libraries(ui, t, app, msg);
    }
    let scroll_key = libs
        .as_ref()
        .map_or(0u64, |(_, k)| *k)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (fav_presets.len() as u64);
    let mut parts: Vec<El> = libs.into_iter().map(|(el, _)| el).collect();
    if !fav_presets.is_empty() {
        if !parts.is_empty() {
            parts.push(morf_kit::rule(t));
        }
        parts.extend(fav_presets);
    }
    vhair(parts)
        .scroll()
        .scroll_key(scroll_key)
        .id("library-list")
        .min_h(0)
        .w(Len::Pct(100.))
}

fn library_grid_content(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    starred_only: bool,
) -> Option<(El, u64)> {
    let show_format_badge =
        app.view.library_view == LibraryView::Unified && has_multiple_formats(&app.libraries);
    let query = app.view.search.trim().to_owned();
    let (library_view, format, filter, sort, tiles_mode, chosen_lib) = (
        app.view.library_view,
        app.view.format,
        app.view.library_filter,
        app.view.sort,
        app.view.tiles,
        app.view.library,
    );

    let order_key = lib_order_key(
        &app.libraries,
        library_view,
        format,
        filter,
        sort,
        starred_only,
        &query,
    );
    let ordered: Vec<(usize, Option<usize>)> = {
        let cache = ui.local::<LibOrderCache>("library-order-cache");
        if cache.key != order_key {
            let mut matched: Vec<(ShownLibrary<'_>, String)> = app
                .libraries
                .iter()
                .enumerate()
                .filter(|(_, l)| {
                    in_scope(l, library_view, format)
                        && (!starred_only || l.starred)
                        && passes_filter(l, filter)
                })
                .filter_map(|(i, l)| {
                    let s = match_library(i, l, &query)?;
                    Some((s, tidy::library(&l.name).to_lowercase()))
                })
                .collect();
            matched.sort_by(|(a, a_lo), (b, b_lo)| {
                let base = match sort {
                    LibrarySort::NameAsc => a_lo.cmp(b_lo),
                    LibrarySort::NameDesc => b_lo.cmp(a_lo),
                    LibrarySort::MostPresets => b
                        .library
                        .presets
                        .len()
                        .cmp(&a.library.presets.len())
                        .then_with(|| a_lo.cmp(b_lo)),
                    LibrarySort::FavoritesFirst => b
                        .library
                        .starred
                        .cmp(&a.library.starred)
                        .then_with(|| a_lo.cmp(b_lo)),
                };
                if query.is_empty() {
                    return base;
                }
                match (a.name_score, b.name_score) {
                    (Some(sa), Some(sb)) => sb.cmp(&sa).then(base),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => b
                        .preset_hits
                        .unwrap_or(0)
                        .cmp(&a.preset_hits.unwrap_or(0))
                        .then(base),
                }
            });
            cache.key = order_key;
            cache.items = matched
                .into_iter()
                .map(|(s, _)| (s.index, s.preset_hits))
                .collect();
        }
        cache.items.clone()
    };
    if ordered.is_empty() {
        return None;
    }

    let list_w = super::browser_width(&app.view, app.width);
    // Rows run edge to edge; tiles keep a notch around them.
    let edge_pad = if tiles_mode == Tiles::Compact {
        0.
    } else {
        GRID_PAD
    };
    let (gap, pad) = (f64::from(GRID_GAP), f64::from(edge_pad));
    let inner_w = (list_w - 2. * pad).max(1.);
    let (per_row, cell_w, height) = match tiles_mode {
        Tiles::Compact => (1usize, inner_w, f64::from(cards::LIBRARY_ROW)),
        Tiles::Grid => {
            let fit = 2usize;
            let per_row = (((inner_w + gap) / (f64::from(SIDEBAR) / fit as f64 + gap)).floor()
                as usize)
                .max(fit);
            let cell_w = (inner_w - gap * (per_row.saturating_sub(1)) as f64) / per_row as f64;
            let height = (cell_w / TILE).max(f64::from(CONTROL) * 2.5);
            (per_row, cell_w, height)
        }
        Tiles::Cards => {
            let fit = 1usize;
            let per_row = (((inner_w + gap) / (f64::from(SIDEBAR) / fit as f64 + gap)).floor()
                as usize)
                .max(fit);
            let cell_w = (inner_w - gap * (per_row.saturating_sub(1)) as f64) / per_row as f64;
            let height = (cell_w / CARD).max(f64::from(CONTROL) * 2.5);
            (per_row, cell_w, height)
        }
    };

    let total_rows = ordered.len().div_ceil(per_row);
    let row_stride = height + gap;
    let total_h = (total_rows as f64 * row_stride - gap).max(0.0) + 2.0 * pad;
    let view_h = ui
        .rect("library-list")
        .map_or(600.0, |r| f64::from(r.h).max(height * 2.0));
    let scroll_y = f64::from(ui.scroll_y("library-list")).clamp(0.0, (total_h - view_h).max(0.0));
    let start_row = ((((scroll_y - pad).max(0.0)) / row_stride).floor() as usize).saturating_sub(2);
    let end_row = (start_row + (view_h / row_stride).ceil() as usize + 5).min(total_rows);
    let visible = ordered
        .get((start_row * per_row).min(ordered.len())..(end_row * per_row).min(ordered.len()))
        .unwrap_or(&[]);

    let mut picked = None;
    let mut focus = focused_keys(ui, "search")
        .iter()
        .any(|k| k.key == Key::Down)
        .then_some(0);
    let mut typed = String::new();
    let mut into_presets = false;
    let mut covers = app.covers.as_mut();
    let mut grid_cells = Vec::with_capacity(visible.len());

    for (off, &(n, preset_hits)) in visible.iter().enumerate() {
        let k = start_row * per_row + off;
        let Some(l) = app.libraries.get(n) else {
            continue;
        };
        let id = format!("library-{n}");
        let clicked = ui.clicked(id.as_str());
        let key_act = activated(ui, id.as_str()) && !clicked;
        if ui.clicked_with(id.as_str(), Button::Secondary) {
            picked = Some(n);
            open_browser_context_menu(ui, BrowserContextTarget::Library(n));
        }
        if clicked || key_act {
            picked = Some(n);
        }
        if key_act {
            into_presets = true;
        }
        for key in focused_keys(ui, id.as_str()) {
            match (key.key, tiles_mode) {
                (Key::Right, Tiles::Compact | Tiles::Cards) => {
                    (picked, into_presets) = (Some(n), true)
                }
                (Key::Right, Tiles::Grid) => focus = Some(k + 1),
                (Key::Left, Tiles::Grid) => focus = k.checked_sub(1),
                (Key::Down, _) => focus = Some(k + per_row),
                (Key::Up, _) => focus = k.checked_sub(per_row),
                _ => {}
            }
        }
        typed.push_str(&typed_on(ui, id.as_str()));

        let chosen = chosen_lib == Some(n);
        let hovered = ui.hovered(id.as_str());
        let image = covers
            .as_deref_mut()
            .and_then(|c| cover_thumb_art(c, n, &l.art));
        let count =
            preset_hits.map_or_else(|| l.presets.len().to_string(), |h| format!("{h} found"));
        let name = tidy::library(&l.name);
        let format_badge = show_format_badge.then(|| format_tag(l.format));
        let card_key = hash_key(&(
            tiles_mode as u8,
            name,
            count.as_str(),
            format_badge,
            l.protection.is_protected(),
            image.as_ref().map(|img| img.id()),
            chosen,
            height.to_bits(),
            cell_w.to_bits(),
            query.as_str(),
        ));
        let mut el = ui.memo(
            browser_memo_id("library-card", n),
            card_key,
            |_| match tiles_mode {
                Tiles::Compact => compact_library_row(
                    t,
                    &id,
                    (name, &count),
                    &l.protection,
                    format_badge,
                    image,
                    chosen,
                    &query,
                )
                .w(Len::Pct(100.))
                .shrink(0),
                Tiles::Grid | Tiles::Cards => card(
                    t,
                    &id,
                    (name, &count),
                    &l.protection,
                    format_badge,
                    image,
                    CardState { chosen, height },
                    &query,
                )
                .w(cell_w)
                .shrink(0),
            },
        );
        if tiles_mode == Tiles::Compact {
            if hovered && !chosen {
                el = ui::region(t, Plane::Panel, el);
            }
        } else if chosen || hovered {
            el = ui::framed(t, el);
        }
        grid_cells.push(el);
    }

    let v = &mut app.view;
    type_into(ui, "search", &mut v.search, &typed);
    if let Some(k) = focus.filter(|&k| k < ordered.len()) {
        if let Some(&(n, _)) = ordered.get(k) {
            ui.focus(format!("library-{n}").as_str());
        }
        follow(
            ui,
            "library-list",
            pad + (k / per_row) as f64 * row_stride,
            row_stride,
        );
    }
    if let Some(n) = picked {
        if v.library != Some(n) {
            v.preset_search.clear();
            v.folder.clear();
        }
        v.library = Some(n);
        let last = v.last.iter().find(|l| l.0 == n).copied();
        v.picked = last.or(v.picked.filter(|p| p.0 == n));
        v.reveal = true;
    }
    if into_presets {
        ui.focus("preset-search");
    }

    let mut rows = Vec::with_capacity((end_row - start_row) + 2);
    if start_row > 0 {
        rows.push(block(HAIR, (start_row as f64 * row_stride - gap).max(0.0)).shrink(0));
    }
    let mut cells = grid_cells.into_iter().peekable();
    while cells.peek().is_some() {
        let pair: Vec<El> = cells.by_ref().take(per_row).collect();
        rows.push(hhair(pair).w(Len::Pct(100.)).shrink(0));
    }
    if end_row < total_rows {
        rows.push(
            block(
                HAIR,
                ((total_rows - end_row) as f64 * row_stride - gap).max(0.0),
            )
            .shrink(0),
        );
    }
    Some((
        vhair(rows).pad(edge_pad).w(Len::Pct(100.)).shrink(0),
        order_key,
    ))
}

fn favorites(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App, out: &mut Vec<Action>) -> Vec<El> {
    let pairs: Vec<(String, usize, usize)> = app
        .libraries
        .iter()
        .enumerate()
        .flat_map(|(lib, l)| {
            l.favorites
                .iter()
                .map(move |&preset| (format!("favorite-{lib}-{preset}"), lib, preset))
        })
        .collect();
    preset_ref_rows(ui, t, app, &pairs, out)
}

mod cards;
use cards::{
    CardState, card, clean_patch_name, compact_library_row, cover_thumb_art, preset_ref_rows,
    presets, recent,
};
pub(super) use cards::{Carried, cover, focused};

#[cfg(test)]
mod tests {
    use super::{super::ScanProgress, scan_line};

    #[test]
    fn the_scan_line_says_where_and_how_far() {
        let line = |folder: &str, files, found, machine| {
            let (a, b) = scan_line(&ScanProgress {
                folder: folder.into(),
                files,
                found,
                machine,
            });
            format!("{a} | {b}")
        };
        assert_eq!(
            line("Kontakt", 1204, 6, false),
            "Scanning Kontakt… | 1,204 files · 6 libraries"
        );
        assert_eq!(line("", 0, 0, false), "Scanning… | 0 files · 0 libraries");
        assert_eq!(
            line("UVI", 1_234_567, 1000, true),
            "Auto-detecting UVI… | 1,234,567 files · 1,000 libraries"
        );
    }

    #[test]
    fn browser_virtualization_bounds_nodes_for_500_libraries_and_2000_presets() {
        use super::super::{App, Library, view};
        use morf::{Input, Size as ViewSize};

        let make_app = |n_libs: usize, n_presets_first: usize| {
            let mut app = App {
                width: 1180.,
                ..App::default()
            };
            app.libraries = (0..n_libs)
                .map(|i| {
                    let presets = if i == 0 {
                        (0..n_presets_first)
                            .map(|p| format!("Preset {p:04}.nki"))
                            .collect()
                    } else {
                        vec![format!("Patch {i}.nki")]
                    };
                    Library {
                        name: format!("Library {i:04}"),
                        presets,
                        ..Library::default()
                    }
                })
                .collect();
            app.view.library = Some(0);
            app
        };

        let measure_nodes = |mut app: App| {
            let mut ui = crate::ui();
            let size = Some(ViewSize::new(1180., 780.));
            for _ in 0..2 {
                let r = view(&mut ui, &mut app);
                ui.frame(r.el, size, Input::default(), 1. / 60.)
                    .expect("laid out");
            }
            ui.scene().node_count
        };

        let small_nodes = measure_nodes(make_app(20, 20));
        let huge_nodes = measure_nodes(make_app(500, 2000));
        assert!(
            huge_nodes < small_nodes + 120,
            "virtualized 500-lib/2000-preset browser must stay O(visible), got huge={huge_nodes} vs small={small_nodes}"
        );
    }
}
