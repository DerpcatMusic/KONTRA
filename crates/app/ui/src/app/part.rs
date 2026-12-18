//! An open part's view under its tabs: interface, articulations, info, scripts,
//! mapping, sound, and editor.

use std::hash::{Hash, Hasher};

use kontra_ui_model::{Kind, PageRef};
use morf::prelude::*;

use super::{Action, FACE_SCALES, Part, PartTab, View};
use crate::keyboard::note_name;
use crate::kit::{self, Icon, glyph, icon_button, latch, section};
use crate::theme::{CONTROL, MARK, SMALL, SPACE, TEXT, TIGHT, ink, part_color, raised, secondary};
use crate::{input, view};
use kontra_design::{a11y_button, activated};

/// Builds the right-click MIDI CC Learn / Unlearn popover menu on an automatable face control.
fn build_cc_learn_menu(
    ui: &mut Ui,
    part: usize,
    tree: &kontra_ui_model::Interface,
    armed: &Option<(String, Option<usize>)>,
    bindings: &[(String, Option<usize>, u8)],
    gesture: &mut input::Gesture,
    out: &mut Vec<Action>,
) -> Option<El> {
    let (widget_idx, [mx, my]) = gesture.learn_menu?;
    let Some(w) = tree
        .widgets
        .get(widget_idx)
        .filter(|w| crate::input::cc_learnable(w))
    else {
        gesture.close_learn_menu();
        return None;
    };
    let mut labels: Vec<String> = Vec::new();
    let mut actions: Vec<Action> = Vec::new();
    let is_xy = matches!(w.kind, Kind::Xy { .. });
    if is_xy {
        for (axis_idx, tag) in [(0usize, "X1"), (1usize, "Y1")] {
            let is_armed = armed
                .as_ref()
                .is_some_and(|(name, c)| name == &w.name && *c == Some(axis_idx));
            if is_armed {
                labels.push(format!("Cancel MIDI Learn ({tag})"));
                actions.push(Action::CcLearnCancel);
            } else {
                labels.push(format!("Learn MIDI CC ({tag})"));
                actions.push(Action::CcLearnArm {
                    part,
                    widget: widget_idx,
                    cell: Some(axis_idx),
                });
            }
            if let Some(&(_, _, cc)) = bindings
                .iter()
                .find(|(name, c, _)| name == &w.name && *c == Some(axis_idx))
            {
                labels.push(format!("Unlearn {tag} (CC #{cc})"));
                actions.push(Action::CcUnlearn {
                    part,
                    widget: widget_idx,
                    cell: Some(axis_idx),
                });
            }
        }
    } else {
        let is_armed = armed
            .as_ref()
            .is_some_and(|(name, c)| name == &w.name && c.is_none());
        if is_armed {
            labels.push("Cancel MIDI Learn".into());
            actions.push(Action::CcLearnCancel);
        } else {
            labels.push("Learn MIDI CC".into());
            actions.push(Action::CcLearnArm {
                part,
                widget: widget_idx,
                cell: None,
            });
        }
        if let Some(&(_, _, cc)) = bindings
            .iter()
            .find(|(name, c, _)| name == &w.name && c.is_none())
        {
            labels.push(format!("Unlearn MIDI CC #{cc}"));
            actions.push(Action::CcUnlearn {
                part,
                widget: widget_idx,
                cell: None,
            });
        }
    }
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let menu_id = format!("kontra-cc-learn-{part}-{widget_idx}");
    let popup_id = format!("{menu_id}-popup");
    if !gesture.learn_menu_just_opened && ui.dismissed(&[&menu_id, &popup_id]) {
        gesture.close_learn_menu();
        return None;
    }
    let m = kit::menu(ui, &menu_id, &refs, 1, None);
    if let Some(pick) = m.changed {
        if let Some(act) = actions.into_iter().nth(pick) {
            out.push(act);
        }
        gesture.close_learn_menu();
        return None;
    }
    if ui.keys().iter().any(|k| k.key == Key::Escape) {
        gesture.close_learn_menu();
        return None;
    }
    Some(kontra_design::place_at(m.el, mx as f32, my as f32))
}

