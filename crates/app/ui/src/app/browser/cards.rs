use super::super::*;
use super::*;

fn amber() -> Color {
    Color::srgb(0.95, 0.72, 0.28)
}
const FOLDER: f64 = CONTROL + TIGHT;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const COVERS: usize = 4;

fn selection_mark(width: f64, on: bool) -> El {
    block(width, Len::Pct(100.)).fill(if on {
        Fill::from(accent())
    } else {
        Role::Ink.alpha(0.)
    })
}

fn shadow_layer(blur: f64, dy: f64, spread: f64, alpha: f64, t: f64) -> Shadow {
    Shadow {
        blur: blur * t,
        dx: 0.,
        dy: dy * t,
        spread: spread * t,
        fill: Fill::Color(Color::oklcha(0., 0., 0., (alpha * t) as f32)),
        ..Shadow::soft(blur * t)
    }
}

/// A list row that highlights search hits in both its label and library detail.
pub(super) fn searchable_row(
    id: &str,
    (label, detail): (&str, &str),
    query: &str,
    selected: bool,
) -> El {
    let ink = if selected {
        Fill::from(Role::Ink)
    } else {
        secondary()
    };
    interactive(
        row![
            selection_mark(NOTCH, selected),
            marked(label, query, TEXT, ink).grow(1).min_w(0),
            marked(detail, query, SMALL, secondary()).shrink(0),
        ]
        .gap(SPACE)
        .align(Align::Center)
        .pad(kit::edges(0., SPACE, 0., 0.))
        .h(CONTROL)
        .w(Len::Pct(100.))
        .when(selected, |e| e.fill(Role::Raised))
        .focusable()
        .a11y(A11y::Button)
        .named(label.to_owned())
        .tip(format!("{label} · {detail}"))
        .id(id.to_owned()),
    )
}

/// A dark ramp up from a picture's foot, for white text over it.
pub(super) fn scrim(foot: f32) -> El {
    let black = |a: f32| Color::srgb(0., 0., 0.).with_alpha(a);
    block(Len::Pct(100.), Len::Pct(100.)).fill(Gradient::linear(
        180.,
        [
            (0., black(0.)),
            (0.45, black(foot * 0.35)),
            (1., black(foot)),
        ],
    ))
}

/// A library's cover edge to edge, or a deterministic tinted gradient fallback.
pub(super) fn picture(image: Option<Arc<Image>>, height: f64, name: &str) -> El {
    let tile = block(Len::Pct(100.), height);
    if let Some(image) = image {
        return tile.fill(Fill::Image(image, Fit::Cover));
    }
    let hue = name
        .bytes()
        .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    let [r, g, b] = [0, 8, 16].map(|s| 0.14 + 0.16 * ((hue >> s) & 0xff) as f32 / 255.);
    tile.fill(Gradient::linear(
        135.,
        [
            (0., Color::srgb(r, g, b)),
            (1., Color::srgb(r * 0.45, g * 0.45, b * 0.45)),
        ],
    ))
}

pub(super) struct CardState {
    pub(super) chosen: bool,
    pub(super) hovered: bool,
    pub(super) height: f64,
    pub(super) pop: f64,
    pub(super) dim: f64,
}

