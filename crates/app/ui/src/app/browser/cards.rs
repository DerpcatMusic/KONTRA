use super::super::*;
use super::*;
use kontra_design::{
    Type, dim, edges, hstrip, htight, mono_cap, tinted, txt, vgroup, vhair, vtight,
};

fn amber() -> Color {
    palette(LookSet::Kontra).star
}

fn flat_swatch(t: &morf_kit::Tokens, color: Color) -> El {
    let mut flat = t.clone();
    flat.stroke.hairline = 0.0;
    morf_kit::swatch(&flat, color).radius(0)
}

const FOLDER: f32 = CONTROL + NOTCH;
/// A compact library row, its picture edge to edge.
pub(super) const LIBRARY_ROW: f32 = CONTROL + NOTCH;
/// Right of a row's last column: clear of the list's scrollbar.
const GUTTER: f32 = SPACE + TIGHT;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const COVERS: usize = 4;

fn selection_mark(t: &morf_kit::Tokens, width: f32, on: bool) -> El {
    if on {
        flat_swatch(t, t.tone(Tone::Accent))
            .w(width)
            .h(Len::Pct(100.))
    } else {
        block(width, Len::Pct(100.))
    }
    .shrink(0)
}

fn card_pill(t: &morf_kit::Tokens, inner: El) -> El {
    ui::region(t, Plane::Stage, inner.pad((TIGHT, NOTCH))).shrink(0)
}

fn monogram(name: &str) -> String {
    let mut chars = String::with_capacity(2);
    for word in name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        if let Some(c) = word.chars().next() {
            chars.push(c.to_ascii_uppercase());
            if chars.len() >= 2 {
                break;
            }
        }
    }
    if chars.is_empty() {
        "K".to_owned()
    } else {
        chars
    }
}

/// A list row that highlights search hits in both its label and library detail.
pub(super) fn searchable_row(
    t: &morf_kit::Tokens,
    id: &str,
    (label_text, detail): (&str, &str),
    query: &str,
    selected: bool,
) -> El {
    let label_ink = if selected { ink() } else { secondary() };
    let mark = selected.then(|| t.tone(Tone::Accent));
    let lead = marked(label_text, query, f64::from(TEXT), label_ink)
        .grow(1)
        .min_w(0);
    let end = marked(detail, query, f64::from(SMALL), secondary())
        .pad(edges(0., TIGHT, 0., 0.))
        .shrink(0);
    ui::item(t, id, selected, mark, lead, end)
        .w(Len::Pct(100.))
        .control(a11y_button(label_text.to_owned()))
        .tip(format!("{label_text} · {detail}"))
}

/// A dark ramp up from a picture's foot, for white text over it.
pub(super) fn scrim(foot: f32) -> El {
    card_scrim(foot)
        .w(Len::Pct(100.))
        .h(Len::Pct(100.))
        .pass_through()
}

/// A library's cover edge to edge, or a crisp neutral monochrome fallback tile.
pub(super) fn picture(
    t: &morf_kit::Tokens,
    art: Option<Arc<kontra_ui_pictures::Image>>,
    height: f64,
    name: &str,
) -> El {
    if let Some(img) = art {
        return stack![
            image(img.morf())
                .fit(Fit::Cover)
                .filter(ImageFilter::Linear)
                .w(Len::Pct(100.))
                .h(height)
        ]
        .w(Len::Pct(100.))
        .h(height);
    }
    ui::region(
        t,
        Plane::Panel,
        row![ui::text(
            t,
            monogram(name),
            TextSize::Caption,
            TextTone::Secondary
        )]
        .center()
        .w(Len::Pct(100.))
        .h(Len::Pct(100.)),
    )
    .w(Len::Pct(100.))
    .h(height)
}

