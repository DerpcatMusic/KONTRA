//! Single-flow preset browser with explicit load intent (`Add part`,
//! `Replace → <Part>`, `Recall → <Compatible Part>`).
//!
//! Two presentations share one search bar, one facet row, one unified filter
//! predicate, and one explicit action footer:
//! - [`BrowserMode::Docked`]: single drill-down list (`Libraries → Folders → Playables`)
//!   with breadcrumb navigation and one virtualized scroll region.
//! - [`BrowserMode::FullCanvas`]: two-column browse (Libraries left, Results right)
//!   for empty-rack and expanded browse surfaces.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use kontra_design::ui::{self, Plane, PressTone, TextSize, TextTone};
use kontra_design::{
    Icon, LookSet, Response, Tone, Type, a11y_button, activated, card_scrim, dim, edges, glyph,
    hhair, hstrip, htight, icon_button, palette, resolve_fill, tally, tinted, toggle_menu, txt,
    vgroup, vhair, vtight,
};
use kontra_ui_model::{AssetRef, ImageMeta};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::container;
use morf_kit_overlay::{
    Edge, MenuItem, MenuPlace, action_menu_at, context_menu, heading, item, separator, splitter,
};

use super::find::{self, PreparedQuery};
use super::{Action, App, Format, LibraryFilter, LibrarySort, LibraryView, Shelf, Tiles, tidy};
use crate::Pictures;
use crate::theme::{
    CONTROL, HAIR, MARK, MICRO, NOTCH, SIDEBAR, SMALL, SPACE, TEXT, TIGHT, ink, secondary, warning,
};

mod cards;
mod intent;

use cards::{
    CardState, FOLDER, LIBRARY_ROW, PresetRowVisual, amber, back_row, card, card_pill,
    clean_patch_name, compact_library_row, cover_thumb_art, folder_row, interact_preset_row,
    issue_library_row, preset_row, search_group_header,
};
pub(super) use cards::{Carried, cover};
#[allow(unused_imports)]
pub(crate) use intent::{
    BrowserContext, BrowserMode, BrowserUiState, LoadKind, LoadPlan, LoadPreference,
    LoadUnavailable, LoadingTarget, PresetKind, ResultFilter, emit_load_plan, format_loaded_badge,
    in_format_scope, is_library_issue, is_library_playable, library_passes_filter, loaded_slots,
    part_slot_label, preset_kind, preset_passes_filters, resolve_load_intent,
};

const CARD_RATIO: f64 = 4.;
const TILE_RATIO: f64 = 2.;
const GRID_PAD: f32 = NOTCH;
const GRID_GAP: f32 = HAIR;
const FORMAT_BAR_ID: &str = "format-bar";
const FORMAT_BAR_ITEMS_ID: &str = "format-bar-items";
const FORMAT_BAR_FOCUS_KEY: &str = "kontra-browser-format-focus";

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
const RESULT_FILTERS: [ResultFilter; 5] = [
    ResultFilter::All,
    ResultFilter::Instruments,
    ResultFilter::Snapshots,
    ResultFilter::UserPresets,
    ResultFilter::Issues,
];

const BROWSER_STATE_KEY: &str = "kontra-browser-ui-state";

/// Accesses the browser's UI-local state (search scope chip, result filter,
/// load intent preference, and request-bound loading target).
#[cfg(test)]
pub(crate) fn state(ui: &mut Ui) -> &mut BrowserUiState {
    ui.local::<BrowserUiState>(BROWSER_STATE_KEY)
}

/// Sets or clears the explicit removable library search scope (`In <Library> ×`).
#[cfg(test)]
pub(crate) fn set_search_scope(ui: &mut Ui, library: Option<usize>) {
    state(ui).scope_library = library;
}

/// Sets the active result filter (`All`, `Instruments`, `Snapshots`, `UserPresets`, `Issues`).
#[cfg(test)]
pub(crate) fn set_result_filter(ui: &mut Ui, filter: ResultFilter) {
    state(ui).result_filter = filter;
}

/// Sets the explicit load preference (`Auto`, `Add`, `Replace`).
#[cfg(test)]
pub(crate) fn set_load_preference(ui: &mut Ui, preference: LoadPreference) {
    state(ui).load_preference = preference;
}

/// Pins the active loading indicator to a specific `(library, preset, path)` request.
#[cfg(test)]
pub(crate) fn set_loading_target(ui: &mut Ui, target: Option<LoadingTarget>) {
    state(ui).loading_target = target;
}

/// Full-canvas / empty-rack two-column browser helper for W1 `app.rs` integration.
#[cfg(test)]
pub(crate) fn view_full(
    ui: &mut Ui,
    app: &mut App,
    active_part: Option<usize>,
    out: &mut Vec<Action>,
) -> El {
    let t = app.look.kit();
    let width = if app.width > 0.0 { app.width } else { 1180.0 };
    view_with(
        ui,
        &t,
        app,
        BrowserContext::full_canvas(active_part, width),
        out,
    )
}