/// `room`: the width and height the rack has for a library's view (0 while unknown).
pub(super) fn view(
    ui: &mut Ui,
    p: &mut Part,
    n: usize,
    room: (f64, f64),
    single: bool,
    v: &mut View,
    out: &mut Vec<Action>,
) -> El {
    let tab = match p.tab {
        PartTab::Interface if p.face.is_none() => PartTab::Articulations,
        PartTab::Articulations if p.articulations.is_empty() => PartTab::Info,
        t => t,
    };
    let el = match (tab, &mut p.face) {
        (PartTab::Interface, Some(face)) => {
            let size = face
                .tree
                .pages
                .first()
                .map_or((0., 0.), |p| (p.size.width, p.shown_height()));
            // Menus the face keeps off its picture (drum swaps) sit in a tray
            // under it, at the interface scale: the page fits the room left.
            let swaps = tray_menus(&face.tree);
            let has_indicators = tray_has_indicators(&face.tree, &swaps);
            let tray_h = tray_height(swaps.len(), room.0, has_indicators);
            let scale = if single {
                fit_single((room.0, (room.1 - tray_h).max(0.)), size)
            } else {
                fit(
                    FACE_SCALES.get(v.face_scale).copied().unwrap_or(0.),
                    (room.0, (room.1 - tray_h).max(0.)),
                    size,
                )
            };
            let look = p.look.unwrap_or(v.face_look);
            face.gesture.latest = v.pointer;
            let (mut edits, mut popup) = input::read_with_pictures(
                ui,
                n,
                &face.tree,
                PageRef(0),
                scale,
                Some(&face.pictures),
                &mut face.gesture,
                if single {
                    kontra_ui_view::GeometryMode::Exact
                } else {
                    kontra_ui_view::GeometryMode::Snapped
                },
            );
            // A drum's right-click opens the menu the tray shows, as the
            // tray's dropdown: its face menu is hidden, so it has no anchor of
            // its own. It opens after the tray is built, since the right-click
            // that asked for it would dismiss it in this frame.
            let mut opened = None;
            if let Some(m) = face.gesture.menu.filter(|m| swaps.contains(m)) {
                opened = Some(crate::view::surface(n, m));
                face.gesture.menu = None;
                popup = None;
            }
            if let Some(drag) = &v.files {
                edits.extend(input::files(
                    ui,
                    n,
                    (&face.tree, PageRef(0)),
                    scale,
                    drag,
                    &mut face.gesture,
                ));
            }
            input::apply(&mut face.tree, &edits);
            let now_s = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let has_meter = face
                .tree
                .widgets
                .iter()
                .any(|w| !w.hidden && matches!(w.kind, Kind::LevelMeter { .. }));
            let shown = if has_meter {
                let (shown, moving) = face.meters.update(&p.level, now_s);
                if moving {
                    ui.request_frame();
                }
                shown
            } else {
                &[]
            };
            let flashed = face.gesture.active_flash(now_s);
            // Keep one affine source-to-view mapping for every script picture:
            // snapping each widget independently shifts opaque overlay patches
            // (One Kit Wonder's kick pedal, reflections and shadows) away from
            // the kit background they update. This matters in the full rack too,
            // where faces scale at fractional factors.
            let (page, _) = view::page_as_flashed_exact(
                ui,
                n,
                &face.tree,
                PageRef(0),
                &mut face.pictures,
                (scale, shown),
                look,
                flashed,
            );
            let learn_popup = build_cc_learn_menu(
                ui,
                n,
                &face.tree,
                &p.cc_learn_armed,
                &p.cc_bindings,
                &mut face.gesture,
                out,
            );
            let page = match (popup, learn_popup) {
                (Some(menu), Some(learn)) => stack![page, menu, learn],
                (Some(menu), None) => stack![page, menu],
                (None, Some(learn)) => stack![page, learn],
                (None, None) => page,
            };
            let overflow_x = size.0 * scale > room.0 + 0.5 && room.0 > 0.;
            let overflow_y = size.1 * scale + tray_h > room.1 + 0.5 && room.1 > 0.;
            let tray = swap_tray(
                ui,
                &face.tree,
                &mut face.pictures,
                &swaps,
                (n, room.0),
                v,
                out,
            );
            if let Some(id) = opened {
                v.menu = Some(id);
                ui.request_frame();
            }
            out.extend(edits.into_iter().filter_map(|e| {
                let (widget, keys) = (e.widget.0, e.keys);
                Some(match e.to {
                    input::Set::Value(value) => Action::Control {
                        part: n,
                        widget,
                        cell: None,
                        value,
                        keys,
                    },
                    input::Set::Cell(k, value) => Action::Control {
                        part: n,
                        widget,
                        cell: Some(k),
                        value,
                        keys,
                    },
                    input::Set::MouseCell(k, value, event) => Action::ControlMouse {
                        part: n,
                        widget,
                        cell: k,
                        value,
                        keys,
                        event,
                    },
                    input::Set::Text(text) => Action::ControlText {
                        part: n,
                        widget,
                        text,
                    },
                    input::Set::Drop { drop, over, items } => Action::ControlDrop {
                        part: n,
                        widget,
                        drop,
                        over,
                        items,
                    },
                    input::Set::Drag {
                        phase,
                        position,
                        start_position,
                        delta,
                    } => Action::ControlDrag {
                        part: n,
                        widget,
                        phase,
                        position,
                        start_position,
                        delta,
                        keys,
                    },
                    input::Set::DoubleTap { position } => Action::ControlDoubleTap {
                        part: n,
                        widget,
                        position,
                        keys,
                    },
                    input::Set::Note { key, velocity, on } => Action::PartNote {
                        part: n,
                        key,
                        velocity,
                        on,
                    },
                    input::Set::Rebuild { option, value } => Action::Rebuild {
                        part: n,
                        option,
                        value,
                    },
                    input::Set::MidiExportDrag { area_idx } => Action::MidiExportDrag {
                        part: n,
                        widget,
                        area_idx,
                    },
                    input::Set::Browse(..) => return None,
                })
            }));
            match (overflow_x, overflow_y) {
                (true, true) => {
                    let face_h = if tray.is_some() {
                        (room.1 - tray_h).max(f64::from(CONTROL) * 4.)
                    } else {
                        room.1
                    };
                    let face_scroll = col![page.shrink(0)]
                        .w(Len::Pct(100.))
                        .h(face_h)
                        .scroll_both()
                        .id(format!("part-{n}-face-y"));
                    match tray {
                        Some(tray) => col![face_scroll, tray].w(Len::Pct(100.)),
                        None => face_scroll,
                    }
                }
                (true, false) => {
                    let face_scroll = row![page.shrink(0)]
                        .w(Len::Pct(100.))
                        .scroll_x()
                        .id(format!("part-{n}-face-x"));
                    match tray {
                        Some(tray) => col![face_scroll, tray].gap(SPACE).w(Len::Pct(100.)),
                        None => face_scroll,
                    }
                }
                (false, true) => {
                    let face_row = row![spacer(), page.shrink(0), spacer()]
                        .w(Len::Pct(100.))
                        .id(format!("part-{n}-face-x"));
                    let content = match tray {
                        Some(tray) => col![face_row, tray].gap(SPACE).w(Len::Pct(100.)),
                        None => face_row,
                    };
                    col![content]
                        .w(Len::Pct(100.))
                        .h(room.1)
                        .scroll_y()
                        .id(format!("part-{n}-face-y"))
                }
                (false, false) => {
                    let face_row = row![spacer(), page.shrink(0), spacer()]
                        .w(Len::Pct(100.))
                        .id(format!("part-{n}-face-x"));
                    match tray {
                        Some(tray) => col![face_row, tray].gap(SPACE).w(Len::Pct(100.)),
                        None => face_row,
                    }
                }
            }
        }
        (PartTab::Articulations, _) => articulations(ui, p, n, v, out),
        (PartTab::Info | PartTab::Interface, _) => {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&p.info, &p.groups, p.zones.len()).hash(&mut h);
            let slot = hash_memo_id("part-info", n);
            ui.memo(slot, h.finish(), |_| info(p))
        }
        (PartTab::Scripts, _) => {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            p.scripts.hash(&mut h);
            let slot = hash_memo_id("part-scripts", n);
            ui.memo(slot, h.finish(), |_| {
                listing("Scripts", &p.scripts, "This instrument runs no scripts.")
            })
        }
        (PartTab::Mapping, _) => super::mapping::view(ui, p, n, v, out),
        (PartTab::Sound, _) => super::sound::view(ui, p, n, v, out),
        (PartTab::Editor, _) => super::editor::view(ui, p, n, v, out),
    };
    el.w(Len::Pct(100.))
        .pad(kit::edges(TIGHT, SPACE, SPACE, SPACE))
}