const KNOWN_PATCH_EXTS: &[&str] = &[
    "nki",
    "nkm",
    "nkb",
    "nksn",
    "uvip",
    "uvim",
    "m5p",
    "sfz",
    "sf2",
    "sf3",
    "sf2p",
    "dspreset",
    "h2drumkit",
    "kontra",
    "s20",
    "sd3p",
    "s3p",
    "s3m",
    "ezd",
    "ezp",
    "acpf",
    "aspreset",
    "amp",
    "ascf",
    "cf",
    "wav",
    "flac",
    "aif",
    "aiff",
    "ogg",
];

/// Strips redundant preset/sample file extensions (and Ample `_DBConfig` suffixes)
/// so patch rows show only the clean human patch name.
pub(super) fn clean_patch_name(raw: &str) -> &str {
    let trimmed = raw.trim();
    let stripped = trimmed
        .rsplit_once('.')
        .and_then(|(stem, ext)| {
            (!stem.is_empty()
                && KNOWN_PATCH_EXTS
                    .iter()
                    .any(|&e| ext.eq_ignore_ascii_case(e)))
            .then_some(stem)
        })
        .unwrap_or(trimmed);
    let lower = stripped.to_ascii_lowercase();
    if let Some(pos) = lower.strip_suffix("_dbconfig")
        && !pos.is_empty()
    {
        stripped.get(..pos.len()).unwrap_or(stripped)
    } else {
        stripped
    }
}

/// Sleek Kontakt-style compact horizontal library row (small cover thumbnail strip,
/// crisp library title, optional format tag & lock badge, and patch count).
#[allow(clippy::too_many_arguments)]
pub(super) fn compact_library_row(
    t: &morf_kit::Tokens,
    id: &str,
    (name, count): (&str, &str),
    protection: &super::super::Protection,
    format_badge: Option<&str>,
    image: Option<Arc<kontra_ui_pictures::Image>>,
    chosen: bool,
    query: &str,
) -> El {
    let thumb = picture(t, image, f64::from(LIBRARY_ROW), name)
        .w(CONTROL * 1.75)
        .h(LIBRARY_ROW)
        .clip()
        .shrink(0);
    let lead = htight([
        thumb,
        marked(name, query, f64::from(TEXT), ink()).grow(1).min_w(0),
    ])
    .grow(1)
    .min_w(0);
    let mut end_parts = Vec::new();
    if protection.is_protected() {
        end_parts.push(glyph(Icon::Lock, SMALL * 0.9, Fill::from(amber()), false).shrink(0));
    }
    if let Some(tag) = format_badge {
        end_parts.push(tally(tag, "WAV", Tone::Dim).text_size(MICRO));
    }
    end_parts.push(tally(count, "0000", Tone::Dim));

    let a11y_name = match protection {
        super::super::Protection::Open => format!("{name}, {count} presets"),
        super::super::Protection::Protected { system, detail } => {
            format!("{name}, {count} presets, locked ({system}): {detail}")
        }
    };
    let mark = chosen.then(|| t.tone(Tone::Accent));
    ui::item(
        t,
        id,
        chosen,
        mark,
        lead,
        htight(end_parts).pad(edges(0., TIGHT, 0., 0.)),
    )
    .h(LIBRARY_ROW)
    .w(Len::Pct(100.))
    .control(a11y_button(a11y_name))
    .tip(format!("{name} · {count} presets"))
}

pub(super) struct CardState {
    pub(super) chosen: bool,
    pub(super) height: f64,
}