/// A library tile with cover, scrim, name/count, optional badges, and elevation shadow.
pub(super) fn card(
    id: &str,
    (name, count): (&str, &str),
    protection: &super::super::Protection,
    format_badge: Option<&str>,
    image: Option<Arc<Image>>,
    state: CardState,
    query: &str,
) -> El {
    let CardState {
        chosen,
        hovered,
        height,
        pop,
        dim,
    } = state;
    let small = height < CONTROL * 3.;
    let (size, pad) = if small {
        (TEXT, TIGHT * 1.5)
    } else {
        (TEXT * 1.15, SPACE)
    };
    let foot = row![
        marked(name, query, size, Fill::from(Color::srgb(1., 1., 1.)))
            .grow(1)
            .min_w(0),
        caption(count.to_owned())
            .text_size(SMALL * 0.9)
            .fill(Color::srgb(0.88, 0.88, 0.88))
            .shrink(0),
    ]
    .gap(SPACE)
    .align(Align::Center);

    let mut top_badges = Vec::new();
    if let Some(tag) = format_badge {
        top_badges.push(
            row![
                caption(tag.to_owned())
                    .text_size(SMALL * 0.78)
                    .fill(Color::srgb(0.84, 0.84, 0.88))
            ]
            .align(Align::Center)
            .pad((HAIR, TIGHT))
            .radius(NOTCH)
            .fill(Color::srgb(0.06, 0.06, 0.08).with_alpha(0.72))
            .shrink(0),
        );
    }
    if protection.is_protected() {
        let icon_size = if small { SMALL * 0.95 } else { TEXT * 0.95 };
        top_badges.push(
            row![glyph(Icon::Lock, icon_size, Fill::from(amber()))]
                .align(Align::Center)
                .pad((NOTCH, TIGHT))
                .radius(MARK)
                .fill(Color::srgb(0.08, 0.08, 0.1).with_alpha(0.8))
                .shrink(0),
        );
    }

    let mut inner = Vec::new();
    let top_pad = if top_badges.is_empty() {
        0.
    } else {
        let mut top_row = vec![spacer()];
        top_row.extend(top_badges);
        inner.push(row(top_row).gap(TIGHT * 0.75).align(Align::Center));
        pad
    };
    inner.extend([spacer(), foot]);

    let label = row![
        selection_mark(MARK, chosen),
        col(inner)
            .pad(kit::edges(top_pad, pad, pad, pad))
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

    let mut layers = vec![picture(image, height, name), scrim(0.84), label];
    if dim > 0.005 {
        layers.push(
            block(Len::Pct(100.), Len::Pct(100.))
                .fill(Color::srgb(0.04, 0.04, 0.06).with_alpha(dim as f32)),
        );
    }
    let content = stack(layers).w(Len::Pct(100.)).h(Len::Pct(100.)).clip();
    let lift_t = (pop / POP_SELECTED).clamp(0., 1.);
    let mut card_box = stack![content]
        .w(Len::Pct(100.))
        .h(height)
        .cursor(Cursor::Hand)
        .on(State::FocusVisible, |s| {
            s.stroke(Role::Primary.alpha(0.9)).stroke_width(HAIR)
        })
        .focusable()
        .a11y(A11y::Button)
        .named(a11y_name)
        .id(id.to_owned())
        .shrink(0);

    if lift_t > 0.01 {
        let rim = if chosen {
            0.36
        } else if hovered {
            0.26
        } else {
            0.16
        };
        card_box = card_box
            .shadows([
                shadow_layer(16., 6., 1.5, 0.58, lift_t),
                shadow_layer(4., 2., 0.5, 0.62, lift_t),
            ])
            .stroke(Color::srgb(1., 1., 1.).with_alpha((rim * lift_t) as f32))
            .stroke_width(HAIR);
    }
    card_box
}

pub(super) fn recent(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let (into, loading) = (focused(&app.parts), app.loading.is_some());
    let query = app.view.search.trim().to_owned();
    let (library_view, format) = (app.view.library_view, app.view.format);
    let v = &mut app.view;
    let rows: Vec<El> = app
        .recent
        .iter()
        .enumerate()
        .filter_map(|(n, &(library, preset))| {
            let l = app.libraries.get(library)?;
            if !in_scope(l, library_view, format) {
                return None;
            }
            let path = l.presets.get(preset)?;
            let (name, lib) = (tidy::name(&l.name, path), tidy::library(&l.name));
            if !query.is_empty() && !found(&[name, lib, path], &query) {
                return None;
            }
            let id = format!("recent-{n}");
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
            Some(el)
        })
        .collect();
    if rows.is_empty() {
        let msg = if query.is_empty() {
            "Nothing loaded yet"
        } else {
            "No matching recent presets"
        };
        return empty_libraries(ui, app, msg);
    }
    col(rows)
        .gap(HAIR)
        .pad(TIGHT)
        .scroll()
        .id("recent-list")
        .min_h(0)
}

/// The chosen library's presets under a compact single-row header, one folder at a time.
pub(super) fn presets(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let loading = app.loading.is_some();
    let load_label = format!("{} %", app.load_progress.percent);
    let into = focused(&app.parts);
    let v = &mut app.view;
    let Some((lib, l)) = v
        .library
        .and_then(|n| app.libraries.get_mut(n).map(|l| (n, l)))
    else {
        return col![
            caption("Select a library above to browse its presets")
                .fill(secondary())
                .pad(SPACE * 2.)
        ];
    };

    let search = field(
        ui,
        "preset-search",
        "Search presets and folders",
        &mut v.preset_search,
    );
    let search_el = search.el.pad(kit::edges(TIGHT, SPACE, TIGHT, SPACE));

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
    let locate = l
        .offline
        .is_some()
        .then(|| button(ui, "library-locate", "Locate\u{2026}", false));
    if locate.as_ref().is_some_and(|b| b.changed) {
        out.push(Action::Locate(lib));
    }
    let query = match v.preset_search.trim() {
        "" if !found(&[tidy::library(&l.name), l.name.as_str()], &v.search) => {
            v.search.trim().to_owned()
        }
        own => own.to_owned(),
    };
    let shown = tidy::presets(&l.name, &l.presets);
    let loaded: Vec<&str> = app.parts.iter().map(|p| p.name.as_str()).collect();

    if v.reveal
        && let Some(s) = v.picked.filter(|p| p.0 == lib).and_then(|p| shown.get(p.1))
    {
        v.folder.clone_from(&s.crumbs);
    }
    if !shown.iter().any(|s| s.crumbs.starts_with(&v.folder)) {
        v.folder.clear();
    }
    let depth = v.folder.len();
    let mut subfolders: Vec<(&str, usize)> = Vec::new();
    let mut hits: Vec<(usize, &tidy::Shown)> = Vec::new();
    for (n, s) in shown.iter().enumerate() {
        if !query.is_empty() {
            let mut texts: Vec<&str> = s.crumbs.iter().map(String::as_str).collect();
            texts.push(&s.name);
            if found(&texts, &query) {
                hits.push((n, s));
            }
            continue;
        }
        if !s.crumbs.starts_with(&v.folder) {
            continue;
        }
        match s.crumbs.get(depth) {
            Some(sub) => match subfolders.iter_mut().find(|f| f.0 == sub) {
                Some(f) => f.1 += 1,
                None => subfolders.push((sub, 1)),
            },
            None => hits.push((n, s)),
        }
    }

    let matched = hits.len();
    let mut rows = Vec::new();
    let mut order: Vec<(String, Option<usize>, f64, f64)> = Vec::new();
    let mut y = 0.;
    let mut open = None;
    if depth > 0 && query.is_empty() {
        let id = "folder-up";
        if ui.get(id).activated() {
            open = v.folder.split_last().map(|(_, up)| up.to_vec());
        }
        rows.push(back_row(id, tidy::library(&l.name), &v.folder));
        order.push((id.to_owned(), None, y, FOLDER));
        y += FOLDER;
    }
    for &(name, count) in &subfolders {
        let mut path = v.folder.clone();
        path.push(name.to_owned());
        let id = format!("folder-{}", path.join("/"));
        if ui.get(id.as_str()).activated() {
            open = Some(path.clone());
        }
        rows.push(folder_row(&id, name, &path, count));
        order.push((id, None, y, FOLDER));
        y += FOLDER;
    }
    let mut starred = None;
    for &(n, s) in &hits {
        let id = format!("preset-{n}");
        let at = (lib, n);
        let path = l.presets.get(n).map_or("", String::as_str);
        let file = path.rsplit('/').next().unwrap_or(path);
        let on = loaded.contains(&file) || v.picked == Some(at);
        let busy = loading && v.picked == Some(at);
        let place = s.crumbs.join(" \u{203a} ");
        let detail = if busy {
            load_label.as_str()
        } else if !query.is_empty() {
            place.as_str()
        } else {
            ""
        };
        order.push((id.clone(), Some(n), y, CONTROL));
        y += CONTROL;
        let row = preset_row(&id, (&s.name, path, detail), &query, on);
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
        let star = (v.picked == Some(at) || fav).then(|| {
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
        rows.push(match star {
            Some(star) => row![row.grow(1).min_w(0), star].align(Align::Center),
            None => row,
        });
    }
    if let Some((n, on)) = starred {
        l.favorites.retain(|&f| f != n);
        if on {
            l.favorites.push(n);
        }
        out.push(Action::StarPreset(lib, n, on));
    }

    let mut to = ui
        .keys("preset-search")
        .iter()
        .any(|k| k.key == Key::Down)
        .then_some(0);
    let mut typed = String::new();
    for (k, (id, _, _, _)) in order.iter().enumerate() {
        for key in ui.keys(id.as_str()) {
            match key.key {
                Key::Down => to = Some(k + 1),
                Key::Up => to = k.checked_sub(1),
                Key::Left if query.is_empty() && depth > 0 => {
                    open = v.folder.split_last().map(|(_, up)| up.to_vec());
                }
                _ => {}
            }
        }
        typed.push_str(ui.text(id.as_str()));
    }
    type_into(ui, "preset-search", &mut v.preset_search, &typed);
    if let Some((id, n, top, h)) = to.and_then(|k| order.get(k)) {
        if let Some(n) = n {
            v.picked = Some((lib, *n));
        }
        ui.focus(id.as_str());
        follow(ui, "preset-list", *top, *h);
    }
    if let Some(path) = open {
        v.folder = path;
        ui.set_scroll("preset-list", [0., 0.]);
    }
    if v.reveal && ui.scene().is_some() {
        let want = v.picked.filter(|p| p.0 == lib).map(|p| p.1);
        if let Some((_, _, top, _)) = order.iter().find(|o| o.1.is_some() && o.1 == want) {
            ui.set_scroll("preset-list", [0., (top - CONTROL * 3.).max(0.)]);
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
        body(tidy::library(&l.name).to_owned())
            .text_size(TEXT)
            .text_weight(Weight::SEMIBOLD)
            .fill(Role::Ink)
            .lines(1)
            .grow(1)
            .min_w(0)
            .tip(l.name.clone()),
        caption(count)
            .fill(secondary())
            .lines(1)
            .shrink(0)
            .tip(format!("{} presets", l.presets.len())),
    ];
    if let super::super::Protection::Protected { system, detail } = &l.protection {
        head_items.push(
            row![
                glyph(Icon::Lock, SMALL * 0.85, Fill::from(amber())),
                caption(system.clone())
                    .text_size(SMALL * 0.85)
                    .fill(amber())
                    .lines(1)
                    .min_w(0),
            ]
            .gap(TIGHT * 0.5)
            .align(Align::Center)
            .pad((NOTCH, TIGHT))
            .radius(MARK)
            .fill(Color::srgb(0.08, 0.08, 0.1).with_alpha(0.85))
            .tip(detail.clone())
            .shrink(0)
            .id("library-protection-badge"),
        );
    }
    if let Some(why) = &l.offline {
        head_items.push(
            caption(format!("Offline \u{b7} {why}"))
                .text_size(SMALL * 0.9)
                .fill(amber())
                .lines(1)
                .min_w(0)
                .tip("Library moved or missing: Locate\u{2026} the folder it is in now")
                .id("library-offline-badge"),
        );
    }
    head_items.extend(locate.map(|b| b.el));
    head_items.push(star.el);

    let header = row(head_items)
        .gap(TIGHT)
        .align(Align::Center)
        .pad(kit::edges(TIGHT * 0.5, SPACE, TIGHT * 0.5, SPACE))
        .h(CONTROL + TIGHT)
        .w(Len::Pct(100.))
        .shrink(0)
        .id("preset-library-header");

    let list = match (rows.is_empty(), &l.protection) {
        (true, super::super::Protection::Protected { system, detail }) if l.presets.is_empty() => {
            col![
                row![
                    glyph(Icon::Lock, TEXT, Fill::from(amber())),
                    body(format!("Protected library ({system})"))
                        .text_size(TEXT)
                        .text_weight(Weight::SEMIBOLD)
                        .fill(amber())
                        .lines(1)
                        .min_w(0),
                ]
                .gap(TIGHT)
                .align(Align::Center),
                caption(detail.clone()).fill(secondary()),
            ]
            .gap(TIGHT)
            .pad(SPACE * 2.)
            .id("library-protection-notice")
        }
        (true, _) => {
            let mut empty = vec![caption("Nothing matches").fill(secondary())];
            if !v.preset_search.trim().is_empty() {
                let clear = button(ui, "preset-clear-search", "Clear search", false);
                if clear.changed {
                    v.preset_search.clear();
                }
                empty.push(clear.el);
            }
            col(empty).gap(SPACE).align(Align::Start).pad(SPACE * 2.)
        }
        (false, _) => col(rows).scroll().id("preset-list").min_h(0).grow(1),
    };
    col![
        header,
        search_el,
        list.when(l.offline.is_some(), |e| e.opacity(0.5))
    ]
}

fn folder_row(id: &str, name: &str, path: &[String], count: usize) -> El {
    interactive(
        row![
            glyph(Icon::Folder, TEXT, secondary()),
            body(name.to_owned())
                .text_size(TEXT + HAIR)
                .text_weight(Weight::SEMIBOLD)
                .fill(Role::Ink)
                .lines(1)
                .min_w(0)
                .grow(1),
            caption(count.to_string()).fill(secondary()).shrink(0),
        ]
        .gap(SPACE)
        .align(Align::Center)
        .h(FOLDER)
        .w(Len::Pct(100.))
        .pad((SPACE, 0.)),
    )
    .focusable()
    .a11y(A11y::Button)
    .named(name.to_owned())
    .tip(path.join(" \u{203a} "))
    .id(id.to_owned())
}

fn back_row(id: &str, library: &str, path: &[String]) -> El {
    let Some((here, parents)) = path.split_last() else {
        return spacer();
    };
    let parent = parents.last().map_or(library, String::as_str);
    let mut parts = vec![glyph(Icon::Left, TEXT, secondary())];
    if parents.len() > 1 {
        parts.push(caption("\u{2026} \u{203a}").fill(secondary()).shrink(0));
    }
    parts.extend([
        caption(parent.to_owned())
            .fill(secondary())
            .lines(1)
            .min_w(0)
            .shrink(3),
        caption("\u{203a}").fill(secondary()).shrink(0),
        body(here.clone())
            .text_size(TEXT + HAIR)
            .text_weight(Weight::SEMIBOLD)
            .fill(Role::Ink)
            .lines(1)
            .min_w(0)
            .grow(1),
    ]);
    let whole = std::iter::once(library)
        .chain(path.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" \u{203a} ");
    interactive(
        row(parts)
            .gap(TIGHT)
            .align(Align::Center)
            .h(FOLDER)
            .w(Len::Pct(100.))
            .pad((SPACE, 0.))
            .fill(Role::Ink.alpha(0.04)),
    )
    .focusable()
    .a11y(A11y::Button)
    .named(format!("Back to {parent}"))
    .tip(whole)
    .id(id.to_owned())
}

fn preset_row(id: &str, (name, path, detail): (&str, &str, &str), query: &str, on: bool) -> El {
    interactive(
        row![
            selection_mark(NOTCH, on),
            marked(name, query, TEXT, Fill::from(Role::Ink))
                .grow(1)
                .min_w(0),
            caption(detail.to_owned())
                .fill(secondary())
                .lines(1)
                .min_w(0)
                .shrink(2),
        ]
        .gap(SPACE - NOTCH)
        .align(Align::Center)
        .pad(kit::edges(0., SPACE, 0., 0.))
        .h(CONTROL)
        .w(Len::Pct(100.))
        .when(on, |e| e.fill(Role::Raised))
        .focusable()
        .a11y(A11y::Button)
        .named(name.to_owned())
        .tip(path.to_owned())
        .id(id.to_owned()),
    )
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
    let r = ui.get(id);
    let again = r.clicked
        && *picked == Some((library, preset))
        && clicked.is_some_and(|t| t.elapsed() < DOUBLE_CLICK);
    if again || r.key_activated {
        *clicked = None;
        if !loading {
            out.push(Action::Load {
                library,
                preset,
                into,
            });
        }
    } else if r.clicked {
        *picked = Some((library, preset));
        *clicked = Some(Instant::now());
    }
    if r.dragged && ui.dragging::<Carried>().is_none() {
        *picked = Some((library, preset));
        ui.start_drag(id, Carried { library, preset });
    }
}

/// The first decoded cover picture of a library (requesting up to [`COVERS`]).
pub(crate) fn cover(covers: &mut Pictures, lib: usize, art: &[String]) -> Option<Arc<Image>> {
    let meta = ImageMeta::default();
    art.iter()
        .take(COVERS)
        .enumerate()
        .find_map(|(k, path)| covers.frame(AssetRef(lib * COVERS + k), path, meta, 0, 1.))
}