/// Stable `u64` MORF 2 memo slot id for a part panel.
fn hash_memo_id(tag: &str, part: usize) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (tag, part).hash(&mut h);
    h.finish()
}

/// A swap cell's narrowest width: a position's name and about a dozen
/// characters of its drum's.
const TRAY_CELL: f64 = TEXT as f64 * 15.;

/// The face's hidden rebuild menus (a kit's drum swaps), in widget order.
fn tray_menus(tree: &kontra_ui_model::Interface) -> Vec<usize> {
    tree.widgets
        .iter()
        .enumerate()
        .filter(|(_, w)| {
            w.hidden
                && matches!(w.kind, kontra_ui_model::Kind::Menu { .. })
                && matches!(w.binding, kontra_ui_model::Binding::Rebuild { .. })
        })
        .map(|(i, _)| i)
        .collect()
}

/// Cells per tray row for `count` swaps in `width` (0: unknown, one row).
fn tray_columns(count: usize, width: f64) -> usize {
    if width <= 0. {
        return count.max(1);
    }
    let space = f64::from(SPACE);
    let fits = ((width + space) / (TRAY_CELL + space)).floor().max(1.);
    (fits as usize).clamp(1, count.max(1))
}

fn tray_has_indicators(tree: &kontra_ui_model::Interface, swaps: &[usize]) -> bool {
    swaps.iter().any(|&m| {
        let Some(suffix) = tree
            .widgets
            .get(m)
            .and_then(|w| w.name.strip_prefix("swap_"))
        else {
            return false;
        };
        let mic_name = format!("mic_ind_{suffix}");
        let bleed_name = format!("bleed_ind_{suffix}");
        let prev_prefix = format!("preview_{suffix}_");
        tree.widgets
            .iter()
            .any(|w| w.name == mic_name || w.name == bleed_name || w.name.starts_with(&prev_prefix))
    })
}