/// A library tile with cover, scrim, name/count, and optional badges.
#[allow(clippy::too_many_arguments)]
pub(super) fn card(
    t: &morf_kit::Tokens,
    id: &str,
    (name, count): (&str, &str),
    protection: &super::super::Protection,
    format_badge: Option<&str>,
    image: Option<Arc<kontra_ui_pictures::Image>>,
    state: CardState,
    query: &str,
) -> El {
    let CardState { chosen, height } = state;
    let small = height < f64::from(CONTROL) * 3.;
    let (size, pad) = if small {
        (TEXT, TIGHT * 1.5)
    } else {
        (TEXT * 1.15, SPACE)
    };
    let foot = hstrip([
        marked(name, query, f64::from(size), ink()).grow(1).min_w(0),
        tally(count, "", Tone::Ink),
    ]);

    let mut top_badges = Vec::new();
    if let Some(tag) = format_badge {
        top_badges.push(card_pill(t, mono_cap(tag).text_size(MICRO).lines(1)));
    }
    if protection.is_protected() {
        let icon_size = if small { SMALL * 0.95 } else { TEXT * 0.95 };
        top_badges.push(card_pill(
            t,
            glyph(Icon::Lock, icon_size, Fill::from(amber()), false),
        ));
    }

    let mut inner = Vec::new();
    let top_pad = if top_badges.is_empty() {
        0.0_f32
    } else {
        let mut top_row = vec![spacer()];
        top_row.extend(top_badges);
        inner.push(htight(top_row));
        pad
    };
    inner.extend([spacer(), foot]);

    let label = row![
        selection_mark(t, MARK, chosen),
        col(inner)
            .pad(edges(top_pad, pad, pad, pad))
            .grow(1)
            .min_w(0)
            .h(Len::Pct(100.)),
    ]
    .w(Len::Pct(100.))
    .h(Len::Pct(100.));

    let a11y_name = match protection {
        super::super::Protection::Open => format!("{name}, {count} presets"),
        super::super::Protection::Protected { system, detail } => {
            format!("{name}, {count} presets, locked ({system}): {detail}")
        }
    };

    let content = stack![picture(t, image, height, name), scrim(0.84), label]
        .w(Len::Pct(100.))
        .h(Len::Pct(100.))
        .clip();
    stack![content]
        .w(Len::Pct(100.))
        .h(height)
        .control(a11y_button(a11y_name))
        .id(id.to_owned())
        .shrink(0)
}

#[derive(Default)]
struct TidyPresetCache {
    key: u64,
    shown: Arc<Vec<tidy::Shown>>,
}

type SubfolderCounts = Arc<Vec<(String, usize)>>;

#[derive(Default)]
struct PresetFilterCache {
    key: u64,
    subfolders: SubfolderCounts,
    hits: Arc<Vec<usize>>,
}

fn tidy_cache_key(lib: usize, name: &str, presets: &[String]) -> u64 {
    hash_key(&(
        lib,
        name,
        presets.len(),
        presets.as_ptr() as usize,
        presets.first().map(String::as_str),
        presets.last().map(String::as_str),
    ))
}

pub(super) fn preset_ref_rows(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    entries: &[(String, usize, usize)],
    out: &mut Vec<Action>,
) -> Vec<El> {
    let (into, loading) = (focused(&app.parts), app.loading.is_some());
    let query = app.view.search.trim().to_owned();
    let (library_view, format) = (app.view.library_view, app.view.format);
    let v = &mut app.view;
    entries
        .iter()
        .filter_map(|(id, library, preset)| {
            let l = app.libraries.get(*library)?;
            if !in_scope(l, library_view, format) {
                return None;
            }
            let path = l.presets.get(*preset)?;
            let name = clean_patch_name(tidy::name(&l.name, path));
            let lib = tidy::library(&l.name);
            if !query.is_empty() && !found(&[name, lib, path], &query) {
                return None;
            }
            let at = (*library, *preset);
            if ui.clicked_with(id.as_str(), Button::Secondary) {
                v.picked = Some(at);
                open_browser_context_menu(
                    ui,
                    BrowserContextTarget::Preset {
                        library: *library,
                        preset: *preset,
                    },
                );
            }
            let el = searchable_row(t, id, (name, lib), &query, v.picked == Some(at));
            pick(
                ui,
                id,
                (&mut v.picked, &mut v.clicked),
                at,
                into,
                loading,
                out,
            );
            Some(el)
        })
        .collect()
}

