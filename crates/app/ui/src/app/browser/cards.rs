//! Browser row, tile, breadcrumb, and interaction primitives.
//!
//! Enforces KONTRA's typography floor (`>= MICRO` = 10 px, `SMALL` = 11 px,
//! `TEXT` = 12 px), separates `picked` vs `loaded` (`✓ 02`) vs `loading` vs
//! `offline/locked` visual states, and uses MORF's native deterministic
//! `ui.double_click` + keyboard `activated` instead of wall-clock click timers.

use super::super::*;
use super::intent::{LoadPlan, LoadingTarget, emit_load_plan, format_loaded_badge};
use super::*;
use kontra_design::{Type, dim, edges, hstrip, htight, tinted, txt, vtight};

pub(super) fn amber() -> Color {
    palette(LookSet::Kontra).star
}

fn flat_swatch(t: &morf_kit::Tokens, color: Color) -> El {
    let mut flat = t.clone();
    flat.stroke.hairline = 0.0;
    morf_kit::swatch(&flat, color).radius(0)
}

pub(super) const FOLDER: f32 = CONTROL + NOTCH;
/// A compact library row, its picture edge to edge.
pub(super) const LIBRARY_ROW: f32 = CONTROL + NOTCH;
/// Right of a row's last column: clear of the list's scrollbar.
const GUTTER: f32 = SPACE + TIGHT;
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