/// The tray's height: each row one control high (plus indicator strip when
/// SD3 mic/bleed/preview widgets exist), rows `SPACE` apart.
fn tray_height(count: usize, width: f64, has_indicators: bool) -> f64 {
    if count == 0 {
        return 0.;
    }
    let rows = count.div_ceil(tray_columns(count, width)) as f64;
    let (space, control) = (f64::from(SPACE), f64::from(CONTROL));
    let row_h = if has_indicators {
        control + f64::from(TIGHT) + f64::from(SMALL) * 1.8
    } else {
        control
    };
    space + rows * row_h + (rows - 1.) * space
}

/// The drum swap tray: one labelled dropdown per hidden rebuild menu, in a
/// grid that reflows with the width. Each dropdown carries its menu's
/// surface id, so a drum's right-click swap menu opens at its cell.
/// When SD3 `mic_ind_*`, `bleed_ind_*`, `preview_*`, or preview thumbnails are
/// present on the face tree, surfaces them compactly per kit-piece cell.
fn swap_tray(
    ui: &mut Ui,
    tree: &kontra_ui_model::Interface,
    pictures: &mut kontra_ui_pictures::Pictures,
    swaps: &[usize],
    (n, width): (usize, f64),
    v: &mut View,
    out: &mut Vec<Action>,
) -> Option<El> {
    if swaps.is_empty() {
        return None;
    }
    let cols = tray_columns(swaps.len(), width);
    let mut cells = Vec::with_capacity(swaps.len());
    for &m in swaps {
        let Some(w) = tree.widgets.get(m) else {
            continue;
        };
        let (
            kontra_ui_model::Kind::Menu { items },
            kontra_ui_model::Binding::Rebuild { option, .. },
        ) = (&w.kind, &w.binding)
        else {
            continue;
        };
        let shown: Vec<&kontra_ui_model::MenuItem> = items.iter().filter(|i| i.visible).collect();
        let labels: Vec<&str> = shown.iter().map(|i| i.text.as_str()).collect();
        let current = shown.iter().position(|i| i.value == w.number() as i32);
        let title = current.and_then(|c| labels.get(c)).copied().unwrap_or("");
        let full = format!("{}: {title}", w.text);
        let id = crate::view::surface(n, m);
        let pick = kit::select(ui, &mut v.menu, &id, (title, &full), &labels, current);
        if let Some(item) = pick.changed.and_then(|k| shown.get(k)) {
            let value = usize::try_from(item.value)
                .ok()
                .and_then(|i| w.rebuild_values.get(i))
                .cloned()
                .unwrap_or_else(|| item.text.clone());
            out.push(Action::Rebuild {
                part: n,
                option: option.clone(),
                value,
            });
        }

        // Optional preview thumbnail attached to the hidden swap menu (`preview_asset`).
        let thumb = w.images.first().and_then(|img_use| {
            let asset = tree.assets.get(img_use.asset.0)?;
            let kontra_ui_model::AssetKind::Image(meta) = asset.kind else {
                return None;
            };
            let frame = img_use.frame.unwrap_or(0) as usize;
            let img = pictures.frame(img_use.asset, &asset.path, meta, frame, 1.0)?;
            let sz = f64::from(CONTROL * 0.85);
            Some(
                image(img.morf())
                    .fit(Fit::Contain)
                    .filter(ImageFilter::Linear)
                    .w(sz)
                    .h(sz)
                    .shrink(0),
            )
        });

        let mut head_items = Vec::new();
        if let Some(thumb_el) = thumb {
            head_items.push(thumb_el);
        }
        head_items.push(
            caption(w.text.clone())
                .text_size(SMALL)
                .fill(secondary())
                .lines(1)
                .shrink(0)
                .tip(w.text.clone()),
        );
        head_items.push(pick.el.grow(1).min_w(0));
        let head = row(head_items)
            .gap(TIGHT)
            .align(Align::Center)
            .min_w(0)
            .w(Len::Pct(100.));

        let mut badges: Vec<El> = Vec::new();
        if let Some(suffix) = w.name.strip_prefix("swap_") {
            let mic_name = format!("mic_ind_{suffix}");
            let bleed_name = format!("bleed_ind_{suffix}");
            let prev_prefix = format!("preview_{suffix}_");

            if let Some(mic) = tree.widgets.iter().find(|x| x.name == mic_name) {
                let text = mic
                    .value_text
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(mic.text.as_str());
                let tip = if mic.tooltip.is_empty() {
                    text.to_owned()
                } else {
                    mic.tooltip.clone()
                };
                badges.push(
                    row![
                        caption(text.to_owned())
                            .text_size(SMALL * 0.85)
                            .fill(secondary())
                            .lines(1)
                    ]
                    .align(Align::Center)
                    .pad((TIGHT * 0.35, TIGHT))
                    .radius(MARK)
                    .fill(raised())
                    .shrink(0)
                    .tip(tip)
                    .id(format!("part-{n}-swap-mic-{suffix}")),
                );
            }

            if let Some(bleed) = tree.widgets.iter().find(|x| x.name == bleed_name) {
                let active =
                    matches!(bleed.value, Some(kontra_ui_model::Value::Integer(v)) if v != 0);
                let label = if active { "Bleed" } else { "Bleed Off" };
                let tip = if bleed.tooltip.is_empty() {
                    bleed.value_text.clone().unwrap_or_else(|| label.to_owned())
                } else {
                    bleed.tooltip.clone()
                };
                badges.push(
                    row![
                        caption(label.to_owned())
                            .text_size(SMALL * 0.85)
                            .fill(if active { ink() } else { secondary() })
                            .lines(1)
                    ]
                    .align(Align::Center)
                    .pad((TIGHT * 0.35, TIGHT))
                    .radius(MARK)
                    .fill(raised())
                    .shrink(0)
                    .tip(tip)
                    .id(format!("part-{n}-swap-bleed-{suffix}")),
                );
            }

            for (p_idx, prev) in tree
                .widgets
                .iter()
                .filter(|x| x.name.starts_with(&prev_prefix))
                .enumerate()
            {
                let kontra_ui_model::Binding::Note { key, velocity } = prev.binding else {
                    continue;
                };
                let vel = match velocity {
                    kontra_ui_model::VelocityFrom::Fixed(v) => v,
                    _ => 100,
                };
                let btn_id = format!("part-{n}-swap-prev-{suffix}-{p_idx}");
                if activated(ui, &btn_id) {
                    out.push(Action::PartNote {
                        part: n,
                        key,
                        velocity: vel,
                        on: true,
                    });
                    out.push(Action::PartNote {
                        part: n,
                        key,
                        velocity: 0,
                        on: false,
                    });
                }
                let label = if prev.text.is_empty() {
                    note_name(key)
                } else {
                    prev.text.clone()
                };
                let tip = if prev.tooltip.is_empty() {
                    format!("Audition {label}")
                } else {
                    prev.tooltip.clone()
                };
                badges.push(
                    row![
                        caption(label.clone())
                            .text_size(SMALL * 0.85)
                            .fill(ink())
                            .lines(1)
                    ]
                    .align(Align::Center)
                    .pad((TIGHT * 0.35, TIGHT))
                    .radius(MARK)
                    .fill(raised())
                    .shrink(0)
                    .focusable()
                    .cursor(Cursor::Pointer)
                    .a11y(a11y_button(format!("Audition {label}")))
                    .tip(tip)
                    .id(btn_id),
                );
            }
        }

        let cell = if badges.is_empty() {
            head.grow(1).basis(0.)
        } else {
            let strip = row(badges)
                .gap(TIGHT * 0.5)
                .align(Align::Center)
                .w(Len::Pct(100.))
                .scroll_x()
                .id(format!("part-{n}-swap-strip-{m}"));
            col![head, strip]
                .gap(TIGHT * 0.5)
                .min_w(0)
                .grow(1)
                .basis(0.)
        };
        cells.push(cell);
    }
    let mut rows = Vec::new();
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        let mut line: Vec<El> = cells.by_ref().take(cols).collect();
        // Short last rows keep the grid's columns.
        line.extend((line.len()..cols).map(|_| spacer().grow(1).basis(0.)));
        rows.push(row(line).gap(SPACE).w(Len::Pct(100.)));
    }
    Some(
        col(rows)
            .gap(SPACE)
            .w(Len::Pct(100.))
            .id(format!("part-{n}-swaps")),
    )
}