pub(super) fn recent(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
) -> El {
    let pairs: Vec<(String, usize, usize)> = app
        .recent
        .iter()
        .enumerate()
        .map(|(n, &(lib, preset))| (format!("recent-{n}"), lib, preset))
        .collect();
    let rows = preset_ref_rows(ui, t, app, &pairs, out);
    if rows.is_empty() {
        let msg = if app.view.search.trim().is_empty() {
            "Nothing loaded yet"
        } else {
            "No matching recent presets"
        };
        return empty_libraries(ui, t, app, msg);
    }
    vhair(rows).pad(TIGHT).scroll().id("recent-list").min_h(0)
}

/// The chosen library's presets under a compact single-row header, one folder at a time.
pub(super) fn presets(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
) -> El {
    let loading = app.loading.is_some();
    let load_label = format!("{} %", app.load_progress.percent);
    let into = focused(&app.parts);
    let v = &mut app.view;
    let Some((lib, l)) = v
        .library
        .and_then(|n| app.libraries.get_mut(n).map(|l| (n, l)))
    else {
        return col![
            dim("Select a library above to browse its presets")
                .wrap_text()
                .w(Len::Pct(100.))
                .min_w(0)
                .pad(SPACE * 2.)
        ];
    };

    let search = super::super::search_entry(
        ui,
        t,
        "preset-search",
        "Search presets and folders",
        &mut v.preset_search,
    );
    let search_el = row![search.el.grow(1.0).min_w(0)]
        .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
        .w(Len::Pct(100.))
        .shrink(0);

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
        l.starred = !l.starred;
        out.push(Action::Star(lib, l.starred));
    }
    let locate = l.offline.is_some().then(|| {
        ui::press(
            ui,
            t,
            "library-locate",
            None,
            "Locate\u{2026}",
            PressTone::Quiet,
        )
    });
    if locate.as_ref().is_some_and(|b| b.changed) {
        out.push(Action::Locate(lib));
    }
    let query = match v.preset_search.trim() {
        "" if !found(&[tidy::library(&l.name), l.name.as_str()], &v.search) => {
            v.search.trim().to_owned()
        }
        own => own.to_owned(),
    };
    let tidy_key = tidy_cache_key(lib, &l.name, &l.presets);
    let shown: Arc<Vec<tidy::Shown>> = {
        let cache = ui.local::<TidyPresetCache>("preset-tidy-cache");
        if cache.key != tidy_key {
            cache.key = tidy_key;
            cache.shown = Arc::new(tidy::presets(&l.name, &l.presets));
        }
        Arc::clone(&cache.shown)
    };
    let loaded_presets: Vec<usize> = app
        .parts
        .iter()
        .filter(|p| p.library == l.name)
        .filter_map(|p| p.preset)
        .collect();
    let loaded_paths: Vec<&str> = app
        .parts
        .iter()
        .filter(|p| p.preset.is_none() && (p.library.is_empty() || p.library == l.name))
        .map(|p| p.name.as_str())
        .collect();

    if v.reveal
        && let Some(s) = v.picked.filter(|p| p.0 == lib).and_then(|p| shown.get(p.1))
    {
        v.folder.clone_from(&s.crumbs);
    }
    if !v.folder.is_empty() && !shown.iter().any(|s| s.crumbs.starts_with(&v.folder)) {
        v.folder.clear();
    }
    let depth = v.folder.len();
    let filter_key = hash_key(&(tidy_key, &v.folder, query.as_str()));
    let (subfolders, hits): (SubfolderCounts, Arc<Vec<usize>>) = {
        let cache = ui.local::<PresetFilterCache>("preset-filter-cache");
        if cache.key != filter_key {
            let mut sub_index: std::collections::HashMap<&str, usize> =
                std::collections::HashMap::new();
            let mut subfolders: Vec<(String, usize)> = Vec::new();
            let mut hits: Vec<usize> = Vec::new();
            let mut scratch: Vec<&str> = Vec::new();
            for (n, s) in shown.iter().enumerate() {
                if !query.is_empty() {
                    scratch.clear();
                    scratch.extend(s.crumbs.iter().map(String::as_str));
                    scratch.push(&s.name);
                    if found(&scratch, &query) {
                        hits.push(n);
                    }
                    continue;
                }
                if !s.crumbs.starts_with(&v.folder) {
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

    let matched = hits.len();
    let has_back = depth > 0 && query.is_empty();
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
    let mut visible_order: Vec<(usize, String, Option<usize>, f64, f64)> = Vec::new();
    let mut first_vis_y: Option<f64> = None;
    let mut last_vis_end_y = 0.0_f64;
    let mut y = 0.0_f64;
    let mut item_idx = 0usize;
    let mut open = None;

    if has_back {
        if y + folder_h >= vis_top && y <= vis_bot {
            first_vis_y.get_or_insert(y);
            last_vis_end_y = y + folder_h;
            let id = "folder-up";
            if activated(ui, id) {
                open = v.folder.split_last().map(|(_, up)| up.to_vec());
            }
            rows.push(back_row(t, id, tidy::library(&l.name), &v.folder));
            visible_order.push((item_idx, id.to_owned(), None, y, folder_h));
        }
        y += folder_h;
        item_idx += 1;
    }
    for (name, count) in subfolders.iter() {
        if y + folder_h >= vis_top && y <= vis_bot {
            first_vis_y.get_or_insert(y);
            last_vis_end_y = y + folder_h;
            let mut path = v.folder.clone();
            path.push(name.clone());
            let id = format!("folder-{}", path.join("/"));
            if ui.clicked_with(id.as_str(), Button::Secondary) {
                open_browser_context_menu(
                    ui,
                    BrowserContextTarget::Folder {
                        library: lib,
                        crumbs: path.clone(),
                        disk_path: folder_disk_path(l, &path, &shown),
                    },
                );
            }
            if activated(ui, id.as_str()) {
                open = Some(path.clone());
            }
            let folder = folder_row(&id, name, &path, *count);
            rows.push(if ui.hovered(id.as_str()) {
                ui::region(t, Plane::Panel, folder)
            } else {
                folder
            });
            visible_order.push((item_idx, id, None, y, folder_h));
        }
        y += folder_h;
        item_idx += 1;
    }
    let presets_start_y = y;
    let mut starred = None;
    for &n in hits.iter() {
        let Some(s) = shown.get(n) else {
            continue;
        };
        if y + preset_h >= vis_top && y <= vis_bot {
            first_vis_y.get_or_insert(y);
            last_vis_end_y = y + preset_h;
            let id = format!("preset-{n}");
            let at = (lib, n);
            if ui.clicked_with(id.as_str(), Button::Secondary) {
                v.picked = Some(at);
                open_browser_context_menu(
                    ui,
                    BrowserContextTarget::Preset {
                        library: lib,
                        preset: n,
                    },
                );
            }
            let path = l.presets.get(n).map_or("", String::as_str);
            let tip_path = preset_disk_path(l, n).unwrap_or_else(|| path.to_owned());
            let display_name = clean_patch_name(&s.name);
            let on =
                loaded_presets.contains(&n) || loaded_paths.contains(&path) || v.picked == Some(at);
            let busy = loading && v.picked == Some(at);
            let place = if !busy && !query.is_empty() {
                s.crumbs.last().map_or("", String::as_str)
            } else {
                ""
            };
            let detail = if busy { load_label.as_str() } else { place };
            visible_order.push((item_idx, id.clone(), Some(n), y, preset_h));
            let row_key = hash_key(&(display_name, tip_path.as_str(), detail, query.as_str(), on));
            let row = ui.memo(
                browser_memo_id("preset-row", (lib << 20) ^ n),
                row_key,
                |_| preset_row(t, &id, (display_name, &tip_path, detail), &query, on),
            );
            pick(
                ui,
                &id,
                (&mut v.picked, &mut v.clicked),
                at,
                into,
                loading,
                out,
            );
            let fav = l.favorites.contains(&n);
            let star_el = (v.picked == Some(at) || fav).then(|| {
                let tip = if fav {
                    "Unstar this preset"
                } else {
                    "Star this preset"
                };
                let b = icon_button(ui, format!("fav-{n}"), Icon::Star, tip, fav);
                if b.changed {
                    starred = Some((n, !fav));
                }
                b.el
            });
            let row = match star_el {
                Some(star_el) => row![row.grow(1).min_w(0), star_el].align(Align::Center),
                None => row,
            };
            // Selected rows sit on `Plane::Control`; hover subtly lifts to `Plane::Panel`.
            rows.push(if on {
                ui::region(t, Plane::Control, row)
            } else if ui.hovered(id.as_str()) {
                ui::region(t, Plane::Panel, row)
            } else {
                row
            });
        }
        y += preset_h;
        item_idx += 1;
    }
    if total_items > 0 {
        if let Some(top_pad) = first_vis_y.filter(|&t| t > 0.5) {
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
        l.favorites.retain(|&f| f != n);
        if on {
            l.favorites.push(n);
        }
        out.push(Action::StarPreset(lib, n, on));
    }

    let mut to = focused_keys(ui, "preset-search")
        .iter()
        .any(|k| k.key == Key::Down)
        .then_some(0usize);
    let mut typed = String::new();
    for (k, id, _, _, _) in &visible_order {
        for key in focused_keys(ui, id.as_str()) {
            match key.key {
                Key::Down => to = Some(*k + 1),
                Key::Up => to = k.checked_sub(1),
                Key::Left if query.is_empty() && depth > 0 => {
                    open = v.folder.split_last().map(|(_, up)| up.to_vec());
                }
                _ => {}
            }
        }
        typed.push_str(&typed_on(ui, id.as_str()));
    }
    type_into(ui, "preset-search", &mut v.preset_search, &typed);
    if let Some(k) = to.filter(|&k| k < total_items) {
        let back_count = usize::from(has_back);
        let sub_end = back_count + subfolders.len();
        let (target_id, target_n, top, h) = if has_back && k == 0 {
            ("folder-up".to_owned(), None, 0.0, folder_h)
        } else if k < sub_end {
            let mut path = v.folder.clone();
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
            v.picked = Some((lib, n));
        }
        ui.focus(target_id.as_str());
        follow(ui, "preset-list", top, h);
    }
    if let Some(path) = open {
        v.folder = path;
        ui.set_scroll_y("preset-list", 0.0);
    }
    if v.reveal && ui.rect("browser-column").is_some() {
        let want = v.picked.filter(|p| p.0 == lib).map(|p| p.1);
        if let Some(hit_i) = want.and_then(|w| hits.iter().position(|&n| n == w)) {
            let top = presets_start_y + hit_i as f64 * preset_h;
            ui.set_scroll_y("preset-list", (top - preset_h * 3.).max(0.) as f32);
        }
        v.reveal = false;
    }
    if let Some(p) = v.picked.filter(|p| p.0 == lib) {
        match v.last.iter_mut().find(|l| l.0 == lib) {
            Some(l) => *l = p,
            None => v.last.push(p),
        }
    }

    let count = if query.is_empty() {
        l.presets.len().to_string()
    } else {
        format!("{matched}/{}", l.presets.len())
    };
    let mut head_items = vec![
        txt(tidy::library(&l.name))
            .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
            .lines(1)
            .grow(1)
            .min_w(0)
            .tip(l.name.clone()),
        tally(count, "", Tone::Dim).tip(format!("{} presets", l.presets.len())),
    ];
    if let super::super::Protection::Protected { system, detail } = &l.protection {
        head_items.push(
            card_pill(
                t,
                htight([
                    glyph(Icon::Lock, SMALL * 0.85, Fill::from(amber()), false),
                    tinted(system.clone(), Type::Caption, amber())
                        .text_size(SMALL * 0.85)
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
                .text_size(SMALL * 0.9)
                .lines(1)
                .min_w(0)
                .tip("Library moved or missing: Locate\u{2026} the folder it is in now")
                .id("library-offline-badge"),
        );
    }
    head_items.extend(locate.map(|b| b.el));
    head_items.push(star.el);

    let header = htight(head_items)
        .pad(edges(0., SPACE, 0., SPACE))
        .h(CONTROL)
        .w(Len::Pct(100.))
        .shrink(0)
        .id("preset-library-header");

    let list = match (rows.is_empty(), &l.protection) {
        (true, super::super::Protection::Protected { system, detail }) if l.presets.is_empty() => {
            vtight([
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
                dim(detail.clone()),
            ])
            .pad(SPACE * 2.)
            .id("library-protection-notice")
        }
        (true, _) => {
            let mut empty = vec![ui::text(
                t,
                "Nothing matches",
                TextSize::Caption,
                TextTone::Secondary,
            )];
            if !v.preset_search.trim().is_empty() {
                let clear = ui::press(
                    ui,
                    t,
                    "preset-clear-search",
                    None,
                    "Clear search",
                    PressTone::Quiet,
                );
                if clear.changed {
                    v.preset_search.clear();
                }
                empty.push(clear.el);
            }
            vgroup(empty).align(Align::Start).pad(SPACE * 2.)
        }
        (false, _) => col(rows)
            .scroll()
            .scroll_key(filter_key)
            .id("preset-list")
            .min_h(0)
            .grow(1),
    };
    col![header, search_el, list]
}

fn folder_row(id: &str, name: &str, path: &[String], count: usize) -> El {
    hstrip([
        glyph(Icon::Folder, TEXT, secondary(), false),
        txt(name)
            .text_size(TEXT + HAIR)
            .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
            .lines(1)
            .min_w(0)
            .grow(1),
        tally(count.to_string(), "", Tone::Dim),
    ])
    .h(FOLDER)
    .w(Len::Pct(100.))
    .pad(edges(0., GUTTER, 0., SPACE))
    .control(a11y_button(name.to_owned()))
    .tip(path.join(" \u{203a} "))
    .id(id.to_owned())
}

fn back_row(t: &morf_kit::Tokens, id: &str, library: &str, path: &[String]) -> El {
    let Some((here, parents)) = path.split_last() else {
        return spacer();
    };
    let parent = parents.last().map_or(library, String::as_str);
    let mut parts = vec![glyph(Icon::Left, TEXT, secondary(), false)];
    if parents.len() > 1 {
        parts.push(dim("\u{2026} \u{203a}").shrink(0));
    }
    parts.extend([
        dim(parent).lines(1).min_w(0).shrink(3),
        dim("\u{203a}").shrink(0),
        txt(here.clone())
            .text_size(TEXT + HAIR)
            .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
            .lines(1)
            .min_w(0)
            .grow(1),
    ]);
    let whole = std::iter::once(library)
        .chain(path.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" \u{203a} ");
    ui::region(
        t,
        Plane::Panel,
        htight(parts).h(FOLDER).w(Len::Pct(100.)).pad((SPACE, 0.0)),
    )
    .control(a11y_button(format!("Back to {parent}")))
    .tip(whole)
    .id(id.to_owned())
}

fn preset_row(
    t: &morf_kit::Tokens,
    id: &str,
    (name, path, detail): (&str, &str, &str),
    query: &str,
    on: bool,
) -> El {
    let mark = on.then(|| t.tone(Tone::Accent));
    let lead = marked(name, query, f64::from(TEXT), ink()).grow(1).min_w(0);
    let end = ui::text(t, detail, TextSize::Caption, TextTone::Secondary)
        .pad(edges(0., TIGHT, 0., 0.))
        .shrink(2);
    ui::item(t, id, on, mark, lead, end)
        .w(Len::Pct(100.))
        .control(a11y_button(name.to_owned()))
        .tip(path.to_owned())
}

/// The focused part: the first one open, else the first.
pub(crate) fn focused(parts: &[super::super::Part]) -> Option<usize> {
    parts
        .iter()
        .position(|p| p.open)
        .or_else(|| (!parts.is_empty()).then_some(0))
}

/// A preset on its way from the browser to the rack.
pub(crate) struct Carried {
    pub library: usize,
    pub preset: usize,
}

/// Click selects a preset row, double-click/Enter loads it, drag carries it to the rack.
pub(super) fn pick(
    ui: &mut Ui,
    id: &str,
    (picked, clicked): (&mut Option<(usize, usize)>, &mut Option<Instant>),
    (library, preset): (usize, usize),
    into: Option<usize>,
    loading: bool,
    out: &mut Vec<Action>,
) {
    let is_clicked = ui.clicked(id);
    let key_activated = activated(ui, id) && !is_clicked;
    let again = is_clicked
        && *picked == Some((library, preset))
        && clicked.is_some_and(|t| t.elapsed() < DOUBLE_CLICK);
    if again || key_activated {
        *clicked = None;
        if !loading {
            out.push(Action::Load {
                library,
                preset,
                into,
            });
        }
    } else if is_clicked {
        *picked = Some((library, preset));
        *clicked = Some(Instant::now());
    }
    if ui.dragged(id) && ui.dragging::<Carried>().is_none() {
        *picked = Some((library, preset));
        ui.start_drag(id, Carried { library, preset });
    }
}

/// The first decoded cover picture of a library (requesting up to [`COVERS`]), whole: the rack's
/// banners fade out over their full width.
pub(crate) fn cover(
    covers: &mut Pictures,
    lib: usize,
    art: &[String],
) -> Option<Arc<kontra_ui_pictures::Image>> {
    let meta = ImageMeta::default();
    art.iter()
        .take(COVERS)
        .enumerate()
        .find_map(|(k, path)| covers.frame(AssetRef(lib * COVERS + k), path, meta, 0, 1.))
}

/// [`cover`] for a card of the browser: the left of a wide Kontakt wallpaper, where its logo is.
pub(super) fn cover_thumb_art(
    covers: &mut Pictures,
    lib: usize,
    art: &[String],
) -> Option<Arc<kontra_ui_pictures::Image>> {
    let img = cover(covers, lib, art)?;
    if img.width > img.height.saturating_mul(2) && img.height > 0 {
        let target_w = img.height.saturating_mul(2);
        if let Some(cropped) = covers.cropped(&img, (0, 0), (target_w, img.height)) {
            return Some(cropped);
        }
    }
    Some(img)
}

#[cfg(test)]
mod tests {
    use super::super::super::{App, Library, Part};

    #[test]
    fn loaded_preset_matching_distinguishes_duplicate_filenames_across_paths_and_libraries() {
        let app = App {
            libraries: vec![
                Library {
                    name: "Strings".into(),
                    presets: vec!["FolderA/Init.nki".into(), "FolderB/Init.nki".into()],
                    ..Library::default()
                },
                Library {
                    name: "Brass".into(),
                    presets: vec!["FolderA/Init.nki".into()],
                    ..Library::default()
                },
            ],
            parts: vec![Part {
                name: "Init.nki".into(),
                library: "Strings".into(),
                preset: Some(0),
                ..Part::default()
            }],
            ..App::default()
        };
        let check = |lib: usize, n: usize| {
            let l = &app.libraries[lib];
            let loaded_presets: Vec<usize> = app
                .parts
                .iter()
                .filter(|p| p.library == l.name)
                .filter_map(|p| p.preset)
                .collect();
            let loaded_paths: Vec<&str> = app
                .parts
                .iter()
                .filter(|p| p.preset.is_none() && (p.library.is_empty() || p.library == l.name))
                .map(|p| p.name.as_str())
                .collect();
            let path = l.presets[n].as_str();
            loaded_presets.contains(&n) || loaded_paths.contains(&path)
        };
        assert!(check(0, 0), "exact (library, preset) match must be loaded");
        assert!(
            !check(0, 1),
            "different subfolder with identical bare filename must NOT match"
        );
        assert!(
            !check(1, 0),
            "different library with identical path/filename must NOT match"
        );
    }
}
