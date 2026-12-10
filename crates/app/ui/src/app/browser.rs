//! The preset browser: libraries above (search, shelves, sort, filter,
//! unified/separated format view, grid/cards layout) and the selected
//! library's presets below, drilled into one folder at a time.

use morf::prelude::*;

use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kontra_ui_model::{AssetRef, ImageMeta};

use super::find::{self, found};
use super::{Action, App, Format, LibraryFilter, LibrarySort, LibraryView, Shelf, Tiles, tidy};
use crate::Pictures;
use crate::kit::{self, Icon, button, field, glyph, icon_button, rule};
use crate::theme::{
    CONTROL, HAIR, MARK, NOTCH, SIDEBAR, SMALL, SPACE, TEXT, TIGHT, accent, ink, raised, secondary,
    warning,
};
use kontra_design::{
    LookSet, a11y_button, a11y_role, activated, card_fallback, card_scrim, fade, fade_color,
    palette, place_at,
};

const SPLIT: f64 = 0.55;
const SPLIT_MIN: f64 = 0.14;
const SPLIT_MAX: f64 = 0.7;

const CARD: f64 = 4.;
const TILE: f64 = 2.;
const GRID_PAD: f32 = NOTCH;
const GRID_GAP: f32 = HAIR;
const POP_SELECTED: f64 = 3.5;
const POP_HOVERED: f64 = 3.0;
const POP_SELECTED_HOVERED: f64 = 4.0;
const POP_SELECTED_IDLE_UNDER_HOVER: f64 = 1.8;
const POP_EPSILON: f64 = 0.05;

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
    // Asked before a menu or sheet closes on the same Escape, cleared after
    // the search fields ran: a field reverts its own edit on Escape.
    let escaping = escape(ui, app);
    let top = libraries(ui, app, out);
    let bottom = presets(ui, app, out);
    if escaping {
        let v = &mut app.view;
        if v.preset_search.is_empty() {
            v.search.clear();
        } else {
            v.preset_search.clear();
        }
    }
    let edge = split(ui, app);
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
fn split(ui: &mut Ui, app: &mut App) -> El {
    let id = "browser-split";
    let delta = ui.drag_delta_px(id);
    let height = column_height(ui).unwrap_or(600.).max(1.);
    if ui.active(id) && delta.y.abs() > 0.0 {
        let at = if app.view.split <= 0. {
            ui.rect(id)
                .zip(ui.rect("browser-column"))
                .map_or(shared(app.view.split), |(edge, top)| {
                    f64::from(edge.y - top.y) / height
                })
        } else {
            shared(app.view.split)
        };
        app.view.split = (at + f64::from(delta.y) / height).clamp(SPLIT_MIN, SPLIT_MAX);
    }
    if ui.double_click(id) {
        app.view.split = 0.;
    }
    let fill = if ui.hovered(id) || ui.active(id) {
        Fill::from(accent())
    } else {
        fade(Role::Ink, 0.08)
    };
    col![block(Len::Pct(100.), HAIR).fill(fill)]
        .justify(Justify::Center)
        .w(Len::Pct(100.))
        .h(2. * TIGHT + HAIR)
        .shrink(0)
        .cursor(Cursor::NsResize)
        .tip("Drag to share out the height, double-click to reset")
        .a11y(a11y_role("Resize the library list", "separator", None))
        .id(id)
}