/// Single-kit mode fills the window continuously at any size (so edge-drag
/// and maximize scale the instrument smoothly), keeping exact 1:1 near the
/// native window to avoid an unnecessary fractional upsample.
fn fit_single(room: (f64, f64), size: (f64, f64)) -> f64 {
    if room.0 <= 0. || room.1 <= 0. || size.0 <= 0. || size.1 <= 0. {
        return 1.;
    }
    let raw = (room.0 / size.0).min(room.1 / size.1).clamp(0.1, 3.0);
    if (raw - 1.0).abs() < 0.02 { 1. } else { raw }
}

pub(crate) fn fit(chosen: f64, room: (f64, f64), size: (f64, f64)) -> f64 {
    if chosen > 0. {
        return chosen;
    }
    let width = if room.0 > 0. && size.0 > 0. {
        room.0 / size.0
    } else {
        1.
    };
    let height = if room.1 > 0. && size.1 > 0. {
        room.1 / size.1
    } else {
        width
    };
    let raw = width.min(height);
    if !raw.is_finite() || raw <= 0. {
        return 1.;
    }
    raw.clamp(0.25, 3.)
}

fn listing(title: &str, lines: &[String], empty: &str) -> El {
    let mut items = vec![section(title)];
    if lines.is_empty() {
        items.push(body(empty.to_owned()).fill(secondary()));
    }
    items.extend(
        lines
            .iter()
            .map(|l| body(l.clone()).lines(1).min_w(0).tip(l.clone())),
    );
    col(items).gap(SPACE).align(Align::Start).pad(SPACE)
}