/// Primary single-flow browser entry point parameterized by [`BrowserContext`]
/// (`Docked` rail vs `FullCanvas` two-column + explicit `active_part`).
pub(crate) fn view_with(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    ctx: BrowserContext,
    out: &mut Vec<Action>,
) -> El {
    // Fold any legacy programmatic `preset_search` into the single unified `search`
    // string so there is strictly one search bar and explicit scope.
    if !app.view.preset_search.trim().is_empty() {
        let legacy_q = std::mem::take(&mut app.view.preset_search);
        if app.view.search.trim().is_empty() {
            app.view.search = legacy_q;
            if let Some(lib) = app.view.library {
                ui.local::<BrowserUiState>(BROWSER_STATE_KEY).scope_library = Some(lib);
            }
        }
    }

    // Take UI-local browser state without cloning and write it back after building the tree.
    let mut local = std::mem::take(ui.local::<BrowserUiState>(BROWSER_STATE_KEY));
    if app.loading.is_none() {
        local.loading_target = None;
    }
    if local
        .scope_library
        .is_some_and(|l| l >= app.libraries.len())
    {
        local.scope_library = None;
    }
    if app.view.library.is_some_and(|l| l >= app.libraries.len()) {
        app.view.library = None;
        app.view.folder.clear();
    }
    if local.recall_part.is_some_and(|p| p >= app.parts.len()) {
        local.recall_part = None;
    }

    // Consume Escape once (only when no menu/sheet already consumed it).
    let escaping = ui.keys().iter().any(|k| k.key == Key::Escape)
        && !app.view.esc_consumed
        && app.view.menu.is_none()
        && app.view.sheet.is_none();
    let mut cleared_search_by_escape = false;
    if escaping {
        if !app.view.search.is_empty() {
            app.view.search.clear();
            app.view.preset_search.clear();
            app.view.esc_consumed = true;
            cleared_search_by_escape = true;
        } else if local.scope_library.is_some() {
            local.scope_library = None;
            app.view.esc_consumed = true;
        } else if !app.view.folder.is_empty() {
            app.view.folder.pop();
            app.view.esc_consumed = true;
        } else if ctx.mode == BrowserMode::Docked && app.view.library.is_some() {
            app.view.library = None;
            app.view.esc_consumed = true;
        }
    }

    let top = top_chrome(ui, t, app, ctx, &mut local, cleared_search_by_escape, out);
    let body = match ctx.mode {
        BrowserMode::Docked => docked_body(ui, t, app, ctx, &mut local, out),
        BrowserMode::FullCanvas => full_canvas_body(ui, t, app, ctx, &mut local, out),
    };
    let footer = action_footer(ui, t, app, ctx, &mut local, out);

    *ui.local::<BrowserUiState>(BROWSER_STATE_KEY) = local;

    col![
        top,
        body.grow(1).min_h(0),
        morf_kit::rule(t).shrink(0),
        footer,
    ]
    .h(Len::Pct(100.))
    .align(Align::Stretch)
    .id("browser-column")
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

/// Keeps `item` in view of horizontal scroll area `list`.
fn follow_x(ui: &mut Ui, list: &str, item: &str) {
    let (Some(bar), Some(r)) = (ui.rect(list), ui.rect(item)) else {
        return;
    };
    let at = ui.scroll_x(list);
    let next = if r.x < bar.x {
        (at - (bar.x - r.x)).max(0.0)
    } else if r.x + r.w > bar.x + bar.w {
        (at + ((r.x + r.w) - (bar.x + bar.w))).max(0.0)
    } else {
        return;
    };
    ui.set_scroll_x(list, next);
}

fn hash_key<T: Hash>(v: &T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn browser_memo_id(tag: &str, index: usize) -> u64 {
    hash_key(&(tag, index))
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

fn libraries_fingerprint(libraries: &[super::Library]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    libraries.len().hash(&mut h);
    for l in libraries {
        (
            l.name.as_str(),
            l.format as u8,
            l.starred,
            l.presets.len(),
            l.presets.first().map(String::as_str),
            l.presets.last().map(String::as_str),
            l.recalls.len(),
            l.favorites.len(),
            l.protection.is_protected(),
            l.offline.is_some(),
        )
            .hash(&mut h);
    }
    h.finish()
}

// ---------------------------------------------------------------------------
// Unified Tidy & Global Search Caches (O(visible) for 500 libs / 2,000+ presets)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct TidyAllCache {
    entries: HashMap<usize, (u64, Arc<Vec<tidy::Shown>>)>,
}

fn tidy_lib_key(lib: usize, l: &super::Library) -> u64 {
    hash_key(&(
        lib,
        l.name.as_str(),
        l.presets.len(),
        l.presets.first().map(String::as_str),
        l.presets.get(l.presets.len() / 2).map(String::as_str),
        l.presets.last().map(String::as_str),
    ))
}

fn cached_tidy_presets(ui: &mut Ui, lib: usize, l: &super::Library) -> Arc<Vec<tidy::Shown>> {
    let key = tidy_lib_key(lib, l);
    let cache = ui.local::<TidyAllCache>("browser-tidy-all-cache");
    if let Some((cached_key, shown)) = cache.entries.get(&lib)
        && *cached_key == key
    {
        return Arc::clone(shown);
    }
    let computed = Arc::new(tidy::presets(&l.name, &l.presets));
    cache.entries.insert(lib, (key, Arc::clone(&computed)));
    computed
}

#[derive(Clone, Debug)]
enum FlatSearchRow {
    GroupHeader {
        lib: usize,
        hit_count: usize,
    },
    Preset {
        lib: usize,
        preset: usize,
        #[allow(dead_code)]
        score: usize,
    },
}

#[derive(Default)]
struct GlobalSearchCache {
    key: u64,
    rows: Arc<Vec<FlatSearchRow>>,
    total_hits: usize,
    matching_libs: usize,
}

#[derive(Default)]
struct LibOrderCache {
    key: u64,
    items: Arc<[usize]>,
}

type SubfolderCounts = Arc<Vec<(String, usize)>>;

#[derive(Default)]
struct FolderFilterCache {
    key: u64,
    subfolders: SubfolderCounts,
    hits: Arc<Vec<usize>>,
}

/// Canonical match score for a preset against `query`, using the exact same
/// `tidy` normalization (cleaned name + crumbs + library name) for BOTH parent
/// hit counts and visible child rows.
pub(crate) fn match_preset_score(
    lib_name: &str,
    shown: &tidy::Shown,
    query: &PreparedQuery,
) -> Option<usize> {
    if query.is_empty() {
        return Some(0);
    }
    let clean = clean_patch_name(&shown.name);
    let mut local_texts: Vec<&str> = Vec::with_capacity(shown.crumbs.len() + 2);
    local_texts.push(clean);
    local_texts.extend(shown.crumbs.iter().map(String::as_str));
    if let Some(direct) = query.score(&local_texts) {
        return Some(direct.saturating_add(1000));
    }
    local_texts.push(lib_name);
    query.score(&local_texts)
}

#[allow(clippy::too_many_arguments)]
fn compute_global_search(
    ui: &mut Ui,
    libraries: &[super::Library],
    library_view: LibraryView,
    format: Format,
    library_filter: LibraryFilter,
    result_filter: ResultFilter,
    scope_library: Option<usize>,
    sort: LibrarySort,
    query: &str,
) -> (u64, Arc<Vec<FlatSearchRow>>, usize, usize) {
    let key = hash_key(&(
        libraries_fingerprint(libraries),
        library_view as u8,
        format as u8,
        library_filter as u8,
        result_filter as u8,
        scope_library,
        sort as u8,
        query,
    ));
    {
        let cache = ui.local::<GlobalSearchCache>("browser-global-search-cache");
        if cache.key == key {
            return (
                key,
                Arc::clone(&cache.rows),
                cache.total_hits,
                cache.matching_libs,
            );
        }
    }

    struct LibrarySearchGroup {
        lib: usize,
        name_lower: String,
        hits: Vec<(usize, usize)>,
        best_score: usize,
    }

    let prepared = PreparedQuery::new(query);
    let mut groups: Vec<LibrarySearchGroup> = Vec::new();

    for (lib_idx, l) in libraries.iter().enumerate() {
        if let Some(scoped) = scope_library
            && lib_idx != scoped
        {
            continue;
        }
        if !in_format_scope(l, library_view, format) {
            continue;
        }
        if !library_passes_filter(l, library_filter, ResultFilter::All) {
            continue;
        }
        let lib_title = tidy::library(&l.name);
        let shown = cached_tidy_presets(ui, lib_idx, l);
        let mut hits: Vec<(usize, usize)> = Vec::new();
        let mut best_score = 0usize;
        for (preset_idx, s) in shown.iter().enumerate() {
            if !preset_passes_filters(
                l,
                preset_idx,
                library_view,
                format,
                library_filter,
                result_filter,
            ) {
                continue;
            }
            if let Some(sc) = match_preset_score(lib_title, s, &prepared) {
                best_score = best_score.max(sc);
                hits.push((preset_idx, sc));
            }
        }
        if !hits.is_empty() {
            hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            groups.push(LibrarySearchGroup {
                lib: lib_idx,
                name_lower: lib_title.to_ascii_lowercase(),
                hits,
                best_score,
            });
        }
    }

    groups.sort_by(|a, b| {
        let la = libraries.get(a.lib);
        let lb = libraries.get(b.lib);
        let base = match sort {
            LibrarySort::NameAsc => a.name_lower.cmp(&b.name_lower),
            LibrarySort::NameDesc => b.name_lower.cmp(&a.name_lower),
            LibrarySort::MostPresets => b
                .hits
                .len()
                .cmp(&a.hits.len())
                .then_with(|| a.name_lower.cmp(&b.name_lower)),
            LibrarySort::FavoritesFirst => lb
                .is_some_and(|l| l.starred)
                .cmp(&la.is_some_and(|l| l.starred))
                .then_with(|| a.name_lower.cmp(&b.name_lower)),
        };
        b.best_score.cmp(&a.best_score).then(base)
    });

    let matching_libs = groups.len();
    let total_hits: usize = groups.iter().map(|g| g.hits.len()).sum();
    let mut flat = Vec::with_capacity(matching_libs + total_hits);
    for g in groups {
        flat.push(FlatSearchRow::GroupHeader {
            lib: g.lib,
            hit_count: g.hits.len(),
        });
        for (preset, score) in g.hits {
            flat.push(FlatSearchRow::Preset {
                lib: g.lib,
                preset,
                score,
            });
        }
    }

    let rows = Arc::new(flat);
    let cache = ui.local::<GlobalSearchCache>("browser-global-search-cache");
    cache.key = key;
    cache.rows = Arc::clone(&rows);
    cache.total_hits = total_hits;
    cache.matching_libs = matching_libs;
    (key, rows, total_hits, matching_libs)
}

// ---------------------------------------------------------------------------
// Context Menu
// ---------------------------------------------------------------------------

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
    ScopeLibrary(usize),
    Locate(usize),
    OpenFolder(usize, Vec<String>),
    AddPreset(usize, usize),
    ReplacePreset(usize, usize, usize),
    RecallPreset(usize, usize, usize),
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

/// Unclipped right-click context menu honoring explicit `active_part` from W1 `selection.rs`.
pub(crate) fn context_menu_overlay_with(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    active_part: Option<usize>,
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
    let recall_override = ui.local::<BrowserUiState>(BROWSER_STATE_KEY).recall_part;
    let items: Vec<MenuItem<BrowserCtxAction>> = match &target {
        BrowserContextTarget::Library(lib_idx) => {
            let Some(l) = app.libraries.get(*lib_idx) else {
                ui.local::<BrowserContextState>("browser-ctx-state").open = false;
                return None;
            };
            let lib_title = tidy::library(&l.name);
            let mut rows = vec![
                heading(lib_title),
                item(
                    format!("Search in {lib_title}"),
                    BrowserCtxAction::ScopeLibrary(*lib_idx),
                ),
            ];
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
            let kind = preset_kind(l, *preset);
            let mut rows = vec![heading(title)];
            if l.offline.is_some() {
                rows.push(item("Locate\u{2026}", BrowserCtxAction::Locate(*library)));
            } else if !l.protection.is_protected() {
                if kind.is_recall() {
                    let plan = resolve_load_intent(
                        &app.libraries,
                        &app.parts,
                        active_part,
                        *library,
                        *preset,
                        LoadPreference::Auto,
                        recall_override,
                    );
                    if let LoadPlan::Ready { kind, label, .. } = plan {
                        let action = match kind {
                            LoadKind::Recall { part } => {
                                BrowserCtxAction::RecallPreset(part, *library, *preset)
                            }
                            LoadKind::Add => BrowserCtxAction::AddPreset(*library, *preset),
                            LoadKind::Replace { part } => {
                                BrowserCtxAction::ReplacePreset(part, *library, *preset)
                            }
                        };
                        rows.push(item(label, action).disabled(loading));
                    }
                } else {
                    rows.push(
                        item("Add part", BrowserCtxAction::AddPreset(*library, *preset))
                            .disabled(loading),
                    );
                    if let Some(part_idx) = active_part
                        && let Some(part) = app.parts.get(part_idx)
                    {
                        let slot_id = crate::app::selection::slot_id_of(&app.parts, part_idx);
                        rows.push(
                            item(
                                format!("Replace \u{2192} {}", part_slot_label(slot_id, part)),
                                BrowserCtxAction::ReplacePreset(part_idx, *library, *preset),
                            )
                            .disabled(loading),
                        );
                    }
                }
            }
            rows.push(item(
                if fav { "Unstar Preset" } else { "Star Preset" },
                BrowserCtxAction::StarPreset(*library, *preset, !fav),
            ));
            if let Some(path) = preset_disk_path(l, *preset) {
                rows.push(separator());
                rows.push(item("Open File Location", BrowserCtxAction::Reveal(path)));
            }
            rows
        }
    };

    let (el, picked) = context_menu(ui, t, "browser-ctx-menu", pos, &mut open, items);
    if let Some(action) = picked {
        match action {
            BrowserCtxAction::Reveal(path) => out.push(Action::RevealPath(path)),
            BrowserCtxAction::StarLibrary(lib_idx, on) => {
                if let Some(l) = app.libraries.get_mut(lib_idx) {
                    l.starred = on;
                }
                out.push(Action::Star(lib_idx, on));
            }
            BrowserCtxAction::ScopeLibrary(lib_idx) => {
                ui.local::<BrowserUiState>(BROWSER_STATE_KEY).scope_library = Some(lib_idx);
                ui.focus("search");
            }
            BrowserCtxAction::Locate(lib_idx) => out.push(Action::Locate(lib_idx)),
            BrowserCtxAction::OpenFolder(lib_idx, crumbs) => {
                app.view.library = Some(lib_idx);
                app.view.folder = crumbs;
                app.view.search.clear();
            }
            BrowserCtxAction::AddPreset(lib_idx, preset_idx) => {
                if !loading {
                    app.view.picked = Some((lib_idx, preset_idx));
                    let path = app
                        .libraries
                        .get(lib_idx)
                        .and_then(|l| l.presets.get(preset_idx))
                        .cloned()
                        .unwrap_or_default();
                    ui.local::<BrowserUiState>(BROWSER_STATE_KEY).loading_target =
                        Some(LoadingTarget {
                            library: lib_idx,
                            preset: preset_idx,
                            path,
                        });
                    out.push(Action::Load {
                        library: lib_idx,
                        preset: preset_idx,
                        into: None,
                    });
                }
            }
            BrowserCtxAction::ReplacePreset(part, lib_idx, preset_idx) => {
                if !loading {
                    app.view.picked = Some((lib_idx, preset_idx));
                    let path = app
                        .libraries
                        .get(lib_idx)
                        .and_then(|l| l.presets.get(preset_idx))
                        .cloned()
                        .unwrap_or_default();
                    ui.local::<BrowserUiState>(BROWSER_STATE_KEY).loading_target =
                        Some(LoadingTarget {
                            library: lib_idx,
                            preset: preset_idx,
                            path,
                        });
                    out.push(Action::Replace {
                        part,
                        library: lib_idx,
                        preset: preset_idx,
                    });
                }
            }
            BrowserCtxAction::RecallPreset(part, lib_idx, preset_idx) => {
                if !loading {
                    app.view.picked = Some((lib_idx, preset_idx));
                    let path = app
                        .libraries
                        .get(lib_idx)
                        .and_then(|l| l.presets.get(preset_idx))
                        .cloned()
                        .unwrap_or_default();
                    ui.local::<BrowserUiState>(BROWSER_STATE_KEY).loading_target =
                        Some(LoadingTarget {
                            library: lib_idx,
                            preset: preset_idx,
                            path,
                        });
                    out.push(Action::Load {
                        library: lib_idx,
                        preset: preset_idx,
                        into: Some(part),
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
    Some(ui::frame_menu(t, el))
}

// ---------------------------------------------------------------------------
// Unified Top Chrome (ONE search bar, scope chip, ONE facet bar, format bar)
// ---------------------------------------------------------------------------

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
    let mut el = if current {
        ui::region(t, Plane::Control, body)
    } else if ui.hovered(id) {
        ui::region(t, Plane::Panel, body)
    } else {
        body
    };
    if ui.focus_visible(id) {
        el = ui::framed(t, el);
    }
    let el = el
        .cursor(Cursor::Pointer)
        .control(A11y::new(named, "tab").value(if current { "selected" } else { "" }))
        .id(id.to_owned())
        .shrink(0);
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
    let (menu_el, changed) = action_menu_at(ui, t, id, place, &mut shown, rows);
    if !shown {
        *open = None;
    }
    let menu_el = ui::frame_menu(t, menu_el);
    Response {
        changed,
        el: stack![trigger, menu_el].shrink(0),
    }
}

fn top_chrome(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    ctx: BrowserContext,
    local: &mut BrowserUiState,
    cleared_search_by_escape: bool,
    out: &mut Vec<Action>,
) -> El {
    let library_view = app.view.library_view;
    let format = app.view.format;
    let lib_filter = app.view.library_filter;
    let res_filter = local.result_filter;
    let query_trimmed = app.view.search.trim().to_owned();
    let prepared = PreparedQuery::new(&query_trimmed);

    // Unified counts matching the exact visible predicates across all shelves.
    let total_in_scope = app
        .libraries
        .iter()
        .filter(|l| {
            in_format_scope(l, library_view, format)
                && library_passes_filter(l, lib_filter, res_filter)
        })
        .count();

    let starred_count: usize = app
        .libraries
        .iter()
        .enumerate()
        .filter(|(_, l)| in_format_scope(l, library_view, format))
        .map(|(lib_idx, l)| {
            let lib_ok = usize::from(
                l.starred
                    && library_passes_filter(l, lib_filter, res_filter)
                    && (prepared.is_empty()
                        || prepared
                            .score(&[tidy::library(&l.name), l.name.as_str()])
                            .is_some()),
            );
            let presets_ok = l
                .favorites
                .iter()
                .filter(|&&preset_idx| {
                    preset_passes_filters(
                        l,
                        preset_idx,
                        library_view,
                        format,
                        lib_filter,
                        res_filter,
                    ) && (prepared.is_empty()
                        || l.presets.get(preset_idx).is_some_and(|raw| {
                            let name = clean_patch_name(tidy::name(&l.name, raw));
                            prepared
                                .score(&[name, tidy::library(&l.name), raw.as_str()])
                                .is_some()
                        }))
                })
                .count();
            let _ = lib_idx;
            lib_ok + presets_ok
        })
        .sum();

    let recent_count = app
        .recent
        .iter()
        .filter(|&&(lib, preset)| {
            app.libraries.get(lib).is_some_and(|l| {
                preset_passes_filters(l, preset, library_view, format, lib_filter, res_filter)
                    && (prepared.is_empty()
                        || l.presets.get(preset).is_some_and(|raw| {
                            let name = clean_patch_name(tidy::name(&l.name, raw));
                            prepared
                                .score(&[name, tidy::library(&l.name), raw.as_str()])
                                .is_some()
                        }))
            })
        })
        .count();

    let issue_count = app
        .libraries
        .iter()
        .filter(|l| in_format_scope(l, library_view, format) && is_library_issue(l))
        .count()
        + app.scan_issues.len()
        + app.scan_issues_omitted;

    let v = &mut app.view;
    let placeholder = match ctx.mode {
        BrowserMode::Docked => "Search sounds\u{2026}",
        BrowserMode::FullCanvas => "Search all sounds\u{2026}",
    };
    let search = super::search_entry(ui, t, "search", placeholder, &mut v.search);
    if cleared_search_by_escape {
        // `morf_kit_entry` restores its pre-focus buffer on Escape; keep Escape's clear.
        v.search.clear();
        v.preset_search.clear();
    } else if search.changed {
        v.preset_search.clear();
    }

    let folders_btn = icon_button(
        ui,
        "browser-add",
        Icon::Folder,
        "Library Folders\u{2026}",
        false,
    );
    if folders_btn.changed {
        app.shell.settings.active_tab = 1;
        app.shell.open(morf_kit_shell::ShellModal::Settings);
        out.push(Action::OpenLibrarySettings);
    }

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

    let (tile_icon, tile_lit, tile_tip, next_tiles) = match v.tiles {
        Tiles::Compact => (
            Icon::Unified,
            true,
            "Compact rows \u{b7} click for 2-column grid",
            Tiles::Grid,
        ),
        Tiles::Grid => (
            Icon::Grid,
            false,
            "2-column grid \u{b7} click for large cards",
            Tiles::Cards,
        ),
        Tiles::Cards => (
            Icon::Cards,
            false,
            "Large cards \u{b7} click for compact rows",
            Tiles::Compact,
        ),
    };
    let tiles = icon_button(ui, "browser-tiles", tile_icon, tile_tip, tile_lit);
    if tiles.changed {
        v.tiles = next_tiles;
    }

    let mut search_bar_items = vec![
        search.el.grow(1).min_w(0),
        folders_btn.el,
        rescan.el,
        tiles.el,
    ];
    if ctx.mode == BrowserMode::Docked {
        let hide = icon_button(ui, "browser-hide", Icon::Left, "Hide the browser", false);
        if hide.changed {
            v.browser_hidden = true;
        }
        search_bar_items.push(hide.el);
    }

    // Explicit removable scope chip (`In <Library> ×`) when scoped.
    let scope_chip = local.scope_library.and_then(|lib_idx| {
        let l = app.libraries.get(lib_idx)?;
        let title = tidy::library(&l.name);
        let id = "browser-scope-chip";
        let hit = activated(ui, id);
        let el = ui::region(
            t,
            Plane::Control,
            htight([
                ui::text(
                    t,
                    format!("In {title}"),
                    TextSize::Caption,
                    TextTone::Primary,
                ),
                glyph(Icon::Close, SMALL, ink(), false),
            ])
            .pad((TIGHT * 1.5, NOTCH)),
        )
        .cursor(Cursor::Pointer)
        .control(a11y_button(format!("Remove search scope {title}")))
        .tip(format!(
            "Scoped to {title} \u{b7} click to search all libraries"
        ))
        .id(id)
        .shrink(0);
        if hit {
            local.scope_library = None;
        }
        Some(el)
    });

    // Shelf + Issues + Sort/Filter facet row.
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
        let active = v.shelf == shelf && local.result_filter != ResultFilter::Issues;
        let (chip, hit) = shelf_chip(
            ui,
            t,
            id,
            icon,
            lbl,
            (count > 0).then_some(count),
            active,
            format!("{tip_name} ({count})"),
        );
        if hit {
            if local.result_filter == ResultFilter::Issues {
                local.result_filter = ResultFilter::All;
            }
            v.shelf = if toggle && v.shelf == shelf {
                Shelf::All
            } else {
                shelf
            };
        }
        shelf_row.push(chip);
    }

    if issue_count > 0 || local.result_filter == ResultFilter::Issues {
        let active = local.result_filter == ResultFilter::Issues;
        let (chip, hit) = shelf_chip(
            ui,
            t,
            "filter-issues",
            Some(Icon::Warning),
            "Issues",
            (issue_count > 0).then_some(issue_count),
            active,
            format!("Issues ({issue_count}): offline, locked, empty, or scan warnings"),
        );
        if hit {
            local.result_filter = if active {
                ResultFilter::All
            } else {
                ResultFilter::Issues
            };
        }
        shelf_row.push(chip);
    }

    let sort_idx = SORTS.iter().position(|&s| s == v.sort).unwrap_or(0);
    let filter_idx = FILTERS
        .iter()
        .position(|&f| f == v.library_filter)
        .unwrap_or(0);
    let result_idx = RESULT_FILTERS
        .iter()
        .position(|&r| r == local.result_filter)
        .unwrap_or(0);
    let options = framed_sectioned_menu(
        ui,
        t,
        &mut v.menu,
        "filter",
        (Icon::Filter, "Sort and filter"),
        &[
            (
                "Sort by",
                &["Name A–Z", "Name Z–A", "Most presets", "Favorites first"],
                sort_idx,
            ),
            (
                "Libraries",
                &[
                    "All libraries",
                    "Playable only",
                    "Has snapshots",
                    "Locked only",
                ],
                filter_idx,
            ),
            (
                "Items",
                &[
                    "All items",
                    "Instruments",
                    "Snapshots",
                    "User presets",
                    "Issues",
                ],
                result_idx,
            ),
        ],
        v.sort != LibrarySort::NameAsc
            || v.library_filter != LibraryFilter::All
            || local.result_filter != ResultFilter::All,
    );
    match options.changed {
        Some((0, i)) => v.sort = SORTS.get(i).copied().unwrap_or_default(),
        Some((1, i)) => v.library_filter = FILTERS.get(i).copied().unwrap_or_default(),
        Some((_, i)) => local.result_filter = RESULT_FILTERS.get(i).copied().unwrap_or_default(),
        None => {}
    }
    shelf_row.extend([spacer(), options.el]);

    // Format facet bar: one horizontally scrollable list of All + every present format
    // (no truncation or `More` popup).
    let present_formats: Vec<(Format, usize)> = Format::ALL
        .into_iter()
        .filter_map(|fmt| {
            let count = app.libraries.iter().filter(|l| l.format == fmt).count();
            let keep = count > 0 || (v.library_view == LibraryView::Separated && v.format == fmt);
            keep.then_some((fmt, count))
        })
        .collect();
    let format_bar =
        (present_formats.len() > 1 || v.library_view == LibraryView::Separated).then(|| {
            let unified = v.library_view == LibraryView::Unified;
            let mut chip_ids = Vec::with_capacity(present_formats.len() + 1);
            let mut chips = Vec::with_capacity(present_formats.len() + 1);
            let mut scroll_to: Option<String> = None;

            let (all, hit) = format_chip(ui, t, "format-All", "All", None, unified);
            if hit {
                v.library_view = LibraryView::Unified;
                scroll_to = Some("format-All".to_owned());
            }
            chip_ids.push("format-All".to_owned());
            chips.push(all);

            for (fmt, count) in present_formats {
                let lbl = fmt.label();
                let id = format!("format-{lbl}");
                let current = !unified && v.format == fmt;
                let (chip, hit) = format_chip(ui, t, &id, lbl, Some(count), current);
                if hit {
                    if !current {
                        (v.library_view, v.format, v.library) = (LibraryView::Separated, fmt, None);
                        local.scope_library = None;
                    }
                    scroll_to = Some(id.clone());
                }
                chip_ids.push(id);
                chips.push(chip);
            }

            let mut focused_id: Option<String> = None;
            let mut nav_target: Option<usize> = None;
            for (idx, id) in chip_ids.iter().enumerate() {
                if ui.focused(id.as_str()) {
                    focused_id = Some(id.clone());
                }
                for key in focused_keys(ui, id.as_str()) {
                    if key.mods.ctrl || key.mods.alt || key.mods.meta {
                        continue;
                    }
                    match key.key {
                        Key::Right => {
                            nav_target = Some((idx + 1).min(chip_ids.len().saturating_sub(1)));
                        }
                        Key::Left => nav_target = Some(idx.saturating_sub(1)),
                        Key::Home => nav_target = Some(0),
                        Key::End => nav_target = Some(chip_ids.len().saturating_sub(1)),
                        _ => {}
                    }
                }
            }

            if let Some(target_idx) = nav_target
                && let Some(target_id) = chip_ids.get(target_idx)
            {
                ui.focus(target_id.as_str());
                *ui.local::<Option<String>>(FORMAT_BAR_FOCUS_KEY) = Some(target_id.clone());
                follow_x(ui, FORMAT_BAR_ID, target_id);
            } else {
                let prev_focus = ui.local::<Option<String>>(FORMAT_BAR_FOCUS_KEY).clone();
                if focused_id != prev_focus {
                    *ui.local::<Option<String>>(FORMAT_BAR_FOCUS_KEY) = focused_id.clone();
                    if let Some(id) = focused_id.as_deref()
                        && ui.focus_visible(id)
                    {
                        follow_x(ui, FORMAT_BAR_ID, id);
                    }
                } else if let Some(id) = scroll_to {
                    follow_x(ui, FORMAT_BAR_ID, &id);
                }
            }

            let overflows = ui
                .rect(FORMAT_BAR_ITEMS_ID)
                .zip(ui.rect(FORMAT_BAR_ID))
                .is_some_and(|(items, bar)| items.w > bar.w + 0.5);
            let bottom_pad = if overflows { SPACE + NOTCH } else { 0.0 };
            let items = container::cells(t, chips)
                .align(Align::Center)
                .shrink(0)
                .id(FORMAT_BAR_ITEMS_ID);
            row![items]
                .align(Align::Center)
                .pad(edges(0., 0., bottom_pad, 0.))
                .w(Len::Pct(100.))
                .min_w(0)
                .scroll_x()
                .id(FORMAT_BAR_ID)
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

    let progress = scanning
        .as_ref()
        .map(|s| scan_progress_strip(ui, t, s, "scan-cancel", out));

    let mut head_rows = vec![htight(search_bar_items)];
    if let Some(chip) = scope_chip {
        head_rows.push(htight([chip, spacer()]));
    }
    head_rows.push(htight(shelf_row));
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
        morf_kit::rule(t).shrink(0),
    ]
    .align(Align::Stretch)
    .shrink(0)
}

// ---------------------------------------------------------------------------
// Docked Single-Flow Body & Full-Canvas Two-Column Body
// ---------------------------------------------------------------------------

fn docked_body(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    ctx: BrowserContext,
    local: &mut BrowserUiState,
    out: &mut Vec<Action>,
) -> El {
    if app.libraries.is_empty() && app.scan.is_none() {
        return empty(ui, t, app, out);
    }
    if local.result_filter == ResultFilter::Issues {
        return issues_view(ui, t, app, local, out);
    }
    let query = app.view.search.trim().to_owned();
    if !query.is_empty() && app.view.shelf == Shelf::All {
        return global_search_view(ui, t, app, ctx, local, &query, out);
    }
    match app.view.shelf {
        Shelf::Recent => recent_view(ui, t, app, ctx, local, out),
        Shelf::Favorites => favorites_view(ui, t, app, ctx, local, out),
        Shelf::All => {
            if let Some(lib_idx) = app.view.library {
                library_drilldown_view(ui, t, app, ctx, local, lib_idx, true, out)
            } else {
                let width = ctx
                    .width
                    .unwrap_or_else(|| super::browser_width(&app.view, app.width));
                libraries_view(ui, t, app, local, width, false)
            }
        }
    }
}

fn full_canvas_body(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    ctx: BrowserContext,
    local: &mut BrowserUiState,
    out: &mut Vec<Action>,
) -> El {
    if app.libraries.is_empty() && app.scan.is_none() {
        return empty(ui, t, app, out);
    }
    let total_w = ctx
        .width
        .filter(|&w| w > 0.0)
        .or_else(|| {
            ui.rect("browser-column")
                .map(|r| f64::from(r.w))
                .filter(|&w| w > 0.0)
        })
        .unwrap_or_else(|| app.width.max(f64::from(SIDEBAR) * 3.0));

    let default_left = if total_w < f64::from(SIDEBAR) * 3.6 {
        CONTROL * 10.0
    } else {
        SIDEBAR + TIGHT * 4.0
    };
    let min_left = CONTROL * 8.0;
    let max_left = ((total_w * 0.42) as f32).max(min_left + CONTROL);
    let mut left_w = if local.full_left_width > 0.0 {
        local.full_left_width.clamp(min_left, max_left)
    } else {
        default_left.clamp(min_left, max_left)
    };
    let handle = splitter(
        "browser-full-split",
        &mut left_w,
        Edge::Left,
        min_left..=max_left,
    )
    .default_size(default_left)
    .el(ui, t)
    .tip("Drag to resize libraries column, double-click to reset");
    if ui.double_click("browser-full-split") {
        local.full_left_width = 0.0;
    } else if (left_w - default_left).abs() > 0.5 || local.full_left_width > 0.0 {
        local.full_left_width = left_w;
    }

    // Left column: "All libraries" reset row + virtualized library list.
    let all_libs_active = app.view.library.is_none() && local.scope_library.is_none();
    let all_libs_hit = activated(ui, "browser-full-all-libs");
    if all_libs_hit {
        app.view.library = None;
        app.view.folder.clear();
        local.scope_library = None;
    }
    let all_libs_row = ui::item(
        t,
        "browser-full-all-libs",
        all_libs_active,
        all_libs_active.then(|| t.tone(Tone::Accent)),
        ui::text(t, "All libraries", TextSize::Body, TextTone::Primary)
            .grow(1)
            .min_w(0),
        tally(app.libraries.len().to_string(), "", Tone::Dim),
    )
    .w(Len::Pct(100.))
    .control(a11y_button("All libraries"));

    let left_list = libraries_view(ui, t, app, local, f64::from(left_w), true);
    let left_col = col![
        all_libs_row,
        morf_kit::rule(t).shrink(0),
        left_list.grow(1).min_h(0),
    ]
    .w(left_w)
    .shrink(0)
    .h(Len::Pct(100.))
    .align(Align::Stretch)
    .id("browser-full-left");

    // Right column: results/folders/presets.
    let query = app.view.search.trim().to_owned();
    let right_col = if local.result_filter == ResultFilter::Issues {
        issues_view(ui, t, app, local, out)
    } else if !query.is_empty() && app.view.shelf == Shelf::All {
        global_search_view(ui, t, app, ctx, local, &query, out)
    } else {
        match app.view.shelf {
            Shelf::Recent => recent_view(ui, t, app, ctx, local, out),
            Shelf::Favorites => favorites_view(ui, t, app, ctx, local, out),
            Shelf::All => {
                if let Some(lib_idx) = app.view.library {
                    library_drilldown_view(ui, t, app, ctx, local, lib_idx, false, out)
                } else {
                    col![
                        dim("Select a library on the left or type in Search to browse all sounds.")
                            .wrap_text()
                            .w(Len::Pct(100.))
                            .min_w(0)
                            .pad(SPACE * 2.)
                    ]
                    .id("browser-full-placeholder")
                }
            }
        }
    }
    .grow(1)
    .min_w(0)
    .h(Len::Pct(100.))
    .id("browser-full-right");

    row![left_col, handle, right_col]
        .h(Len::Pct(100.))
        .w(Len::Pct(100.))
        .align(Align::Stretch)
        .id("browser-full-body")
}

// ---------------------------------------------------------------------------
// Explicit Action Footer (Honest Preview + Named Add / Replace / Recall)
// ---------------------------------------------------------------------------

fn action_footer(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    ctx: BrowserContext,
    local: &mut BrowserUiState,
    out: &mut Vec<Action>,
) -> El {
    let loading = app.loading.is_some();
    let preview_tip = if ctx.preview_available {
        "Audition selected preset without modifying the rack"
    } else {
        "No preview available \u{b7} audition requires an isolated preview voice"
    };
    let preview_el = ui::text(
        t,
        if ctx.preview_available {
            "Preview"
        } else {
            "No preview"
        },
        TextSize::Caption,
        TextTone::Secondary,
    )
    .pad((TIGHT, 0.0))
    .tip(preview_tip)
    .control(a11y_button(preview_tip.to_owned()))
    .id("browser-preview")
    .shrink(0);

    let Some((lib_idx, preset_idx)) = app.view.picked else {
        return ui::region(
            t,
            Plane::Panel,
            htight([
                preview_el,
                spacer(),
                ui::text(
                    t,
                    "Select a sound to load",
                    TextSize::Caption,
                    TextTone::Secondary,
                ),
            ])
            .align(Align::Center)
            .h(CONTROL + SPACE)
            .pad((SPACE, 0.0)),
        )
        .shrink(0)
        .id("browser-action-footer");
    };

    let plan = resolve_load_intent(
        &app.libraries,
        &app.parts,
        ctx.active_part,
        lib_idx,
        preset_idx,
        local.load_preference,
        local.recall_part,
    );
    let is_instrument = app
        .libraries
        .get(lib_idx)
        .is_some_and(|l| !preset_kind(l, preset_idx).is_recall());

    let mut controls = vec![preview_el, spacer()];

    // When picking a playable instrument with an active part present, offer an
    // explicit mode switch between `Add` and `Replace` (never hidden!).
    if is_instrument
        && plan.is_ready()
        && let Some(active_idx) = ctx.active_part
        && app.parts.get(active_idx).is_some()
    {
        let replace_on = local.load_preference == LoadPreference::Replace;
        let mode_lbl = if replace_on { "Add" } else { "Replace" };
        let mode_btn = ui::press(
            ui,
            t,
            "browser-intent-mode",
            None,
            mode_lbl,
            PressTone::Quiet,
        );
        if mode_btn.changed {
            local.load_preference = if replace_on {
                LoadPreference::Add
            } else {
                LoadPreference::Replace
            };
        }
        controls.push(
            mode_btn
                .el
                .tip(if replace_on {
                    "Switch primary action to Add part"
                } else {
                    "Switch primary action to Replace active part"
                })
                .shrink(0),
        );
    }

    match &plan {
        LoadPlan::Ready { label, detail, .. } => {
            let btn_label = if loading {
                format!("Loading {}%", app.load_progress.percent)
            } else {
                label.clone()
            };
            let primary = ui::press(
                ui,
                t,
                "browser-load-action",
                None,
                &btn_label,
                PressTone::Primary,
            );
            if primary.changed && !loading {
                let path = app
                    .libraries
                    .get(lib_idx)
                    .and_then(|l| l.presets.get(preset_idx))
                    .cloned()
                    .unwrap_or_default();
                if emit_load_plan(&plan, lib_idx, preset_idx, out) {
                    local.loading_target = Some(LoadingTarget {
                        library: lib_idx,
                        preset: preset_idx,
                        path,
                    });
                }
            }
            controls.push(primary.el.tip(detail.clone()).shrink(0));
        }
        LoadPlan::Unavailable {
            reason,
            label,
            detail,
        } => match reason {
            LoadUnavailable::Offline { .. } => {
                let locate = ui::press(
                    ui,
                    t,
                    "browser-footer-locate",
                    None,
                    "Locate\u{2026}",
                    PressTone::Quiet,
                );
                if locate.changed {
                    out.push(Action::Locate(lib_idx));
                }
                controls.push(
                    ui::text(t, "Offline", TextSize::Caption, TextTone::Warning)
                        .tip(detail.clone())
                        .shrink(0),
                );
                controls.push(locate.el.shrink(0));
            }
            _ => {
                controls.push(
                    ui::text(t, label.clone(), TextSize::Caption, TextTone::Warning)
                        .tip(detail.clone())
                        .id("browser-load-unavailable")
                        .shrink(0),
                );
            }
        },
    }

    ui::region(
        t,
        Plane::Panel,
        htight(controls)
            .align(Align::Center)
            .h(CONTROL + SPACE)
            .pad((SPACE, 0.0)),
    )
    .shrink(0)
    .id("browser-action-footer")
}

// ---------------------------------------------------------------------------
// Global Search Results View (Virtualized, Grouped by Library, Full Crumbs)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn global_search_view(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    ctx: BrowserContext,
    local: &mut BrowserUiState,
    query: &str,
    out: &mut Vec<Action>,
) -> El {
    let (search_key, flat_rows, total_hits, matching_libs) = compute_global_search(
        ui,
        &app.libraries,
        app.view.library_view,
        app.view.format,
        app.view.library_filter,
        local.result_filter,
        local.scope_library,
        app.view.sort,
        query,
    );

    if flat_rows.is_empty() {
        return empty_filtered(ui, t, app, local, "No matching sounds");
    }

    let row_h = f64::from(CONTROL);
    let total_items = flat_rows.len();
    let total_h = total_items as f64 * row_h;
    let view_h = ui
        .rect("preset-list")
        .map_or(480.0, |r| f64::from(r.h).max(row_h * 6.0));
    let scroll_y = f64::from(ui.scroll_y("preset-list")).clamp(0.0, (total_h - view_h).max(0.0));
    let start_idx = ((scroll_y / row_h).floor() as usize).saturating_sub(2);
    let end_idx = (start_idx + (view_h / row_h).ceil() as usize + 5).min(total_items);

    let loading = app.loading.is_some();
    let load_label = format!("Loading {}%", app.load_progress.percent);
    let mut visible_els = Vec::with_capacity((end_idx - start_idx) + 2);
    if start_idx > 0 {
        visible_els.push(block(HAIR, start_idx as f64 * row_h).shrink(0));
    }

    let mut starred_toggle: Option<(usize, usize, bool)> = None;
    let mut scope_pick: Option<usize> = None;
    let mut nav_target: Option<usize> = focused_keys(ui, "search")
        .iter()
        .any(|k| k.key == Key::Down)
        .then_some(0);
    let mut typed = String::new();

    for idx in start_idx..end_idx {
        let Some(entry) = flat_rows.get(idx) else {
            continue;
        };
        match *entry {
            FlatSearchRow::GroupHeader { lib, hit_count } => {
                let Some(l) = app.libraries.get(lib) else {
                    continue;
                };
                let id = format!("search-group-{lib}");
                if activated(ui, id.as_str()) {
                    scope_pick = Some(lib);
                }
                let el = search_group_header(
                    t,
                    &id,
                    tidy::library(&l.name),
                    hit_count,
                    l.offline.is_some(),
                    l.protection.is_protected(),
                    query,
                );
                visible_els.push(el);
            }
            FlatSearchRow::Preset { lib, preset, .. } => {
                let Some(l) = app.libraries.get(lib) else {
                    continue;
                };
                let shown = cached_tidy_presets(ui, lib, l);
                let Some(s) = shown.get(preset) else {
                    continue;
                };
                let id = format!("search-hit-{lib}-{preset}");
                let at = (lib, preset);
                let raw_path = l.presets.get(preset).map_or("", String::as_str);
                let tip_path = preset_disk_path(l, preset).unwrap_or_else(|| raw_path.to_owned());
                let display_name = clean_patch_name(&s.name);
                let crumb = s.crumbs.join(" \u{203a} ");
                let picked = app.view.picked == Some(at);
                let slots = loaded_slots(l, preset, &app.parts);
                let is_loading_row = loading
                    && local
                        .loading_target
                        .as_ref()
                        .is_some_and(|tgt| tgt.matches(lib, preset, raw_path));
                let locked_sys = match &l.protection {
                    super::Protection::Open => None,
                    super::Protection::Protected { system, .. } => Some(system.as_str()),
                };
                let plan = resolve_load_intent(
                    &app.libraries,
                    &app.parts,
                    ctx.active_part,
                    lib,
                    preset,
                    local.load_preference,
                    local.recall_part,
                );

                if ui.clicked_with(id.as_str(), Button::Secondary) {
                    app.view.picked = Some(at);
                    open_browser_context_menu(
                        ui,
                        BrowserContextTarget::Preset {
                            library: lib,
                            preset,
                        },
                    );
                }
                interact_preset_row(
                    ui,
                    &id,
                    at,
                    raw_path,
                    &plan,
                    loading,
                    &mut app.view.picked,
                    &mut local.loading_target,
                    out,
                );
                for key in focused_keys(ui, id.as_str()) {
                    match key.key {
                        Key::Down => nav_target = Some(idx + 1),
                        Key::Up => nav_target = idx.checked_sub(1),
                        _ => {}
                    }
                }
                typed.push_str(&typed_on(ui, id.as_str()));

                let spec = PresetRowVisual {
                    name: display_name,
                    path: &tip_path,
                    crumb: &crumb,
                    query,
                    picked,
                    loaded_slots: &slots,
                    loading_label: is_loading_row.then_some(load_label.as_str()),
                    kind_badge: preset_kind(l, preset).badge(),
                    offline: l.offline.is_some(),
                    locked_system: locked_sys,
                };
                let mut row_el = preset_row(t, &id, &spec);
                let fav = l.favorites.contains(&preset);
                if picked || fav {
                    let star_tip = if fav {
                        "Unstar this preset"
                    } else {
                        "Star this preset"
                    };
                    let b =
                        icon_button(ui, format!("fav-{lib}-{preset}"), Icon::Star, star_tip, fav);
                    if b.changed {
                        starred_toggle = Some((lib, preset, !fav));
                    }
                    row_el = row![row_el.grow(1).min_w(0), b.el].align(Align::Center);
                }
                let mut wrapped = if picked {
                    ui::region(t, Plane::Control, row_el)
                } else if ui.hovered(id.as_str()) {
                    ui::region(t, Plane::Panel, row_el)
                } else {
                    row_el
                };
                if ui.focus_visible(id.as_str()) {
                    wrapped = ui::framed(t, wrapped);
                }
                visible_els.push(wrapped);
            }
        }
    }

    if end_idx < total_items {
        visible_els.push(block(HAIR, (total_items - end_idx) as f64 * row_h).shrink(0));
    }

    if let Some((lib, preset, on)) = starred_toggle {
        if let Some(l) = app.libraries.get_mut(lib) {
            l.favorites.retain(|&f| f != preset);
            if on {
                l.favorites.push(preset);
            }
        }
        out.push(Action::StarPreset(lib, preset, on));
    }
    if let Some(lib) = scope_pick {
        local.scope_library = Some(lib);
    }
    type_into(ui, "search", &mut app.view.search, &typed);

    if let Some(target_idx) = nav_target.filter(|&k| k < total_items) {
        let mut focus_idx = target_idx;
        if matches!(
            flat_rows.get(focus_idx),
            Some(FlatSearchRow::GroupHeader { .. })
        ) && focus_idx + 1 < total_items
        {
            focus_idx += 1;
        }
        if let Some(&FlatSearchRow::Preset { lib, preset, .. }) = flat_rows.get(focus_idx) {
            app.view.picked = Some((lib, preset));
            ui.focus(format!("search-hit-{lib}-{preset}").as_str());
            follow(ui, "preset-list", focus_idx as f64 * row_h, row_h);
        }
    }

    let summary_text = format!(
        "{total_hits} {} in {matching_libs} {}",
        if total_hits == 1 { "match" } else { "matches" },
        if matching_libs == 1 {
            "library"
        } else {
            "libraries"
        }
    );
    let summary_bar = ui::region(
        t,
        Plane::Sidebar,
        htight([
            ui::text(t, summary_text, TextSize::Caption, TextTone::Secondary)
                .grow(1)
                .min_w(0),
        ])
        .h(CONTROL)
        .pad((SPACE, 0.0)),
    )
    .shrink(0)
    .id("search-results-summary");

    col![
        summary_bar,
        col(visible_els)
            .scroll()
            .scroll_key(search_key)
            .id("preset-list")
            .min_h(0)
            .grow(1),
    ]
    .align(Align::Stretch)
}

// ---------------------------------------------------------------------------
// Single-Library Drill-Down View (Breadcrumb + Virtualized Folders & Presets)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn library_drilldown_view(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    ctx: BrowserContext,
    local: &mut BrowserUiState,
    lib: usize,
    show_back_to_libs: bool,
    out: &mut Vec<Action>,
) -> El {
    let loading = app.loading.is_some();
    let load_label = format!("Loading {}%", app.load_progress.percent);
    let Some((shown, tidy_key)) = app
        .libraries
        .get(lib)
        .map(|l| (cached_tidy_presets(ui, lib, l), tidy_lib_key(lib, l)))
    else {
        return empty_filtered(ui, t, app, local, "Select a library");
    };

    if app.view.reveal
        && let Some(s) = app
            .view
            .picked
            .filter(|p| p.0 == lib)
            .and_then(|p| shown.get(p.1))
    {
        app.view.folder.clone_from(&s.crumbs);
    }
    if !app.view.folder.is_empty() && !shown.iter().any(|s| s.crumbs.starts_with(&app.view.folder))
    {
        app.view.folder.clear();
    }

    let depth = app.view.folder.len();
    let library_view = app.view.library_view;
    let format = app.view.format;
    let library_filter = app.view.library_filter;
    let result_filter = local.result_filter;

    let filter_key = hash_key(&(
        tidy_key,
        &app.view.folder,
        library_view as u8,
        format as u8,
        library_filter as u8,
        result_filter as u8,
    ));
    let (subfolders, hits): (SubfolderCounts, Arc<Vec<usize>>) = {
        let Some(l) = app.libraries.get(lib) else {
            return empty_filtered(ui, t, app, local, "Select a library");
        };
        let cache = ui.local::<FolderFilterCache>("preset-filter-cache");
        if cache.key != filter_key {
            let mut sub_index: HashMap<&str, usize> = HashMap::new();
            let mut subfolders: Vec<(String, usize)> = Vec::new();
            let mut hits: Vec<usize> = Vec::new();
            for (n, s) in shown.iter().enumerate() {
                if !preset_passes_filters(l, n, library_view, format, library_filter, result_filter)
                {
                    continue;
                }
                if !s.crumbs.starts_with(&app.view.folder) {
                    continue;
                }
                match s.crumbs.get(depth) {
                    Some(sub) => {
                        if let Some(&idx) = sub_index.get(sub.as_str()) {
                            if let Some(entry) = subfolders.get_mut(idx) {
                                entry.1 += 1;
                            }
                        } else {
                            sub_index.insert(sub.as_str(), subfolders.len());
                            subfolders.push((sub.clone(), 1));
                        }
                    }
                    None => hits.push(n),
                }
            }
            cache.key = filter_key;
            cache.subfolders = Arc::new(subfolders);
            cache.hits = Arc::new(hits);
        }
        (Arc::clone(&cache.subfolders), Arc::clone(&cache.hits))
    };

    // Breadcrumb header (`‹ Libraries › <Library>` or `‹ <Library>` + star + offline/lock badges).
    let mut head_items = Vec::new();
    if show_back_to_libs {
        let back_btn = ui::press(
            ui,
            t,
            "browser-back",
            Some(Icon::Left),
            "Back to libraries",
            PressTone::Quiet,
        );
        if back_btn.changed {
            app.view.library = None;
            app.view.folder.clear();
        }
        head_items.push(back_btn.el.shrink(0));
    }

    let mut star_lib_toggle: Option<bool> = None;
    let (lib_title_owned, empty_protected) = {
        let Some(l) = app.libraries.get(lib) else {
            return empty_filtered(ui, t, app, local, "Select a library");
        };
        let lib_title = tidy::library(&l.name);
        let mut crumb_parts = vec![lib_title];
        crumb_parts.extend(app.view.folder.iter().map(String::as_str));
        let crumb_text = crumb_parts.join(" \u{203a} ");

        head_items.push(
            txt(crumb_text.clone())
                .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
                .lines(1)
                .grow(1)
                .min_w(0)
                .tip(crumb_text),
        );
        head_items.push(
            tally(l.presets.len().to_string(), "", Tone::Dim)
                .tip(format!("{} presets", l.presets.len())),
        );

        if let super::Protection::Protected { system, detail } = &l.protection {
            head_items.push(
                card_pill(
                    t,
                    htight([
                        glyph(Icon::Lock, SMALL, Fill::from(amber()), false),
                        tinted(system.clone(), Type::Caption, amber())
                            .text_size(MICRO)
                            .lines(1)
                            .min_w(0),
                    ]),
                )
                .tip(detail.clone())
                .id("library-protection-badge"),
            );
        }
        if let Some(why) = &l.offline {
            head_items.push(
                tinted(format!("Offline \u{b7} {why}"), Type::Caption, amber())
                    .text_size(SMALL)
                    .lines(1)
                    .min_w(0)
                    .tip("Library moved or missing: Locate\u{2026} the folder it is in now")
                    .id("library-offline-badge"),
            );
            let locate = ui::press(
                ui,
                t,
                "library-locate",
                None,
                "Locate\u{2026}",
                PressTone::Quiet,
            );
            if locate.changed {
                out.push(Action::Locate(lib));
            }
            head_items.push(locate.el.shrink(0));
        }

        let star = icon_button(
            ui,
            "star",
            Icon::Star,
            if l.starred {
                "Unstar library"
            } else {
                "Star library"
            },
            l.starred,
        );
        if star.changed {
            star_lib_toggle = Some(!l.starred);
        }
        head_items.push(star.el);

        let empty_prot = match &l.protection {
            super::Protection::Protected { system, detail } if l.presets.is_empty() => {
                Some((system.clone(), detail.clone()))
            }
            _ => None,
        };
        (lib_title.to_owned(), empty_prot)
    };
    if let Some(next) = star_lib_toggle {
        if let Some(l) = app.libraries.get_mut(lib) {
            l.starred = next;
        }
        out.push(Action::Star(lib, next));
    }

    let header = ui::region(
        t,
        Plane::Panel,
        htight(head_items)
            .pad(edges(0., SPACE, 0., SPACE))
            .h(CONTROL)
            .w(Len::Pct(100.)),
    )
    .shrink(0)
    .id("preset-library-header");

    // Virtualized single list of optional back_row + subfolders + presets.
    let has_back = depth > 0;
    let (folder_h, preset_h) = (f64::from(FOLDER), f64::from(CONTROL));
    let total_items = usize::from(has_back) + subfolders.len() + hits.len();
    let total_h =
        (usize::from(has_back) + subfolders.len()) as f64 * folder_h + hits.len() as f64 * preset_h;

    let view_h = ui
        .rect("preset-list")
        .map_or(480.0, |r| f64::from(r.h).max(preset_h * 6.0));
    let scroll_y = f64::from(ui.scroll_y("preset-list")).clamp(0.0, (total_h - view_h).max(0.0));
    let overscan = preset_h * 3.0;
    let (vis_top, vis_bot) = ((scroll_y - overscan).max(0.0), scroll_y + view_h + overscan);

    let mut rows = Vec::new();
    let mut visible_order: Vec<(usize, String)> = Vec::new();
    let mut first_vis_y: Option<f64> = None;
    let mut last_vis_end_y = 0.0_f64;
    let mut y = 0.0_f64;
    let mut item_idx = 0usize;
    let mut open_folder: Option<Vec<String>> = None;
    let mut go_back_to_libs = false;

    if has_back {
        if y + folder_h >= vis_top && y <= vis_bot {
            first_vis_y.get_or_insert(y);
            last_vis_end_y = y + folder_h;
            let id = "folder-up";
            if activated(ui, id) {
                open_folder = app.view.folder.split_last().map(|(_, up)| up.to_vec());
            }
            rows.push(back_row(t, id, &lib_title_owned, &app.view.folder));
            visible_order.push((item_idx, id.to_owned()));
        }
        y += folder_h;
        item_idx += 1;
    }

    for (name, count) in subfolders.iter() {
        if y + folder_h >= vis_top && y <= vis_bot {
            first_vis_y.get_or_insert(y);
            last_vis_end_y = y + folder_h;
            let mut path = app.view.folder.clone();
            path.push(name.clone());
            let id = format!("folder-{}", path.join("/"));
            if ui.clicked_with(id.as_str(), Button::Secondary) {
                let disk_path = app
                    .libraries
                    .get(lib)
                    .and_then(|l| folder_disk_path(l, &path, &shown));
                open_browser_context_menu(
                    ui,
                    BrowserContextTarget::Folder {
                        library: lib,
                        crumbs: path.clone(),
                        disk_path,
                    },
                );
            }
            if activated(ui, id.as_str()) {
                open_folder = Some(path.clone());
            }
            let folder_el = folder_row(&id, name, &path, *count);
            rows.push(if ui.hovered(id.as_str()) {
                ui::region(t, Plane::Panel, folder_el)
            } else {
                folder_el
            });
            visible_order.push((item_idx, id));
        }
        y += folder_h;
        item_idx += 1;
    }

    let presets_start_y = y;
    let mut starred: Option<(usize, bool)> = None;

    for &n in hits.iter() {
        let Some(s) = shown.get(n) else {
            continue;
        };
        if y + preset_h >= vis_top && y <= vis_bot {
            first_vis_y.get_or_insert(y);
            last_vis_end_y = y + preset_h;
            let Some(l) = app.libraries.get(lib) else {
                break;
            };
            let locked_sys = match &l.protection {
                super::Protection::Open => None,
                super::Protection::Protected { system, .. } => Some(system.as_str()),
            };
            let id = format!("preset-{n}");
            let at = (lib, n);
            let raw_path = l.presets.get(n).map_or("", String::as_str);
            let tip_path = preset_disk_path(l, n).unwrap_or_else(|| raw_path.to_owned());
            let display_name = clean_patch_name(&s.name);
            let picked = app.view.picked == Some(at);
            let slots = loaded_slots(l, n, &app.parts);
            let is_loading_row = loading
                && local
                    .loading_target
                    .as_ref()
                    .is_some_and(|tgt| tgt.matches(lib, n, raw_path));
            let plan = resolve_load_intent(
                &app.libraries,
                &app.parts,
                ctx.active_part,
                lib,
                n,
                local.load_preference,
                local.recall_part,
            );
            let kind = preset_kind(l, n);
            let is_offline = l.offline.is_some();
            let fav = l.favorites.contains(&n);

            if ui.clicked_with(id.as_str(), Button::Secondary) {
                app.view.picked = Some(at);
                open_browser_context_menu(
                    ui,
                    BrowserContextTarget::Preset {
                        library: lib,
                        preset: n,
                    },
                );
            }
            interact_preset_row(
                ui,
                &id,
                at,
                raw_path,
                &plan,
                loading,
                &mut app.view.picked,
                &mut local.loading_target,
                out,
            );

            visible_order.push((item_idx, id.clone()));
            let row_key = hash_key(&(
                display_name,
                tip_path.as_str(),
                picked,
                &slots,
                is_loading_row.then_some(load_label.as_str()),
                kind as u8,
                is_offline,
                locked_sys,
            ));
            let mut row_el = ui.memo(
                browser_memo_id("preset-row", (lib << 20) ^ n),
                row_key,
                |_| {
                    preset_row(
                        t,
                        &id,
                        &PresetRowVisual {
                            name: display_name,
                            path: &tip_path,
                            crumb: "",
                            query: "",
                            picked,
                            loaded_slots: &slots,
                            loading_label: is_loading_row.then_some(load_label.as_str()),
                            kind_badge: kind.badge(),
                            offline: is_offline,
                            locked_system: locked_sys,
                        },
                    )
                },
            );

            if picked || fav {
                let tip = if fav {
                    "Unstar this preset"
                } else {
                    "Star this preset"
                };
                let b = icon_button(ui, format!("fav-{n}"), Icon::Star, tip, fav);
                if b.changed {
                    starred = Some((n, !fav));
                }
                row_el = row![row_el.grow(1).min_w(0), b.el].align(Align::Center);
            }
            let mut wrapped = if picked {
                ui::region(t, Plane::Control, row_el)
            } else if ui.hovered(id.as_str()) {
                ui::region(t, Plane::Panel, row_el)
            } else {
                row_el
            };
            if ui.focus_visible(id.as_str()) {
                wrapped = ui::framed(t, wrapped);
            }
            rows.push(wrapped);
        }
        y += preset_h;
        item_idx += 1;
    }

    if total_items > 0 {
        if let Some(top_pad) = first_vis_y.filter(|&tp| tp > 0.5) {
            rows.insert(0, block(HAIR, top_pad).shrink(0));
        }
        let bot_pad = (total_h - last_vis_end_y).max(0.0);
        if bot_pad > 0.5 {
            rows.push(block(HAIR, bot_pad).shrink(0));
        }
        if rows.is_empty() && total_h > 0.0 {
            rows.push(block(HAIR, total_h).shrink(0));
        }
    }

    if let Some((n, on)) = starred {
        if let Some(l) = app.libraries.get_mut(lib) {
            l.favorites.retain(|&f| f != n);
            if on {
                l.favorites.push(n);
            }
        }
        out.push(Action::StarPreset(lib, n, on));
    }

    let mut to = focused_keys(ui, "search")
        .iter()
        .any(|k| k.key == Key::Down)
        .then_some(0usize);
    let mut typed = String::new();
    for (k, id) in &visible_order {
        for key in focused_keys(ui, id.as_str()) {
            match key.key {
                Key::Down => to = Some(*k + 1),
                Key::Up => to = k.checked_sub(1),
                Key::Left if depth > 0 => {
                    open_folder = app.view.folder.split_last().map(|(_, up)| up.to_vec());
                }
                Key::Left if depth == 0 && show_back_to_libs => {
                    go_back_to_libs = true;
                }
                _ => {}
            }
        }
        typed.push_str(&typed_on(ui, id.as_str()));
    }
    type_into(ui, "search", &mut app.view.search, &typed);

    if let Some(k) = to.filter(|&k| k < total_items) {
        let back_count = usize::from(has_back);
        let sub_end = back_count + subfolders.len();
        let (target_id, target_n, top, h) = if has_back && k == 0 {
            ("folder-up".to_owned(), None, 0.0, folder_h)
        } else if k < sub_end {
            let mut path = app.view.folder.clone();
            if let Some((name, _)) = subfolders.get(k - back_count) {
                path.push(name.clone());
            }
            (
                format!("folder-{}", path.join("/")),
                None,
                k as f64 * folder_h,
                folder_h,
            )
        } else {
            let hit_i = k - sub_end;
            let n = hits.get(hit_i).copied().unwrap_or(0);
            (
                format!("preset-{n}"),
                Some(n),
                presets_start_y + hit_i as f64 * preset_h,
                preset_h,
            )
        };
        if let Some(n) = target_n {
            app.view.picked = Some((lib, n));
        }
        ui.focus(target_id.as_str());
        follow(ui, "preset-list", top, h);
    }

    if go_back_to_libs {
        app.view.library = None;
        app.view.folder.clear();
    } else if let Some(path) = open_folder {
        app.view.folder = path;
        ui.set_scroll_y("preset-list", 0.0);
    }
    if app.view.reveal && ui.rect("browser-column").is_some() {
        let want = app.view.picked.filter(|p| p.0 == lib).map(|p| p.1);
        if let Some(hit_i) = want.and_then(|w| hits.iter().position(|&n| n == w)) {
            let top = presets_start_y + hit_i as f64 * preset_h;
            ui.set_scroll_y("preset-list", (top - preset_h * 3.).max(0.) as f32);
        }
        app.view.reveal = false;
    }
    if let Some(p) = app.view.picked.filter(|p| p.0 == lib) {
        match app.view.last.iter_mut().find(|l| l.0 == lib) {
            Some(l) => *l = p,
            None => app.view.last.push(p),
        }
    }

    let list = match (rows.is_empty(), empty_protected) {
        (true, Some((system, detail))) => vtight([
            htight([
                glyph(Icon::Lock, TEXT, Fill::from(amber()), false),
                tinted(
                    format!("Protected library ({system})"),
                    Type::Label,
                    amber(),
                )
                .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
                .lines(1)
                .min_w(0),
            ]),
            dim(detail),
        ])
        .pad(SPACE * 2.)
        .id("library-protection-notice"),
        (true, None) => empty_filtered(ui, t, app, local, "Nothing matches"),
        (false, _) => col(rows)
            .scroll()
            .scroll_key(filter_key)
            .id("preset-list")
            .min_h(0)
            .grow(1),
    };

    col![header, list].align(Align::Stretch)
}

// ---------------------------------------------------------------------------
// Libraries List View (Virtualized; Compact Rows, 2-Column Grid, or Cards)
// ---------------------------------------------------------------------------

fn libraries_view(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    local: &mut BrowserUiState,
    list_w: f64,
    force_compact: bool,
) -> El {
    let Some((content, order_key)) =
        library_grid_content(ui, t, app, local, list_w, false, force_compact)
    else {
        let msg = if app.libraries.is_empty() {
            "No libraries yet"
        } else {
            "Nothing matches"
        };
        return empty_filtered(ui, t, app, local, msg);
    };
    col![content]
        .scroll()
        .scroll_key(order_key)
        .id("library-list")
        .min_h(0)
        .w(Len::Pct(100.))
}

#[allow(clippy::too_many_arguments)]
fn library_grid_content(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    local: &mut BrowserUiState,
    list_w: f64,
    starred_only: bool,
    force_compact: bool,
) -> Option<(El, u64)> {
    let query = app.view.search.trim().to_owned();
    let (library_view, format, filter, sort, chosen_lib) = (
        app.view.library_view,
        app.view.format,
        app.view.library_filter,
        app.view.sort,
        app.view.library,
    );
    let tiles_mode = if force_compact {
        Tiles::Compact
    } else {
        app.view.tiles
    };
    let res_filter = local.result_filter;

    let order_key = hash_key(&(
        libraries_fingerprint(&app.libraries),
        library_view as u8,
        format as u8,
        filter as u8,
        res_filter as u8,
        sort as u8,
        starred_only,
        query.as_str(),
    ));
    let ordered: Arc<[usize]> = {
        let cache = ui.local::<LibOrderCache>("library-order-cache");
        if cache.key != order_key {
            let prepared = PreparedQuery::new(&query);
            let mut matched: Vec<(usize, String, Option<usize>)> = app
                .libraries
                .iter()
                .enumerate()
                .filter(|(_, l)| {
                    in_format_scope(l, library_view, format)
                        && (!starred_only || l.starred)
                        && library_passes_filter(l, filter, res_filter)
                })
                .filter_map(|(i, l)| {
                    let clean_lib = tidy::library(&l.name);
                    if prepared.is_empty() {
                        return Some((i, clean_lib.to_ascii_lowercase(), None));
                    }
                    let score = prepared.score(&[clean_lib, l.name.as_str()])?;
                    Some((i, clean_lib.to_ascii_lowercase(), Some(score)))
                })
                .collect();
            matched.sort_by(|a, b| {
                let la = app.libraries.get(a.0);
                let lb = app.libraries.get(b.0);
                let base = match sort {
                    LibrarySort::NameAsc => a.1.cmp(&b.1),
                    LibrarySort::NameDesc => b.1.cmp(&a.1),
                    LibrarySort::MostPresets => lb
                        .map_or(0, |l| l.presets.len())
                        .cmp(&la.map_or(0, |l| l.presets.len()))
                        .then_with(|| a.1.cmp(&b.1)),
                    LibrarySort::FavoritesFirst => lb
                        .is_some_and(|l| l.starred)
                        .cmp(&la.is_some_and(|l| l.starred))
                        .then_with(|| a.1.cmp(&b.1)),
                };
                match (a.2, b.2) {
                    (Some(sa), Some(sb)) => sb.cmp(&sa).then(base),
                    _ => base,
                }
            });
            cache.key = order_key;
            cache.items = matched.into_iter().map(|(i, _, _)| i).collect();
        }
        Arc::clone(&cache.items)
    };
    if ordered.is_empty() {
        return None;
    }

    let edge_pad = if tiles_mode == Tiles::Compact {
        0.
    } else {
        GRID_PAD
    };
    let (gap, pad) = (f64::from(GRID_GAP), f64::from(edge_pad));
    let inner_w = (list_w - 2. * pad).max(1.);
    let (per_row, cell_w, height) = match tiles_mode {
        Tiles::Compact => (1usize, inner_w, f64::from(LIBRARY_ROW)),
        Tiles::Grid => {
            let fit = 2usize;
            let per_row = (((inner_w + gap) / (f64::from(SIDEBAR) / fit as f64 + gap)).floor()
                as usize)
                .max(fit);
            let cell_w = (inner_w - gap * (per_row.saturating_sub(1)) as f64) / per_row as f64;
            let height = (cell_w / TILE_RATIO).max(f64::from(CONTROL) * 2.5);
            (per_row, cell_w, height)
        }
        Tiles::Cards => {
            let fit = 1usize;
            let per_row = (((inner_w + gap) / (f64::from(SIDEBAR) / fit as f64 + gap)).floor()
                as usize)
                .max(fit);
            let cell_w = (inner_w - gap * (per_row.saturating_sub(1)) as f64) / per_row as f64;
            let height = (cell_w / CARD_RATIO).max(f64::from(CONTROL) * 2.5);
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
    let mut covers = app.covers.as_mut();
    let mut grid_cells = Vec::with_capacity(visible.len());

    for (off, &n) in visible.iter().enumerate() {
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
        for key in focused_keys(ui, id.as_str()) {
            match (key.key, tiles_mode) {
                (Key::Right, Tiles::Compact | Tiles::Cards) => picked = Some(n),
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
        let count = l.presets.len().to_string();
        let name = tidy::library(&l.name);
        let card_key = hash_key(&(
            tiles_mode as u8,
            name,
            count.as_str(),
            l.protection.is_protected(),
            l.offline.as_deref(),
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
                    l.offline.as_deref(),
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
                    l.offline.as_deref(),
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
        if ui.focus_visible(id.as_str()) {
            el = ui::framed(t, el);
        }
        grid_cells.push(el);
    }

    type_into(ui, "search", &mut app.view.search, &typed);
    if let Some(k) = focus.filter(|&k| k < ordered.len()) {
        if let Some(&n) = ordered.get(k) {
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
        if app.view.library != Some(n) {
            app.view.folder.clear();
        }
        app.view.library = Some(n);
        if force_compact && !app.view.search.trim().is_empty() {
            local.scope_library = Some(n);
        }
        let last = app.view.last.iter().find(|l| l.0 == n).copied();
        app.view.picked = last.or(app.view.picked.filter(|p| p.0 == n));
        app.view.reveal = true;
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

// ---------------------------------------------------------------------------
// Favorites, Recent, Issues, and Empty Views (All Unified Predicate)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn preset_ref_rows(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    ctx: BrowserContext,
    local: &mut BrowserUiState,
    entries: &[(String, usize, usize)],
    out: &mut Vec<Action>,
) -> Vec<El> {
    let loading = app.loading.is_some();
    let load_label = format!("Loading {}%", app.load_progress.percent);
    let query = app.view.search.trim().to_owned();
    let prepared = PreparedQuery::new(&query);
    let (library_view, format, lib_filter, res_filter) = (
        app.view.library_view,
        app.view.format,
        app.view.library_filter,
        local.result_filter,
    );

    let mut out_rows = Vec::new();
    for (id, library, preset) in entries {
        let Some(l) = app.libraries.get(*library) else {
            continue;
        };
        if !preset_passes_filters(l, *preset, library_view, format, lib_filter, res_filter) {
            continue;
        }
        let Some(raw_path) = l.presets.get(*preset) else {
            continue;
        };
        let display_name = clean_patch_name(tidy::name(&l.name, raw_path));
        let lib_title = tidy::library(&l.name);
        if !prepared.is_empty()
            && prepared
                .score(&[display_name, lib_title, raw_path.as_str()])
                .is_none()
        {
            continue;
        }
        let at = (*library, *preset);
        let tip_path = preset_disk_path(l, *preset).unwrap_or_else(|| raw_path.clone());
        let picked = app.view.picked == Some(at);
        let slots = loaded_slots(l, *preset, &app.parts);
        let is_loading_row = loading
            && local
                .loading_target
                .as_ref()
                .is_some_and(|tgt| tgt.matches(*library, *preset, raw_path));
        let locked_sys = match &l.protection {
            super::Protection::Open => None,
            super::Protection::Protected { system, .. } => Some(system.as_str()),
        };
        let plan = resolve_load_intent(
            &app.libraries,
            &app.parts,
            ctx.active_part,
            *library,
            *preset,
            local.load_preference,
            local.recall_part,
        );

        if ui.clicked_with(id.as_str(), Button::Secondary) {
            app.view.picked = Some(at);
            open_browser_context_menu(
                ui,
                BrowserContextTarget::Preset {
                    library: *library,
                    preset: *preset,
                },
            );
        }
        interact_preset_row(
            ui,
            id,
            at,
            raw_path,
            &plan,
            loading,
            &mut app.view.picked,
            &mut local.loading_target,
            out,
        );

        let row_el = preset_row(
            t,
            id,
            &PresetRowVisual {
                name: display_name,
                path: &tip_path,
                crumb: lib_title,
                query: &query,
                picked,
                loaded_slots: &slots,
                loading_label: is_loading_row.then_some(load_label.as_str()),
                kind_badge: preset_kind(l, *preset).badge(),
                offline: l.offline.is_some(),
                locked_system: locked_sys,
            },
        );
        let mut wrapped = if picked {
            ui::region(t, Plane::Control, row_el)
        } else if ui.hovered(id.as_str()) {
            ui::region(t, Plane::Panel, row_el)
        } else {
            row_el
        };
        if ui.focus_visible(id.as_str()) {
            wrapped = ui::framed(t, wrapped);
        }
        out_rows.push(wrapped);
    }
    out_rows
}

fn recent_view(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    ctx: BrowserContext,
    local: &mut BrowserUiState,
    out: &mut Vec<Action>,
) -> El {
    let pairs: Vec<(String, usize, usize)> = app
        .recent
        .iter()
        .enumerate()
        .map(|(n, &(lib, preset))| (format!("recent-{n}"), lib, preset))
        .collect();
    let rows = preset_ref_rows(ui, t, app, ctx, local, &pairs, out);
    if rows.is_empty() {
        let msg = if app.view.search.trim().is_empty() {
            "Nothing loaded yet"
        } else {
            "No matching recent presets"
        };
        return empty_filtered(ui, t, app, local, msg);
    }
    vhair(rows).pad(TIGHT).scroll().id("recent-list").min_h(0)
}

fn favorites_view(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    ctx: BrowserContext,
    local: &mut BrowserUiState,
    out: &mut Vec<Action>,
) -> El {
    let list_w = ctx
        .width
        .unwrap_or_else(|| super::browser_width(&app.view, app.width));
    let libs = library_grid_content(ui, t, app, local, list_w, true, true);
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
    let fav_presets = preset_ref_rows(ui, t, app, ctx, local, &pairs, out);
    if libs.is_none() && fav_presets.is_empty() {
        let msg = if app.view.search.trim().is_empty() {
            "Nothing starred yet"
        } else {
            "No matching favorites"
        };
        return empty_filtered(ui, t, app, local, msg);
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

fn issues_view(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    local: &mut BrowserUiState,
    out: &mut Vec<Action>,
) -> El {
    let library_view = app.view.library_view;
    let format = app.view.format;
    let query = app.view.search.trim().to_owned();
    let prepared = PreparedQuery::new(&query);

    let mut rows = Vec::new();
    for (idx, l) in app.libraries.iter().enumerate() {
        if !in_format_scope(l, library_view, format) || !is_library_issue(l) {
            continue;
        }
        let lib_title = tidy::library(&l.name);
        if !prepared.is_empty()
            && prepared
                .score(&[
                    lib_title,
                    l.name.as_str(),
                    l.offline.as_deref().unwrap_or(""),
                ])
                .is_none()
        {
            continue;
        }
        rows.push(issue_library_row(ui, t, idx, l, out));
    }
    for (idx, issue) in app.scan_issues.iter().enumerate() {
        if !prepared.is_empty() && prepared.score(&[issue.as_str()]).is_none() {
            continue;
        }
        rows.push(
            ui::region(
                t,
                Plane::Panel,
                htight([
                    glyph(Icon::Warning, SMALL, Fill::from(warning()), false).shrink(0),
                    dim(issue.clone()).wrap_text().grow(1).min_w(0),
                ])
                .pad((SPACE, TIGHT)),
            )
            .w(Len::Pct(100.))
            .id(format!("scan-issue-{idx}")),
        );
    }

    if app.scan_issues_omitted > 0 {
        rows.push(
            dim(format!(
                "{} more scan issues not listed",
                app.scan_issues_omitted
            ))
            .pad((SPACE, TIGHT))
            .id("scan-issues-omitted"),
        );
    }
    if rows.is_empty() {
        return empty_filtered(ui, t, app, local, "No library or scan issues");
    }
    vhair(rows)
        .pad(SPACE)
        .scroll()
        .id("preset-list")
        .min_h(0)
        .w(Len::Pct(100.))
}

fn empty(ui: &mut Ui, t: &morf_kit::Tokens, app: &App, out: &mut Vec<Action>) -> El {
    // Primary action: Add Folder… (guided onboarding); Auto-Detect Folders secondary.
    let add = ui::press(
        ui,
        t,
        "empty-add-folder",
        None,
        "Add Folder\u{2026}",
        PressTone::Primary,
    );
    if add.changed {
        out.push(Action::AddFolder);
    }
    let detect = ui::press(
        ui,
        t,
        "empty-scan-machine",
        None,
        "Auto-Detect Folders",
        PressTone::Quiet,
    );
    if detect.changed {
        out.push(Action::AutoDetectFolders);
    }
    let said = if app.folders.is_empty() {
        "No libraries indexed yet. Add a library folder, or auto-detect installed locations."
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
    rows.push(hstrip([add.el, detect.el]));
    vgroup(rows)
        .pad(SPACE * 2.)
        .w(Len::Pct(100.))
        .scroll()
        .id("library-empty")
        .min_h(0)
}

fn empty_filtered(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    local: &mut BrowserUiState,
    label_text: &str,
) -> El {
    let filtered = !app.view.search.trim().is_empty()
        || app.view.library_filter != LibraryFilter::All
        || app.view.shelf != Shelf::All
        || local.result_filter != ResultFilter::All
        || local.scope_library.is_some();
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
            app.view.preset_search.clear();
            app.view.library_filter = LibraryFilter::All;
            app.view.shelf = Shelf::All;
            local.result_filter = ResultFilter::All;
            local.scope_library = None;
        }
        items.push(reset.el);
    }
    vgroup(items).align(Align::Start).pad(SPACE * 2.)
}

// ---------------------------------------------------------------------------
// Shared Scan Progress & Folder Row Primitives (used by Browser & Settings)
// ---------------------------------------------------------------------------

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
            format!("{} {libs}", format.label()),
            TextSize::Caption,
            TextTone::Primary,
        )
        .pad((TIGHT, NOTCH * 0.5)),
    )
    .shrink(0)
    .tip(tip)
}

/// Structured library folder row (shared with Settings → Library).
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

#[cfg(test)]
mod tests {
    use super::super::{
        App, Format, Library, LibraryFilter, LibraryView, Loading, Part, Protection, Shelf, view,
    };
    use super::{
        BrowserContext, FORMAT_BAR_ID, FORMAT_BAR_ITEMS_ID, FlatSearchRow, LoadPreference,
        LoadingTarget, ResultFilter, compute_global_search, scan_line, set_load_preference,
        set_loading_target, set_result_filter, set_search_scope, view_full, view_with,
    };
    use crate::theme::{CONTROL, SIDEBAR};
    use morf::{
        A11yRole, Button, Buttons, Input, Key, KeyPress, Mods, PointerInput, Size as ViewSize, Vec2,
    };

    fn render_browser_with_size(
        ui: &mut morf::Ui,
        app: &mut App,
        ctx: BrowserContext,
        size: ViewSize,
        input: Input,
    ) -> Vec<super::Action> {
        let mut actions = Vec::new();
        let t = app.look.kit();
        ui.begin_frame(input, size, 1. / 60.);
        let el = view_with(ui, &t, app, ctx, &mut actions);
        let _ = ui.end_frame(el);
        actions
    }

    fn render_browser(ui: &mut morf::Ui, app: &mut App, ctx: BrowserContext) -> Vec<super::Action> {
        render_browser_with_size(ui, app, ctx, ViewSize::new(1180., 780.), Input::default())
    }

    fn click_surface(
        ui: &mut morf::Ui,
        app: &mut App,
        ctx: BrowserContext,
        id: &str,
    ) -> Vec<super::Action> {
        let r = ui
            .rect(id)
            .unwrap_or_else(|| panic!("surface {id:?} missing"));
        let pos = Vec2::new(r.x + r.w * 0.5, r.y + r.h * 0.5);
        let mut actions = Vec::new();
        for (down, pressed, released) in [
            (Buttons::PRIMARY, Some(Button::Primary), None),
            (Buttons::default(), None, Some(Button::Primary)),
        ] {
            ui.begin_frame(
                Input {
                    pointer: PointerInput {
                        pos: Some(pos),
                        down,
                        pressed,
                        released,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                ViewSize::new(1180., 780.),
                1. / 60.,
            );
            let t = app.look.kit();
            let el = view_with(ui, &t, app, ctx, &mut actions);
            let _ = ui.end_frame(el);
        }
        actions
    }

    #[test]
    fn the_scan_line_says_where_and_how_far() {
        let line = |folder: &str, files, found, machine| {
            let (a, b) = scan_line(&super::super::ScanProgress {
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

    #[test]
    fn docked_single_flow_eliminates_split_and_duplicate_search_and_drills_down() {
        let mut ui = crate::ui();
        let mut app = App {
            width: 1180.,
            libraries: vec![Library {
                name: "Strings".into(),
                format: Format::Kontakt,
                presets: vec!["Long/Sus Soft.nki".into(), "Short/Spiccato.nki".into()],
                ..Library::default()
            }],
            ..App::default()
        };
        let ctx = BrowserContext::docked(None);
        for _ in 0..2 {
            render_browser(&mut ui, &mut app, ctx);
        }
        assert!(ui.rect("browser-split").is_none(), "no vertical splitter");
        assert!(ui.rect("preset-search").is_none(), "no duplicate search");
        assert!(ui.rect("search").is_some(), "unified search exists");
        assert!(ui.rect("library-0").is_some(), "top-level library visible");
        assert!(
            ui.rect("preset-list").is_none(),
            "single scroll region: preset-list not mounted while browsing libraries"
        );

        // Drill into library 0 -> breadcrumb + folder list, no library-list.
        click_surface(&mut ui, &mut app, ctx, "library-0");
        render_browser(&mut ui, &mut app, ctx);
        assert_eq!(app.view.library, Some(0));
        assert!(ui.rect("browser-back").is_some());
        assert!(ui.rect("folder-Long").is_some());
        assert!(ui.rect("library-list").is_none());

        // Back returns to libraries.
        click_surface(&mut ui, &mut app, ctx, "browser-back");
        render_browser(&mut ui, &mut app, ctx);
        assert_eq!(app.view.library, None);
        assert!(ui.rect("library-0").is_some());
    }

    #[test]
    fn global_search_uses_consistent_tidy_counts_and_removable_scope_chip() {
        let mut ui = crate::ui();
        let mut app = App {
            width: 1180.,
            libraries: vec![
                Library {
                    name: "Strings v1.2".into(),
                    format: Format::Kontakt,
                    presets: vec![
                        "Long/Strings Sus Soft.nki".into(),
                        "Long/Strings Sus Wide.nki".into(),
                    ],
                    ..Library::default()
                },
                Library {
                    name: "Brass".into(),
                    format: Format::Uvi,
                    presets: vec!["Horns/Sus Warm.uvip".into()],
                    ..Library::default()
                },
            ],
            ..App::default()
        };
        app.view.search = "Sus".into();
        let ctx = BrowserContext::docked(None);
        for _ in 0..2 {
            render_browser(&mut ui, &mut app, ctx);
        }

        // Verify group header hit counts match exact child counts.
        let (_, rows, total_hits, matching_libs) = compute_global_search(
            &mut ui,
            &app.libraries,
            app.view.library_view,
            app.view.format,
            app.view.library_filter,
            ResultFilter::All,
            None,
            app.view.sort,
            "Sus",
        );
        assert_eq!(matching_libs, 2);
        assert_eq!(total_hits, 3);
        let mut idx = 0;
        while idx < rows.len() {
            if let FlatSearchRow::GroupHeader { hit_count, .. } = rows[idx] {
                let children = rows[idx + 1..]
                    .iter()
                    .take_while(|r| matches!(r, FlatSearchRow::Preset { .. }))
                    .count();
                assert_eq!(
                    hit_count, children,
                    "parent hit count must equal visible children"
                );
                idx += 1 + children;
            } else {
                idx += 1;
            }
        }

        // Pin scope to library 0 -> removable scope chip appears and restricts hits to 2.
        set_search_scope(&mut ui, Some(0));
        for _ in 0..2 {
            render_browser(&mut ui, &mut app, ctx);
        }
        assert!(ui.rect("browser-scope-chip").is_some());
        assert!(ui.rect("search-hit-0-0").is_some());
        assert!(ui.rect("search-hit-1-0").is_none());

        // Click scope chip to remove scope -> library 1 reappears.
        click_surface(&mut ui, &mut app, ctx, "browser-scope-chip");
        render_browser(&mut ui, &mut app, ctx);
        assert!(ui.rect("browser-scope-chip").is_none());
        assert!(ui.rect("search-hit-1-0").is_some());
    }

    #[test]
    fn loading_badge_stays_pinned_to_requested_preset_and_distinct_from_picked_and_loaded() {
        let mut ui = crate::ui();
        let mut app = App {
            width: 1180.,
            libraries: vec![Library {
                name: "Strings".into(),
                format: Format::Kontakt,
                presets: vec![
                    "Sus Soft.nki".into(),
                    "Sus Wide.nki".into(),
                    "Pizzicato.nki".into(),
                ],
                ..Library::default()
            }],
            parts: vec![
                Part {
                    name: "Keys".into(),
                    library: "Piano".into(),
                    ..Part::default()
                },
                Part {
                    name: "Sus Wide.nki".into(),
                    library: "Strings".into(),
                    preset: Some(1),
                    ..Part::default()
                },
            ],
            loading: Some(Loading::New),
            ..App::default()
        };
        app.load_progress.percent = 45;
        app.view.library = Some(0);
        // Request is loading preset 0, while user subsequently picked preset 2, and preset 1 is loaded in Part 02.
        set_loading_target(
            &mut ui,
            Some(LoadingTarget {
                library: 0,
                preset: 0,
                path: "Sus Soft.nki".into(),
            }),
        );
        app.view.picked = Some((0, 2));

        let ctx = BrowserContext::docked(Some(1));
        for _ in 0..2 {
            render_browser(&mut ui, &mut app, ctx);
        }

        assert!(
            ui.rect("preset-0-loading").is_some(),
            "requested preset 0 must display loading indicator"
        );
        assert!(
            ui.rect("preset-2-loading").is_none(),
            "subsequently picked preset 2 must NOT hijack the loading indicator"
        );
        assert!(
            ui.rect("preset-1-loaded").is_some(),
            "loaded preset 1 must show its ✓ 02 badge independently of picked row"
        );
    }

    #[test]
    fn footer_explicit_load_intent_respects_active_part_and_preview_is_non_mutating() {
        let mut ui = crate::ui();
        let mut app = App {
            width: 1180.,
            libraries: vec![Library {
                name: "Strings".into(),
                format: Format::Kontakt,
                presets: vec!["Sus Soft.nki".into(), "Airy.nksn".into()],
                recalls: vec![1],
                ..Library::default()
            }],
            parts: vec![
                Part {
                    name: "Keys".into(),
                    library: "Piano".into(),
                    open: true,
                    ..Part::default()
                },
                Part {
                    name: "Viola".into(),
                    library: "Strings".into(),
                    open: false,
                    ..Part::default()
                },
            ],
            ..App::default()
        };
        app.view.library = Some(0);
        app.view.picked = Some((0, 0));

        // Explicit active_part = Some(1), even though Part 0 is open.
        let ctx = BrowserContext::docked(Some(1));
        for _ in 0..2 {
            render_browser(&mut ui, &mut app, ctx);
        }

        // Honest preview never mutates rack or emits load actions.
        let preview_actions = click_surface(&mut ui, &mut app, ctx, "browser-preview");
        assert!(preview_actions.is_empty());

        // Instrument default = Add part (into: None).
        let add_actions = click_surface(&mut ui, &mut app, ctx, "browser-load-action");
        assert_eq!(
            add_actions,
            vec![super::Action::Load {
                library: 0,
                preset: 0,
                into: None
            }]
        );

        // Switch to Replace -> targets active_part (1), NOT first-open (0).
        set_load_preference(&mut ui, LoadPreference::Replace);
        render_browser(&mut ui, &mut app, ctx);
        let replace_actions = click_surface(&mut ui, &mut app, ctx, "browser-load-action");
        assert_eq!(
            replace_actions,
            vec![super::Action::Replace {
                part: 1,
                library: 0,
                preset: 0
            }]
        );

        // Pick snapshot (preset 1) -> Recall -> 02 Viola (compatible part 1).
        app.view.picked = Some((0, 1));
        render_browser(&mut ui, &mut app, ctx);
        let recall_actions = click_surface(&mut ui, &mut app, ctx, "browser-load-action");
        assert_eq!(
            recall_actions,
            vec![super::Action::Load {
                library: 0,
                preset: 1,
                into: Some(1)
            }]
        );
    }

    #[test]
    fn full_canvas_two_column_and_issues_filter_render_honestly() {
        let mut ui = crate::ui();
        let mut app = App {
            width: 1180.,
            libraries: vec![
                Library {
                    name: "Playable Pack".into(),
                    format: Format::Kontakt,
                    presets: vec!["Init.nki".into()],
                    ..Library::default()
                },
                Library {
                    name: "Missing Pack".into(),
                    format: Format::Kontakt,
                    presets: vec!["Lost.nki".into()],
                    offline: Some("Folder moved".into()),
                    ..Library::default()
                },
                Library {
                    name: "Encrypted Pack".into(),
                    format: Format::Kontakt,
                    presets: vec!["Locked.nki".into()],
                    protection: Protection::Protected {
                        system: "NKX".into(),
                        detail: "Protected container".into(),
                    },
                    ..Library::default()
                },
            ],
            scan_issues: vec!["Unreadable .nki in /mnt/old".into()],
            ..App::default()
        };
        app.view.library = Some(0);
        let mut actions = Vec::new();
        for _ in 0..2 {
            ui.begin_frame(Input::default(), ViewSize::new(1180., 780.), 1. / 60.);
            let el = view_full(&mut ui, &mut app, None, &mut actions);
            let _ = ui.end_frame(el);
        }
        assert!(ui.rect("browser-full-body").is_some());
        assert!(ui.rect("browser-full-left").is_some());
        assert!(ui.rect("browser-full-right").is_some());
        assert!(ui.rect("browser-action-footer").is_some());

        // Playable filter excludes offline & protected packs.
        app.view.library_filter = LibraryFilter::Playable;
        for _ in 0..2 {
            ui.begin_frame(Input::default(), ViewSize::new(1180., 780.), 1. / 60.);
            let el = view_full(&mut ui, &mut app, None, &mut actions);
            let _ = ui.end_frame(el);
        }
        assert!(ui.rect("library-0").is_some());
        assert!(ui.rect("library-1").is_none());
        assert!(ui.rect("library-2").is_none());

        // Issues filter surfaces offline, protected, and scan issues honestly.
        app.view.library_filter = LibraryFilter::All;
        set_result_filter(&mut ui, ResultFilter::Issues);
        for _ in 0..2 {
            ui.begin_frame(Input::default(), ViewSize::new(1180., 780.), 1. / 60.);
            let el = view_full(&mut ui, &mut app, None, &mut actions);
            let _ = ui.end_frame(el);
        }
        assert!(ui.rect("issue-library-1").is_some());
        assert!(ui.rect("issue-locate-1").is_some());
        assert!(ui.rect("issue-library-2").is_some());
        assert!(ui.rect("scan-issue-0").is_some());
        assert!(ui.rect("issue-library-0").is_none());

        // Favorites & Recent respect Playable filter (offline preset hidden when Playable).
        set_result_filter(&mut ui, ResultFilter::All);
        app.libraries[1].favorites.push(0);
        app.recent = vec![(0, 0), (1, 0)];
        app.view.library_filter = LibraryFilter::Playable;
        app.view.shelf = Shelf::Recent;
        for _ in 0..2 {
            ui.begin_frame(Input::default(), ViewSize::new(1180., 780.), 1. / 60.);
            let el = view_full(&mut ui, &mut app, None, &mut actions);
            let _ = ui.end_frame(el);
        }
        assert!(ui.rect("recent-0").is_some());
        assert!(
            ui.rect("recent-1").is_none(),
            "offline recent preset must be excluded under Playable filter"
        );
    }

    fn multi_format_app() -> App {
        let formats = [
            (Format::Kontakt, "Kontakt Pack A"),
            (Format::Kontakt, "Kontakt Pack B"),
            (Format::Uvi, "UVI Pack"),
            (Format::Ample, "Ample Guitar"),
            (Format::Toontrack, "Toontrack Kit"),
            (Format::Kontra, "KONTRA Bank"),
            (Format::Sfz, "SFZ Choir"),
            (Format::Sf2, "SoundFont Keys"),
            (Format::Hydrogen, "Hydrogen Drums"),
        ];
        App {
            width: f64::from(SIDEBAR),
            libraries: formats
                .into_iter()
                .map(|(format, name)| Library {
                    name: name.into(),
                    format,
                    presets: vec![format!("{name}.nki")],
                    ..Library::default()
                })
                .collect(),
            ..App::default()
        }
    }

    #[test]
    fn format_bar_replaces_more_popup_with_genuinely_scrollable_list_in_narrow_layout() {
        let mut ui = crate::ui();
        let mut app = multi_format_app();
        let narrow = ViewSize::new(SIDEBAR, 780.);
        let ctx = BrowserContext::docked(None);
        for _ in 0..3 {
            render_browser_with_size(&mut ui, &mut app, ctx, narrow, Input::default());
        }

        assert!(
            ui.rect("format-more").is_none(),
            "format More popup trigger must be removed"
        );
        let bar = ui.rect(FORMAT_BAR_ID).expect("format-bar mounted");
        let items = ui
            .rect(FORMAT_BAR_ITEMS_ID)
            .expect("format-bar-items mounted");
        assert!(
            bar.x >= 0.0 && bar.x + bar.w <= SIDEBAR + 0.5,
            "format-bar must stay within narrow sidebar ({SIDEBAR}px): {bar:?}"
        );
        assert!(
            bar.h <= CONTROL * 2.0,
            "format-bar must stay single-row without multi-line wrapping: {bar:?}"
        );
        assert!(
            items.w > bar.w + 20.0,
            "all present formats must exceed narrow viewport width to overflow: items={items:?} bar={bar:?}"
        );

        for present in [
            "format-All",
            "format-Kontakt",
            "format-UVI",
            "format-Ample",
            "format-Toontrack",
            "format-KONTRA",
            "format-SFZ",
            "format-SoundFont",
            "format-Hydrogen",
        ] {
            assert!(
                ui.rect(present).is_some(),
                "expected present chip {present}"
            );
        }
        for absent in ["format-Decent Sampler", "format-Samples"] {
            assert!(
                ui.rect(absent).is_none(),
                "zero-count format chip {absent} must stay hidden"
            );
        }

        // Plain vertical mouse wheel over the horizontal-only strip genuinely scrolls it right.
        let wheel_pos = Vec2::new(bar.x + bar.w * 0.5, bar.y + bar.h * 0.25);
        render_browser_with_size(
            &mut ui,
            &mut app,
            ctx,
            narrow,
            Input {
                pointer: PointerInput {
                    pos: Some(wheel_pos),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        render_browser_with_size(
            &mut ui,
            &mut app,
            ctx,
            narrow,
            Input {
                pointer: PointerInput {
                    pos: Some(wheel_pos),
                    ..Default::default()
                },
                wheel: Vec2::new(0.0, 120.0),
                ..Default::default()
            },
        );
        assert!(
            ui.scroll_x(FORMAT_BAR_ID) > 0.0,
            "wheel over format-bar must advance horizontal scroll"
        );
    }

    #[test]
    fn format_bar_supports_keyboard_navigation_auto_scroll_and_accessible_selection() {
        let mut ui = crate::ui();
        ui.set_accessibility(true);
        let mut app = multi_format_app();
        let narrow = ViewSize::new(SIDEBAR, 780.);
        let ctx = BrowserContext::docked(None);
        for _ in 0..3 {
            render_browser_with_size(&mut ui, &mut app, ctx, narrow, Input::default());
        }

        // Accessible role, focusability, counts, and selected state on initial unified view.
        let nodes = ui.access_nodes();
        let all_node = nodes
            .iter()
            .find(|n| n.id.as_str() == "format-All")
            .expect("format-All a11y node");
        assert_eq!(all_node.a11y.role, A11yRole::Tab);
        assert_eq!(all_node.a11y.value.as_deref(), Some("selected"));
        assert!(all_node.focusable);

        let kontakt_node = nodes
            .iter()
            .find(|n| n.id.as_str() == "format-Kontakt")
            .expect("format-Kontakt a11y node");
        assert_eq!(kontakt_node.a11y.role, A11yRole::Tab);
        assert_eq!(kontakt_node.a11y.name, "Kontakt (2)");
        assert_eq!(kontakt_node.a11y.value.as_deref(), Some(""));
        assert!(kontakt_node.focusable);

        let send_key = |ui: &mut morf::Ui, app: &mut App, key: Key| {
            render_browser_with_size(
                ui,
                app,
                ctx,
                narrow,
                Input {
                    keys: vec![KeyPress {
                        key,
                        mods: Mods::default(),
                    }],
                    ..Default::default()
                },
            );
            render_browser_with_size(ui, app, ctx, narrow, Input::default());
        };

        // Focus All, jump to End (Hydrogen) -> focus moves and strip scrolls Hydrogen into view.
        ui.focus("format-All");
        render_browser_with_size(&mut ui, &mut app, ctx, narrow, Input::default());
        send_key(&mut ui, &mut app, Key::End);
        assert!(ui.focused("format-Hydrogen"));
        let bar = ui.rect(FORMAT_BAR_ID).expect("format-bar");
        let hydro = ui.rect("format-Hydrogen").expect("format-Hydrogen");
        assert!(
            ui.scroll_x(FORMAT_BAR_ID) > 0.0,
            "jumping to offscreen format must scroll format-bar"
        );
        assert!(
            hydro.x >= bar.x - 0.5 && hydro.x + hydro.w <= bar.x + bar.w + 0.5,
            "focused format-Hydrogen {hydro:?} must be scrolled into view of {bar:?}"
        );

        // Enter activates Hydrogen filter and updates accessible selected state.
        send_key(&mut ui, &mut app, Key::Enter);
        assert_eq!(app.view.library_view, LibraryView::Separated);
        assert_eq!(app.view.format, Format::Hydrogen);
        assert!(ui.rect("library-8").is_some());
        assert!(ui.rect("library-0").is_none());

        let nodes_after = ui.access_nodes();
        let hydro_node = nodes_after
            .iter()
            .find(|n| n.id.as_str() == "format-Hydrogen")
            .expect("format-Hydrogen a11y node");
        assert_eq!(hydro_node.a11y.value.as_deref(), Some("selected"));
        let all_after = nodes_after
            .iter()
            .find(|n| n.id.as_str() == "format-All")
            .expect("format-All a11y node");
        assert_eq!(all_after.a11y.value.as_deref(), Some(""));

        // Left moves to SoundFont; Home returns to All and scrolls back to start; Enter restores Unified.
        send_key(&mut ui, &mut app, Key::Left);
        assert!(ui.focused("format-SoundFont"));
        send_key(&mut ui, &mut app, Key::Home);
        assert!(ui.focused("format-All"));
        assert!(
            ui.scroll_x(FORMAT_BAR_ID) <= 0.5,
            "Home must scroll format-bar back to start, got {}",
            ui.scroll_x(FORMAT_BAR_ID)
        );
        send_key(&mut ui, &mut app, Key::Enter);
        assert_eq!(app.view.library_view, LibraryView::Unified);
        assert!(ui.rect("library-0").is_some());
    }
}