/// `text` with the words of `query` highlighted.
fn marked(text: &str, query: &str, size: f64, ink: Fill) -> El {
    let piece = |s: &str, hit: bool| {
        let t = body(s.to_owned()).text_size(size).lines(1).shrink(0);
        if hit {
            t.fill(palette(LookSet::Kontra).hit)
                .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
        } else {
            t.fill(ink.clone())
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
        return body(text.to_owned())
            .text_size(size)
            .fill(ink)
            .lines(1)
            .min_w(0);
    }
    if let Some(s) = text.get(at..).filter(|s| !s.is_empty()) {
        pieces.push(piece(s, false).shrink(1).min_w(0));
    }
    row(pieces).align(Align::Center).min_w(0).clip()
}

/// Whether Escape clears a search this frame (preset search first, then
/// library search): pressed while no menu or sheet is open.
fn escape(ui: &Ui, app: &App) -> bool {
    let v = &app.view;
    ui.keys().iter().any(|k| k.key == Key::Escape) && v.menu.is_none() && v.sheet.is_none()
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

fn typed_on(ui: &Ui, id: &str) -> String {
    if !ui.focused(id) {
        return String::new();
    }
    ui.keys()
        .iter()
        .filter(|k| !k.mods.ctrl && !k.mods.alt && !k.mods.meta)
        .filter_map(|k| match k.key {
            Key::Char(c) if !c.is_control() => Some(c),
            _ => None,
        })
        .collect()
}

/// Routes text typed on a row into its list's search field.
fn type_into(ui: &mut Ui, field: &str, search: &mut String, typed: &str) {
    if typed.is_empty() {
        return;
    }
    search.push_str(typed);
    ui.focus(field);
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

fn format_tag(format: Format) -> &'static str {
    match format {
        Format::Kontakt => "NK",
        Format::Uvi => "UVI",
        Format::Toontrack => "SD",
    }
}

fn count_badge(n: usize) -> El {
    caption(n.to_string())
        .text_size(SMALL * 0.9)
        .fill(secondary())
        .lines(1)
}

fn shelf_chip(
    ui: &mut Ui,
    id: &str,
    icon: Option<Icon>,
    label: &str,
    count: Option<usize>,
    active: bool,
    tip: String,
) -> (El, bool) {
    let changed = activated(ui, id);
    let tint = if active { ink() } else { secondary() };
    let mut parts = Vec::new();
    if let Some(ic) = icon {
        parts.push(glyph(ic, SMALL, tint.clone()));
    }
    if !label.is_empty() {
        parts.push(caption(label.to_owned()).fill(tint).lines(1));
    }
    parts.extend(count.map(count_badge));
    let line = if active {
        Fill::from(accent())
    } else {
        fade(Role::Ink, 0.)
    };
    let el = col![
        spacer(),
        row(parts).gap(TIGHT * 0.75).align(Align::Center),
        spacer(),
        row([])
            .h(HAIR)
            .fill(line)
            .align_self(Align::Stretch)
            .shrink(0),
    ]
    .align(Align::Center)
    .pad((TIGHT * 1.5, 0.0))
    .h(CONTROL)
    .shrink(0)
    .when(active, |e| e.fill(raised()))
    .focusable()
    .a11y(a11y_button(tip.clone()))
    .cursor(Cursor::Pointer)
    .tip(tip)
    .id(id.to_owned());
    ((el), changed)
}

fn format_chip(
    ui: &mut Ui,
    id: &str,
    label: &str,
    count: Option<usize>,
    current: bool,
) -> (El, bool) {
    let hit = activated(ui, id);
    let fg = if current { ink() } else { secondary() };
    let mut parts = vec![caption(label.to_owned()).text_size(SMALL).fill(fg).lines(1)];
    parts.extend(count.map(count_badge));
    let named = count.map_or_else(|| label.to_owned(), |n| format!("{label} ({n})"));
    let el = row(parts)
        .gap(TIGHT)
        .align(Align::Center)
        .pad((TIGHT * 1.5, TIGHT))
        .radius(NOTCH)
        .shrink(0)
        .fill(fade(Role::Ink, if current { 0.16 } else { 0.05 }))
        .focusable()
        .a11y(a11y_button(named))
        .cursor(Cursor::Pointer)
        .id(id.to_owned());
    ((el), hit)
}

fn libraries(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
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
    let search = field(ui, "search", "Search libraries and presets", &mut v.search);
    let add = icon_button(ui, "browser-add", Icon::Plus, "Add a library folder", false);
    if add.changed {
        out.push(Action::AddFolder);
    }
    let scanning = app.scan.clone();
    let machine = icon_button(
        ui,
        "browser-scan-machine",
        Icon::Search,
        "Scan my machine: find every library on this computer's drives",
        scanning.as_ref().is_some_and(|s| s.machine),
    );
    if machine.changed {
        out.push(if scanning.is_some() {
            Action::CancelScan
        } else {
            Action::ScanMachine
        });
    }
    let hide = icon_button(ui, "browser-hide", Icon::Left, "Hide the browser", false);
    if hide.changed {
        v.browser_hidden = true;
    }

    let mut shelf_row = Vec::with_capacity(6);
    for (shelf, id, icon, label, tip_name, count, toggle) in [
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
            id,
            icon,
            label,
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
    let options = kit::sectioned_menu(
        ui,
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
        Tiles::Grid => (
            Icon::Grid,
            true,
            "2-column grid · click for large cards",
            Tiles::Cards,
        ),
        Tiles::Cards => (
            Icon::Cards,
            false,
            "Large cards · click for 2-column grid",
            Tiles::Grid,
        ),
    };
    let tiles = icon_button(ui, "browser-tiles", tile_icon, tile_tip, tile_lit);
    if tiles.changed {
        v.tiles = next_tiles;
    }
    shelf_row.extend([spacer(), options.el, tiles.el]);

    let format_bar = {
        let unified = v.library_view == LibraryView::Unified;
        let (all, hit) = format_chip(ui, "format-All", "All", None, unified);
        if hit {
            v.library_view = LibraryView::Unified;
        }
        let mut chips = vec![all];
        for (format, label) in [
            (Format::Kontakt, "Kontakt"),
            (Format::Uvi, "Falcon / UVI"),
            (Format::Toontrack, "Toontrack"),
        ] {
            let count = app.libraries.iter().filter(|l| l.format == format).count();
            let current = !unified && v.format == format;
            let (chip, hit) =
                format_chip(ui, &format!("format-{label}"), label, Some(count), current);
            if hit && !current {
                (v.library_view, v.format, v.library) = (LibraryView::Separated, format, None);
            }
            chips.push(chip);
        }
        row(chips).wrap().gap(TIGHT * 0.5).align(Align::Center)
    };

    let list = match app.view.shelf {
        Shelf::Recent => recent(ui, app, out),
        Shelf::Favorites => favorites_view(ui, app, out),
        Shelf::All if app.libraries.is_empty() && app.scan.is_none() => empty(ui, app, out),
        Shelf::All => libraries_grid(ui, app),
    };
    let progress = scanning.map(|s| {
        let cancel = button(ui, "scan-cancel", "Cancel", false);
        if cancel.changed {
            out.push(Action::CancelScan);
        }
        let (place, counts) = scan_line(&s);
        row![
            col![
                caption(place).fill(secondary()).lines(1).min_w(0),
                caption(counts).fill(secondary()).lines(1).min_w(0),
            ]
            .align(Align::Start)
            .min_w(0)
            .grow(1)
            .id("scan-progress"),
            cancel.el,
        ]
        .gap(SPACE)
        .align(Align::Center)
        .pad((SPACE, TIGHT))
    });
    let head = col![
        row![search.el.grow(1).min_w(0), machine.el, add.el, hide.el]
            .gap(TIGHT)
            .align(Align::Center),
        row(shelf_row).gap(TIGHT).align(Align::Center),
        format_bar,
    ]
    .gap(TIGHT)
    .align(Align::Stretch)
    .pad(kit::edges(SPACE, SPACE, SPACE, SPACE))
    .shrink(0);
    col![
        head,
        rule(),
        col(progress.into_iter().collect::<Vec<_>>()).align(Align::Stretch),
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
    let mut place = vec![
        "Scanning",
        if s.machine { "this machine" } else { "" },
        &s.folder,
    ];
    place.retain(|p| !p.is_empty());
    (
        format!("{}\u{2026}", place.join(" ")),
        format!(
            "{} files \u{b7} {} libraries",
            grouped(s.files),
            grouped(s.found)
        ),
    )
}

/// One scanned folder: path, optional "auto" tag, scan status, and optional hint.
pub(super) fn scan_folder(f: &super::LibraryFolder, control: Option<El>) -> El {
    let mut top = vec![
        caption(f.path.clone())
            .fill(ink())
            .lines(1)
            .min_w(0)
            .grow(1)
            .tip(f.path.clone()),
    ];
    if f.auto {
        top.push(
            caption("auto")
                .fill(secondary())
                .tip("Found on its own; remove to hide it"),
        );
    }
    top.extend(control);
    let mut lines = vec![row(top).gap(TIGHT).align(Align::Center)];
    if !f.status.is_empty() {
        let status = caption(f.status.clone()).wrap_text().min_w(0).grow(1);
        lines.push(if f.problem {
            row![
                glyph(Icon::Warning, TEXT, Fill::from(warning())).shrink(0),
                status.fill(warning())
            ]
            .gap(TIGHT)
        } else {
            row![status.fill(secondary())]
        });
    }
    if let Some(hint) = &f.hint {
        lines.push(
            caption(hint.clone())
                .fill(secondary())
                .wrap_text()
                .w(Len::Pct(100.))
                .min_w(0),
        );
    }
    col(lines)
        .gap(NOTCH)
        .align(Align::Stretch)
        .min_w(0)
        .w(Len::Pct(100.))
}

fn empty(ui: &mut Ui, app: &App, out: &mut Vec<Action>) -> El {
    let scan = button(ui, "empty-scan-machine", "Scan my machine", false);
    if scan.changed {
        out.push(Action::ScanMachine);
    }
    let add = button(ui, "empty-add-folder", "Add folder\u{2026}", false);
    if add.changed {
        out.push(Action::AddFolder);
    }
    let said = if app.folders.is_empty() {
        "No libraries yet. Scan this machine, or add the folder your libraries are in."
    } else {
        "No libraries found in these folders:"
    };
    let mut rows = vec![
        caption(said)
            .fill(secondary())
            .wrap_text()
            .w(Len::Pct(100.))
            .min_w(0),
    ];
    rows.extend(app.folders.iter().map(|f| scan_folder(f, None)));
    rows.push(row![scan.el, add.el].gap(SPACE));
    col(rows)
        .gap(SPACE)
        .pad(SPACE * 2.)
        .align(Align::Stretch)
        .w(Len::Pct(100.))
        .scroll()
        .id("library-empty")
        .min_h(0)
}

fn empty_libraries(ui: &mut Ui, app: &mut App, label: &str) -> El {
    let filtered = !app.view.search.trim().is_empty()
        || app.view.library_filter != LibraryFilter::All
        || app.view.shelf != Shelf::All;
    let mut items = vec![caption(label.to_owned()).fill(secondary())];
    if filtered {
        let reset = button(ui, "browser-clear-filters", "Clear filters", false);
        if reset.changed {
            app.view.search.clear();
            app.view.library_filter = LibraryFilter::All;
            app.view.shelf = Shelf::All;
        }
        items.push(reset.el);
    }
    col(items).gap(SPACE).align(Align::Start).pad(SPACE * 2.)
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

/// Cached filtered & sorted library indices so unchanged frames skip `O(N log N)`
/// string lowercasing and preset-search scans across hundreds of libraries.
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
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (tag, index).hash(&mut h);
    h.finish()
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
    let name_score = find::score(
        &[tidy::library(&library.name), library.name.as_str()],
        query,
    );
    if name_score.is_some() {
        return Some(ShownLibrary {
            index,
            library,
            name_score,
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

fn tile_elevation(
    chosen: bool,
    hovered: bool,
    any_hovered: bool,
    any_selected: bool,
) -> (f64, f64) {
    let pop = match (chosen, hovered, any_hovered) {
        (true, true, _) => POP_SELECTED_HOVERED,
        (true, false, false) => POP_SELECTED,
        (true, false, true) => POP_SELECTED_IDLE_UNDER_HOVER,
        (false, true, _) => POP_HOVERED,
        (false, false, _) => 0.,
    };
    let dim = if any_hovered {
        if hovered {
            0.
        } else if chosen {
            0.18
        } else {
            0.42
        }
    } else if any_selected && !chosen {
        0.32
    } else {
        0.
    };
    (pop, dim)
}

fn libraries_grid(ui: &mut Ui, app: &mut App) -> El {
    let Some(content) = library_grid_content(ui, app, false) else {
        let msg = if app.libraries.is_empty() {
            "No libraries yet"
        } else {
            "Nothing matches"
        };
        return empty_libraries(ui, app, msg);
    };
    col![content]
        .scroll()
        .id("library-list")
        .min_h(0)
        .w(Len::Pct(100.))
}

fn favorites_view(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let libs = library_grid_content(ui, app, true);
    let fav_presets = favorites(ui, app, out);
    if libs.is_none() && fav_presets.is_empty() {
        let msg = if app.view.search.trim().is_empty() {
            "Nothing starred yet"
        } else {
            "No matching favorites"
        };
        return empty_libraries(ui, app, msg);
    }
    let mut parts: Vec<El> = libs.into_iter().collect();
    if !fav_presets.is_empty() {
        if !parts.is_empty() {
            parts.push(rule());
        }
        parts.extend(fav_presets);
    }
    col(parts)
        .gap(HAIR)
        .scroll()
        .id("library-list")
        .min_h(0)
        .w(Len::Pct(100.))
}

fn library_grid_content(ui: &mut Ui, app: &mut App, starred_only: bool) -> Option<El> {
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
                    let lower = tidy::library(&l.name).to_lowercase();
                    Some((s, lower))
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

    let (fit, ratio) = match tiles_mode {
        Tiles::Grid => (2usize, TILE),
        Tiles::Cards => (1usize, CARD),
    };
    let list_w = super::browser_width(&app.view, app.width);
    let gap = f64::from(GRID_GAP);
    let pad = f64::from(GRID_PAD);
    let inner_w = (list_w - 2. * pad).max(1.);
    let tile_w = f64::from(SIDEBAR) / fit as f64;
    let per_row = (((inner_w + gap) / (tile_w + gap)).floor() as usize).max(fit);
    let cell_w = (inner_w - gap * (per_row.saturating_sub(1)) as f64) / per_row as f64;
    let height = (cell_w / ratio).max(f64::from(CONTROL) * 2.5);

    // Virtualize library grid: only build cards and request cover decodes for
    // rows intersecting the scroll viewport (+2 rows overscan).
    let total_rows = ordered.len().div_ceil(per_row);
    let row_stride = height + gap;
    let scroll_y = f64::from(ui.scroll_y("library-list")).max(0.0);
    let view_h = ui
        .rect("library-list")
        .map_or(600.0, |r| f64::from(r.h).max(height * 2.0));
    let first_row = (((scroll_y - pad).max(0.0)) / row_stride).floor() as usize;
    let start_row = first_row.saturating_sub(2);
    let visible_rows = (view_h / row_stride).ceil() as usize + 5;
    let end_row = (start_row + visible_rows).min(total_rows);
    let start_idx = (start_row * per_row).min(ordered.len());
    let end_idx = (end_row * per_row).min(ordered.len());

    let visible = ordered.get(start_idx..end_idx).unwrap_or(&[]);
    let hovered_lib = visible.iter().find_map(|&(idx, _)| {
        let id = format!("library-{idx}");
        ui.hovered(id.as_str()).then_some(idx)
    });
    let any_hovered = hovered_lib.is_some();
    let any_selected = chosen_lib.is_some_and(|c| ordered.iter().any(|&(idx, _)| idx == c));

    let mut picked = None;
    let mut focus = (if ui.focused("search") { ui.keys() } else { &[] })
        .iter()
        .any(|k| k.key == Key::Down)
        .then_some(0);
    let mut typed = String::new();
    let mut into_presets = false;
    let mut covers = app.covers.as_mut();
    let mut grid_cells = Vec::with_capacity(visible.len());
    let mut elevated_overlays: Vec<(u8, El)> = Vec::new();

    for (k, &(n, preset_hits)) in visible
        .iter()
        .enumerate()
        .map(|(off, item)| (start_idx + off, item))
    {
        let Some(l) = app.libraries.get(n) else {
            continue;
        };
        let id = format!("library-{n}");
        let clicked = ui.clicked(id.as_str());
        let key_act = activated(ui, id.as_str()) && !clicked;
        if clicked || key_act {
            picked = Some(n);
        }
        if key_act {
            into_presets = true;
        }
        for key in if ui.focused(id.as_str()) {
            ui.keys()
        } else {
            &[]
        } {
            match (key.key, tiles_mode) {
                (Key::Right, Tiles::Cards) => (picked, into_presets) = (Some(n), true),
                (Key::Right, Tiles::Grid) => focus = Some(k + 1),
                (Key::Left, Tiles::Grid) => focus = k.checked_sub(1),
                (Key::Down, _) => focus = Some(k + per_row),
                (Key::Up, _) => focus = k.checked_sub(per_row),
                _ => {}
            }
        }
        typed.push_str(&typed_on(ui, id.as_str()));

        let chosen = chosen_lib == Some(n);
        let hovered = hovered_lib == Some(n);
        let (pop, dim) = tile_elevation(chosen, hovered, any_hovered, any_selected);
        let image = covers.as_deref_mut().and_then(|c| cover(c, n, &l.art));
        let count =
            preset_hits.map_or_else(|| l.presets.len().to_string(), |h| format!("{h} found"));
        let name = tidy::library(&l.name);
        let format_badge = show_format_badge.then(|| format_tag(l.format));
        let popped = pop > POP_EPSILON;
        let tile_h = if popped { height + 2. * pop } else { height };
        let card_w = if popped { cell_w + 2. * pop } else { cell_w };
        let card_key = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (
                name,
                count.as_str(),
                format_badge,
                l.protection.is_protected(),
                image.as_ref().map(|img| Arc::as_ptr(img) as usize),
                chosen,
                hovered,
            )
                .hash(&mut h);
            (
                tile_h.to_bits(),
                card_w.to_bits(),
                popped,
                (if popped { pop } else { 0. }).to_bits(),
                dim.to_bits(),
                query.as_str(),
            )
                .hash(&mut h);
            h.finish()
        };
        let memo_slot = browser_memo_id("library-card", n);
        let el = ui.memo(memo_slot, card_key, |_| {
            let c = card(
                &id,
                (name, &count),
                &l.protection,
                format_badge,
                image,
                CardState {
                    chosen,
                    hovered,
                    height: tile_h,
                    pop: if popped { pop } else { 0. },
                    dim,
                },
                &query,
            );
            if popped {
                c.w(card_w).h(tile_h)
            } else {
                c.w(cell_w).shrink(0)
            }
        });
        if popped {
            grid_cells.push(block(cell_w, height).shrink(0));
            let cell_x = pad + (k % per_row) as f64 * (cell_w + gap);
            let cell_y = pad + (k / per_row) as f64 * (height + gap);
            let x = (cell_x - pop).clamp(0.5, (list_w - card_w - 0.5).max(0.5));
            let y = (cell_y - pop).max(0.5);
            let z_rank = if hovered { 2 } else { u8::from(chosen) };
            elevated_overlays.push((z_rank, place_at(el, x as f32, y as f32)));
        } else {
            grid_cells.push(el);
        }
    }

    let v = &mut app.view;
    type_into(ui, "search", &mut v.search, &typed);
    if let Some(k) = focus.filter(|&k| k < ordered.len()) {
        if let Some(&(n, _)) = ordered.get(k) {
            ui.focus(format!("library-{n}").as_str());
        }
        let step = height + gap;
        follow(ui, "library-list", pad + (k / per_row) as f64 * step, step);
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
        let top_h = (start_row as f64 * row_stride - gap).max(0.0);
        rows.push(block(HAIR, top_h).shrink(0));
    }
    let mut cells = grid_cells.into_iter().peekable();
    while cells.peek().is_some() {
        let pair: Vec<El> = cells.by_ref().take(per_row).collect();
        rows.push(row(pair).gap(GRID_GAP).w(Len::Pct(100.)).shrink(0));
    }
    if end_row < total_rows {
        let bot_h = ((total_rows - end_row) as f64 * row_stride - gap).max(0.0);
        rows.push(block(HAIR, bot_h).shrink(0));
    }

    elevated_overlays.sort_by_key(|(z, _)| *z);
    let mut layers = vec![
        col(rows)
            .gap(GRID_GAP)
            .pad(GRID_PAD)
            .w(Len::Pct(100.))
            .shrink(0),
    ];
    layers.extend(elevated_overlays.into_iter().map(|(_, el)| el));
    Some(stack(layers).w(Len::Pct(100.)).shrink(0))
}

fn favorites(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> Vec<El> {
    let (into, loading) = (focused(&app.parts), app.loading.is_some());
    let query = app.view.search.trim().to_owned();
    let (library_view, format) = (app.view.library_view, app.view.format);
    let v = &mut app.view;
    let mut rows = Vec::new();
    for (library, l) in app.libraries.iter().enumerate() {
        if !in_scope(l, library_view, format) {
            continue;
        }
        let lib = tidy::library(&l.name);
        for &preset in &l.favorites {
            let Some(path) = l.presets.get(preset) else {
                continue;
            };
            let name = tidy::name(&l.name, path);
            if !query.is_empty() && !found(&[name, lib, path], &query) {
                continue;
            }
            let id = format!("favorite-{library}-{preset}");
            let at = (library, preset);
            let el = searchable_row(&id, (name, lib), &query, v.picked == Some(at));
            pick(
                ui,
                &id,
                (&mut v.picked, &mut v.clicked),
                at,
                into,
                loading,
                out,
            );
            rows.push(el);
        }
    }
    rows
}

mod cards;
use cards::{CardState, card, pick, presets, recent, searchable_row};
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
            "Scanning this machine UVI… | 1,234,567 files · 1,000 libraries"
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
            // Two frames so scroll containers settle their viewport rects.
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