fn info(p: &Part) -> El {
    if p.info.is_empty() {
        return listing("Info", &[], "Nothing known about this instrument yet.");
    }
    let rows: Vec<El> = p
        .info
        .iter()
        .map(|(label, value)| {
            row![
                caption(label.clone())
                    .fill(secondary())
                    .w(TEXT * 8.)
                    .shrink(0),
                body(value.clone()).lines(1).min_w(0).tip(value.clone()),
            ]
            .gap(SPACE)
            .align(Align::Center)
        })
        .collect();
    col(rows).gap(TIGHT).align(Align::Start).pad(SPACE)
}

fn articulations(ui: &mut Ui, p: &mut Part, n: usize, v: &mut View, out: &mut Vec<Action>) -> El {
    let keys = latch(
        ui,
        format!("part-{n}-keys"),
        "Keys",
        "Show the keys",
        !v.keys_hidden,
    );
    if keys.changed {
        v.keys_hidden = !v.keys_hidden;
    }
    let mut rows = vec![
        row![
            caption(p.articulations.len().to_string()).fill(secondary()),
            spacer(),
            keys.el
        ]
        .align(Align::Center)
        .pad((TIGHT, 0.0)),
    ];
    let (mut picked, mut moved) = (None, None);
    for a in 0..p.articulations.len() {
        let Some((name, key)) = p.articulations.get(a) else {
            continue;
        };
        let id = format!("part-{n}-art-{a}");
        let selected = a == p.articulation;
        if activated(ui, &id) {
            picked = Some(a);
        }
        let grip = format!("part-{n}-grip-{name}");
        if ui.active(&grip) {
            let from = match &v.grip {
                Some((g, start)) if *g == grip => *start,
                _ => a,
            };
            v.grip = Some((grip.clone(), from));
            let step = (ui.drag_travel(&grip, 1.0).y / CONTROL).round() as i64;
            let to = (from as i64 + step).clamp(0, p.articulations.len() as i64 - 1) as usize;
            if to != a {
                moved = Some((a, to));
            }
        } else if v.grip.as_ref().is_some_and(|(g, _)| *g == grip) {
            v.grip = None;
        }
        let more_id = format!("{id}-more");
        let open = v.menu.as_deref() == Some(more_id.as_str());
        let more = icon_button(
            ui,
            more_id.clone(),
            Icon::More,
            if open { "" } else { "More" },
            false,
        );
        let mut cells = vec![
            (stack![glyph(Icon::Grip, TEXT, secondary()).centered()])
                .size(CONTROL, CONTROL)
                .cursor(Cursor::Grab)
                .tip("Drag to reorder")
                .id(grip),
            block(MARK, TEXT).fill(Fill::from(part_color(a))).shrink(0),
            body(name.clone())
                .text_size(TEXT)
                .fill(if selected { ink() } else { secondary() })
                .lines(1)
                .min_w(0)
                .grow(1)
                .tip(name.clone()),
        ];
        if a == p.default_articulation {
            cells.push(caption("default").fill(secondary()));
        }
        if !v.keys_hidden {
            cells.push(
                caption(key.map(note_name).unwrap_or_default())
                    .fill(ink())
                    .reserve("C#-2")
                    .shrink(0),
            );
        }
        cells.push(more.el);
        if kit::toggle(ui, &mut v.menu, &more_id, more.changed) {
            let m = kit::menu(ui, &more_id, &["Make default"], 1, None);
            if m.changed.is_some() {
                p.default_articulation = a;
                out.push(Action::DefaultArticulation(n, a));
                v.menu = None;
            }
            cells.push(m.el);
        }
        rows.push(
            row(cells)
                .gap(TIGHT)
                .align(Align::Center)
                .h(CONTROL)
                .w(Len::Pct(100.))
                .when(selected, |e| e.fill(raised()))
                .focusable()
                .a11y(a11y_button(name.clone()))
                .cursor(Cursor::Pointer)
                .id(id),
        );
    }
    if let Some(a) = picked {
        p.articulation = a;
        out.push(Action::Articulation(n, a));
    }
    if let Some((from, to)) = moved {
        let item = p.articulations.remove(from);
        p.articulations.insert(to, item);
        for i in [&mut p.articulation, &mut p.default_articulation] {
            if *i == from {
                *i = to;
            } else if from < *i && *i <= to {
                *i -= 1;
            } else if to <= *i && *i < from {
                *i += 1;
            }
        }
        out.push(Action::MoveArticulation { part: n, from, to });
    }
    col(rows).w(Len::Pct(100.))
}