pub(super) fn card_pill(t: &morf_kit::Tokens, inner: El) -> El {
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

/// Strips redundant preset/sample file extensions (delegates to [`tidy::clean_name`]
/// so search matching, hit counts, and visible labels normalize identically).
pub(super) fn clean_patch_name(raw: &str) -> &str {
    tidy::clean_name(raw)
}

/// Compact horizontal library row with cover thumbnail, highlighted name,
/// honest offline/locked status, and patch count.
#[allow(clippy::too_many_arguments)]
pub(super) fn compact_library_row(
    t: &morf_kit::Tokens,
    id: &str,
    (name, count): (&str, &str),
    protection: &super::super::Protection,
    offline: Option<&str>,
    image: Option<Arc<kontra_ui_pictures::Image>>,
    chosen: bool,
    query: &str,
) -> El {
    let thumb = picture(t, image, f64::from(LIBRARY_ROW), name)
        .w(CONTROL * 1.75)
        .h(LIBRARY_ROW)
        .clip()
        .shrink(0);
    let name_ink = if offline.is_some() {
        secondary()
    } else {
        ink()
    };
    let lead = htight([
        thumb,
        marked(name, query, f64::from(TEXT), name_ink)
            .grow(1)
            .min_w(0),
    ])
    .grow(1)
    .min_w(0);

    let mut end_parts = Vec::new();
    if offline.is_some() {
        end_parts.push(
            ui::text(t, "Offline", TextSize::Caption, TextTone::Warning)
                .shrink(0)
                .id(format!("{id}-offline")),
        );
    }
    if protection.is_protected() {
        end_parts.push(glyph(Icon::Lock, SMALL, Fill::from(amber()), false).shrink(0));
    }
    if offline.is_none() {
        end_parts.push(tally(count, "0000", Tone::Dim));
    }

    let a11y_name = match (offline, protection) {
        (Some(why), _) => format!("{name}, offline ({why})"),
        (None, super::super::Protection::Open) => format!("{name}, {count} presets"),
        (None, super::super::Protection::Protected { system, detail }) => {
            format!("{name}, {count} presets, locked ({system}): {detail}")
        }
    };
    let tip = match offline {
        Some(why) => format!("{name} \u{b7} Offline: {why}"),
        None => format!("{name} \u{b7} {count} presets"),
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
    .tip(tip)
}

pub(super) struct CardState {
    pub(super) chosen: bool,
    pub(super) height: f64,
}

/// A library tile with cover, scrim, name/count, and optional offline/locked status badges.
#[allow(clippy::too_many_arguments)]
pub(super) fn card(
    t: &morf_kit::Tokens,
    id: &str,
    (name, count): (&str, &str),
    protection: &super::super::Protection,
    offline: Option<&str>,
    image: Option<Arc<kontra_ui_pictures::Image>>,
    state: CardState,
    query: &str,
) -> El {
    let CardState { chosen, height } = state;
    let small = height < f64::from(CONTROL) * 3.;
    let (size, pad) = if small {
        (TEXT, TIGHT * 1.5)
    } else {
        (TEXT + HAIR, SPACE)
    };
    let foot = hstrip([
        marked(name, query, f64::from(size), ink()).grow(1).min_w(0),
        tally(count, "", Tone::Ink),
    ]);

    let mut top_badges = Vec::new();
    if offline.is_some() {
        top_badges.push(card_pill(
            t,
            ui::text(t, "Offline", TextSize::Caption, TextTone::Warning),
        ));
    }
    if protection.is_protected() {
        let icon_size = if small { SMALL } else { TEXT };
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

    let a11y_name = match (offline, protection) {
        (Some(why), _) => format!("{name}, offline ({why})"),
        (None, super::super::Protection::Open) => format!("{name}, {count} presets"),
        (None, super::super::Protection::Protected { system, detail }) => {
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

pub(super) fn folder_row(id: &str, name: &str, path: &[String], count: usize) -> El {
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

pub(super) fn back_row(t: &morf_kit::Tokens, id: &str, library: &str, path: &[String]) -> El {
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

/// Clickable library group header rendered inside global search results.
/// Clicking scopes search to that library (showing the removable `In <Library> ×` chip).
pub(super) fn search_group_header(
    t: &morf_kit::Tokens,
    id: &str,
    library_name: &str,
    hit_count: usize,
    offline: bool,
    protected: bool,
    query: &str,
) -> El {
    let mut parts = vec![
        marked(library_name, query, f64::from(SMALL), ink())
            .grow(1)
            .min_w(0),
    ];
    if offline {
        parts.push(ui::text(t, "Offline", TextSize::Caption, TextTone::Warning).shrink(0));
    }
    if protected {
        parts.push(glyph(Icon::Lock, SMALL, Fill::from(amber()), false).shrink(0));
    }
    parts.push(tally(hit_count.to_string(), "", Tone::Dim));
    ui::region(
        t,
        Plane::Panel,
        htight(parts)
            .h(CONTROL)
            .w(Len::Pct(100.))
            .pad(edges(0., GUTTER, 0., SPACE)),
    )
    .cursor(Cursor::Pointer)
    .control(a11y_button(format!(
        "Scope search to {library_name} ({hit_count} matches)"
    )))
    .tip(format!(
        "{library_name} \u{b7} {hit_count} matches \u{b7} click to scope search"
    ))
    .id(id.to_owned())
}

/// Visual state passed to [`preset_row`] — keeps picked, loaded, loading, and
/// offline/locked/kind states strictly separate.
pub(super) struct PresetRowVisual<'a> {
    pub name: &'a str,
    pub path: &'a str,
    pub crumb: &'a str,
    pub query: &'a str,
    pub picked: bool,
    pub loaded_slots: &'a [usize],
    pub loading_label: Option<&'a str>,
    pub kind_badge: Option<&'a str>,
    pub offline: bool,
    pub locked_system: Option<&'a str>,
}

/// Renders one preset row with distinct picked, loaded (`✓ 02`), loading
/// (`Loading 42%`), snapshot/user, and offline/locked states (all typography >= 10 px).
pub(super) fn preset_row(t: &morf_kit::Tokens, id: &str, spec: &PresetRowVisual<'_>) -> El {
    let mark = spec.picked.then(|| t.tone(Tone::Accent));
    let name_ink = if spec.offline || spec.locked_system.is_some() {
        secondary()
    } else {
        ink()
    };
    let lead = marked(spec.name, spec.query, f64::from(TEXT), name_ink)
        .grow(1)
        .min_w(0);

    let mut end_parts = Vec::new();
    if !spec.crumb.is_empty() && spec.loading_label.is_none() {
        end_parts.push(
            marked(spec.crumb, spec.query, f64::from(SMALL), secondary())
                .shrink(2)
                .min_w(0),
        );
    }
    if let Some(kind) = spec.kind_badge {
        end_parts.push(tally(kind, "", Tone::Dim).text_size(MICRO).shrink(0));
    }
    if spec.offline {
        end_parts.push(
            ui::text(t, "Offline", TextSize::Caption, TextTone::Warning)
                .shrink(0)
                .id(format!("{id}-offline")),
        );
    } else if let Some(system) = spec.locked_system {
        end_parts.push(
            htight([
                glyph(Icon::Lock, SMALL, Fill::from(amber()), false).shrink(0),
                tinted(system, Type::Caption, amber())
                    .text_size(MICRO)
                    .lines(1)
                    .shrink(0),
            ])
            .shrink(0)
            .id(format!("{id}-locked")),
        );
    }
    if let Some(loading_text) = spec.loading_label {
        end_parts.push(
            tinted(loading_text, Type::Caption, t.tone(Tone::Accent))
                .text_size(SMALL)
                .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
                .lines(1)
                .shrink(0)
                .id(format!("{id}-loading")),
        );
    } else if let Some(badge) = format_loaded_badge(spec.loaded_slots) {
        end_parts.push(
            tinted(badge, Type::Caption, t.tone(Tone::Accent))
                .text_size(SMALL)
                .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
                .lines(1)
                .shrink(0)
                .id(format!("{id}-loaded")),
        );
    }

    let end = if end_parts.is_empty() {
        row([]).shrink(0)
    } else {
        htight(end_parts).pad(edges(0., TIGHT, 0., 0.)).shrink(0)
    };

    let mut a11y_bits = vec![spec.name.to_owned()];
    if !spec.crumb.is_empty() {
        a11y_bits.push(spec.crumb.to_owned());
    }
    if let Some(badge) = format_loaded_badge(spec.loaded_slots) {
        a11y_bits.push(format!("loaded {badge}"));
    }
    if let Some(loading_text) = spec.loading_label {
        a11y_bits.push(loading_text.to_owned());
    }
    if spec.offline {
        a11y_bits.push("offline".to_owned());
    }
    if let Some(system) = spec.locked_system {
        a11y_bits.push(format!("locked {system}"));
    }
    let tip = if spec.crumb.is_empty() {
        spec.path.to_owned()
    } else {
        format!("{} \u{b7} {}", spec.crumb, spec.path)
    };
    ui::item(t, id, spec.picked, mark, lead, end)
        .w(Len::Pct(100.))
        .control(a11y_button(a11y_bits.join(", ")))
        .tip(tip)
}

/// Honest issue row surfaced in the `Issues` filter for offline, locked, or empty libraries.
pub(super) fn issue_library_row(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    lib_idx: usize,
    library: &super::super::Library,
    out: &mut Vec<Action>,
) -> El {
    let title = tidy::library(&library.name);
    let (badge, detail, can_locate) = if let Some(why) = &library.offline {
        ("Offline", why.clone(), true)
    } else if let super::super::Protection::Protected { system, detail } = &library.protection {
        (system.as_str(), detail.clone(), false)
    } else {
        (
            "Empty",
            "No playable presets indexed in this library folder".to_owned(),
            false,
        )
    };

    let mut head_items = vec![
        glyph(Icon::Warning, SMALL, Fill::from(warning()), false).shrink(0),
        ui::text(t, title, TextSize::Body, TextTone::Primary)
            .grow(1)
            .min_w(0),
        ui::text(t, badge, TextSize::Caption, TextTone::Warning).shrink(0),
    ];
    if can_locate {
        let locate = ui::press(
            ui,
            t,
            format!("issue-locate-{lib_idx}"),
            None,
            "Locate\u{2026}",
            PressTone::Quiet,
        );
        if locate.changed {
            out.push(Action::Locate(lib_idx));
        }
        head_items.push(locate.el.shrink(0));
    }

    let detail_el = ui::text(t, detail.clone(), TextSize::Caption, TextTone::Secondary)
        .w(Len::Pct(100.))
        .tip(detail);
    ui::region(
        t,
        Plane::Panel,
        vtight([
            htight(head_items)
                .align(Align::Center)
                .w(Len::Pct(100.))
                .min_w(0),
            detail_el,
        ])
        .pad((SPACE, TIGHT)),
    )
    .w(Len::Pct(100.))
    .id(format!("issue-library-{lib_idx}"))
}

/// A preset on its way from the browser to the rack.
pub(crate) struct Carried {
    pub library: usize,
    pub preset: usize,
}

/// Deterministic preset row interaction (zero wall-clock double-click timers):
/// - Single click selects (`picked = Some(at)`).
/// - Native MORF double-click (`ui.double_click`) or keyboard Enter/Space (`activated && !clicked`)
///   executes the explicit `LoadPlan` and binds `loading_target` to this preset.
/// - Dragging starts a `Carried { library, preset }` payload for rack drop targets.
#[allow(clippy::too_many_arguments)]
pub(super) fn interact_preset_row(
    ui: &mut Ui,
    id: &str,
    at: (usize, usize),
    path: &str,
    plan: &LoadPlan,
    loading: bool,
    picked: &mut Option<(usize, usize)>,
    loading_target: &mut Option<LoadingTarget>,
    out: &mut Vec<Action>,
) {
    let is_clicked = ui.clicked(id);
    let is_double = ui.double_click(id);
    let key_activated = activated(ui, id) && !is_clicked;
    if is_double || key_activated {
        *picked = Some(at);
        if !loading && emit_load_plan(plan, at.0, at.1, out) {
            *loading_target = Some(LoadingTarget {
                library: at.0,
                preset: at.1,
                path: path.to_owned(),
            });
        }
    } else if is_clicked {
        *picked = Some(at);
    }
    if ui.dragged(id) && ui.dragging::<Carried>().is_none() {
        *picked = Some(at);
        ui.start_drag(
            id,
            Carried {
                library: at.0,
                preset: at.1,
            },
        );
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
    use super::super::super::{App, Library, Part, Protection};
    use super::super::intent::loaded_slots;
    use super::{CardState, card, compact_library_row};
    use morf::prelude::{El, ElKind};

    fn collect_texts(el: &El, out: &mut Vec<String>) {
        if let ElKind::Text(text) = &el.kind {
            out.push(text.as_str().to_owned());
        }
        for child in &el.children {
            collect_texts(child, out);
        }
    }

    #[test]
    fn library_rows_and_cards_omit_format_badges_while_preserving_counts_and_status() {
        let t = kontra_design::Look::GRAPHITE.kit();
        let forbidden_tags = [
            "KTR", "SFZ", "SF2", "DS", "H2", "WAV", "NK", "UVI", "SD", "AMP",
        ];

        for (label, el) in [
            (
                "compact open",
                compact_library_row(
                    &t,
                    "library-0",
                    ("Strings", "42"),
                    &Protection::Open,
                    None,
                    None,
                    false,
                    "",
                ),
            ),
            (
                "compact offline",
                compact_library_row(
                    &t,
                    "library-1",
                    ("Guitar", "18"),
                    &Protection::Open,
                    Some("Folder moved"),
                    None,
                    false,
                    "",
                ),
            ),
            (
                "tile open",
                card(
                    &t,
                    "library-2",
                    ("Brass", "15"),
                    &Protection::Open,
                    None,
                    None,
                    CardState {
                        chosen: false,
                        height: 96.0,
                    },
                    "",
                ),
            ),
            (
                "tile offline locked",
                card(
                    &t,
                    "library-3",
                    ("Drums", "9"),
                    &Protection::Protected {
                        system: "NKX".into(),
                        detail: "Encrypted".into(),
                    },
                    Some("Missing"),
                    None,
                    CardState {
                        chosen: true,
                        height: 96.0,
                    },
                    "",
                ),
            ),
        ] {
            let mut texts = Vec::new();
            collect_texts(&el, &mut texts);
            for tag in &forbidden_tags {
                assert!(
                    !texts.iter().any(|txt| txt == tag),
                    "{label}: format badge {tag:?} must not render on library tiles/rows, got {texts:?}"
                );
            }
            if label == "compact open" {
                assert!(texts.iter().any(|txt| txt == "Strings"));
                assert!(texts.iter().any(|txt| txt == "42"));
            }
            if label == "compact offline" {
                assert!(texts.iter().any(|txt| txt == "Offline"));
            }
            if label == "tile open" {
                assert!(texts.iter().any(|txt| txt == "Brass"));
                assert!(texts.iter().any(|txt| txt == "15"));
            }
            if label == "tile offline locked" {
                assert!(texts.iter().any(|txt| txt == "Offline"));
            }
        }
    }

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
        assert_eq!(loaded_slots(&app.libraries[0], 0, &app.parts), vec![0]);
        assert!(
            loaded_slots(&app.libraries[0], 1, &app.parts).is_empty(),
            "different subfolder with identical bare filename must NOT match"
        );
        assert!(
            loaded_slots(&app.libraries[1], 0, &app.parts).is_empty(),
            "different library with identical path/filename must NOT match"
        );
    }
}