#[cfg(test)]
mod tests {
    use super::{fit, fit_single};

    #[test]
    fn a_library_view_fits_the_rack_or_keeps_its_chosen_scale() {
        assert!((fit(0., (900., 500.), (730., 700.)) - 500. / 700.).abs() < 1e-9);
        // Above 1:1 Fit scales continuously up to 3x without 0.5x jumps (#1309).
        assert!((fit(0., (900., 1000.), (730., 700.)) - 900. / 730.).abs() < 1e-9);
        assert!((fit(0., (1500., 1500.), (730., 700.)) - 1500. / 730.).abs() < 1e-9);
        assert_eq!(fit(0., (5000., 5000.), (730., 700.)), 3.);
        assert!((fit(0., (200., 500.), (730., 700.)) - 200. / 730.).abs() < 1e-9);
        assert_eq!(fit(0., (0., 0.), (730., 700.)), 1.);
        assert_eq!(fit(1.5, (900., 500.), (730., 700.)), 1.5);
    }

    #[test]
    fn a_single_kit_view_scales_continuously_with_the_window() {
        assert_eq!(fit_single((1016., 646.), (1000., 636.)), 1.);
        assert!((fit_single((1300., 800.), (1000., 636.)) - 1.258).abs() < 1e-3);
        assert!((fit_single((600., 400.), (1000., 636.)) - 0.6).abs() < 1e-9);
        assert_eq!(fit_single((0., 0.), (1000., 636.)), 1.);
    }

    #[test]
    fn face_without_meter_never_requests_frame_on_audio_peaks() {
        use super::super::{Face, Part, View};
        use kontra_ui_model::{Interface, Kind, Orientation, Page, PageRef, Size, Widget};
        use morf::{Input, Size as ViewSize};

        let make_part = |with_meter: bool| {
            let mut tree = Interface::default();
            tree.pages.push(Page {
                size: Size {
                    width: 400.,
                    height: 200.,
                },
                ..Page::default()
            });
            tree.widgets.push(Widget::new(
                "w",
                PageRef(0),
                kontra_ui_model::Rect {
                    x: 0.,
                    y: 0.,
                    width: 40.,
                    height: 40.,
                },
                if with_meter {
                    Kind::LevelMeter {
                        orientation: Orientation::Vertical,
                        channel: Some(0),
                        bus: None,
                    }
                } else {
                    Kind::Label
                },
            ));
            let now_s = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let mut meters = crate::meter::Meters::default();
            let _ = meters.update(&[[0.0, 0.0]], now_s - crate::meter::TICK);
            Part {
                name: "Test".into(),
                open: true,
                level: vec![[0.8, 0.8]],
                face: Some(Face {
                    tree,
                    pictures: crate::Pictures::new(Box::new(|_| None)),
                    gesture: Default::default(),
                    meters,
                }),
                ..Part::default()
            }
        };

        let mut ui = crate::ui();
        let mut view_state = View::default();
        let mut out = Vec::new();
        let mut p_no_meter = make_part(false);
        ui.begin_frame(Input::default(), ViewSize::new(600., 400.), 1. / 60.);
        let _el = super::view(
            &mut ui,
            &mut p_no_meter,
            0,
            (600., 400.),
            false,
            &mut view_state,
            &mut out,
        );
        assert!(
            !ui.is_animating(),
            "face with no visible LevelMeter must not spin ui.request_frame() on audio peaks"
        );

        let mut ui2 = crate::ui();
        let mut p_with_meter = make_part(true);
        ui2.begin_frame(Input::default(), ViewSize::new(600., 400.), 1. / 60.);
        let _el2 = super::view(
            &mut ui2,
            &mut p_with_meter,
            0,
            (600., 400.),
            false,
            &mut view_state,
            &mut out,
        );
        assert!(
            ui2.is_animating(),
            "face with a visible LevelMeter must request frames while meter decays"
        );
    }

    #[test]
    fn smooth_fit_scales_continuously_without_half_step_snapping_or_overflow() {
        // 633x400 Kontakt face in a 900x580 rack room scales smoothly to 900/633 (~1.4218) instead of snapping to 1.0.
        let s_mid = super::fit(0., (900., 580.), (633., 400.));
        assert!(
            (s_mid - 900. / 633.).abs() < 1e-9,
            "expected 900/633, got {s_mid}"
        );
        assert!(633. * s_mid <= 900. + 1e-9 && 400. * s_mid <= 580. + 1e-9);

        // Tall 970x600 Conflux NUI face in a 900x450 laptop room scales down cleanly to 0.75.
        let s_conflux = super::fit(0., (900., 450.), (970., 600.));
        assert!(
            (s_conflux - 0.75).abs() < 1e-9,
            "expected 0.75, got {s_conflux}"
        );
        assert!(970. * s_conflux <= 900. && 600. * s_conflux <= 450.);

        // Explicit chosen preset overrides Fit verbatim, and FACE_SCALES preserves legacy indices 0..=3.
        assert_eq!(super::fit(1.25, (900., 580.), (633., 400.)), 1.25);
        assert_eq!(
            [
                super::FACE_SCALES[0],
                super::FACE_SCALES[1],
                super::FACE_SCALES[2],
                super::FACE_SCALES[3]
            ],
            [0., 1., 1.5, 2.]
        );
        let menu_scales: Vec<f64> = crate::app::FACE_SCALE_MENU
            .iter()
            .map(|&(idx, _)| super::FACE_SCALES[idx])
            .collect();
        assert_eq!(menu_scales, vec![0., 0.5, 0.75, 1., 1.25, 1.5, 2.]);
    }
}
