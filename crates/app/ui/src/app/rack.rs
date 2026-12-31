//! The rack: one header per part (preset, channel, output, pan, volume, tune,
//! solo, mute), its strip and stage below when open.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use kontra_design::ui::{self, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{
    Icon, Response, Tone, a11y_button, a11y_role, activated, dim, edges, glyph, hhair, hstrip,
    htight, icon_button, ink_cap, knob, nudge, seam, tab, tally, toggle_menu, toggle_popup, txt,
    vgroup, vtight,
};
use morf::prelude::*;

use super::browser::Carried;
use super::part::Stage;
use super::selection::{LeftRail, PerformMode, Workspace, slot_id_of};
use super::{Action, App, Part, Presentation, ScriptIssue, Tab, db, part};
use crate::theme::{CONTROL, HAIR, MARK, SMALL, SPACE, TEXT, TIGHT, ink, part_color};

const ROW: f32 = CONTROL + 2. * TIGHT;
const TABS: f32 = CONTROL + TIGHT;

fn dropped_on_rack(ui: &mut Ui, out: &mut Vec<Action>) {
    for at in ["rack", "rack-drop"] {
        if let Some(Carried { library, preset }) = ui.dropped_on::<Carried>(at) {
            out.push(Action::Load {
                library,
                preset,
                into: None,
            });
        }
    }
}

fn flat_swatch(t: &morf_kit::Tokens, color: Color) -> El {
    let mut flat = t.clone();
    flat.stroke.hairline = 0.0;
    morf_kit::swatch(&flat, color).radius(0)
}

/// Compact left-rail rack list: stable slot numbers, name, mini activity, S/M,
/// and display-only reorder controls (never altering host slot, MIDI, or automation identity).
pub(super) fn parts_rail(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
) -> El {
    let add = ui::press(
        ui,
        t,
        "parts-rail-add",
        Some(Icon::Plus),
        "Add instrument",
        PressTone::Quiet,
    );
    if add.changed {
        app.view.selection.toggle_left_rail(LeftRail::Browse);
        app.view.browser_hidden = false;
        ui.focus("search");
    }
    let compare_btn = (app.parts.len() > 1 && app.view.selection.workspace == Workspace::Perform)
        .then(|| {
            let mut cmp = app.view.selection.compare_parts;
            let btn = ui::switch(
                ui,
                t,
                "parts-rail-compare",
                SwitchKind::Plain,
                "Compare",
                &mut cmp,
                true,
            );
            if btn.changed {
                app.view.selection.compare_parts = cmp;
                if cmp {
                    for p in &mut app.parts {
                        p.open = true;
                    }
                }
            }
            btn.el
                .tip("Show all open instrument faces together in Perform")
        });
    let mut head_end = Vec::new();
    if let Some(cmp) = compare_btn {
        head_end.push(cmp);
    }
    head_end.push(add.el);
    let head = ui::head(
        t,
        Plane::Sidebar,
        htight([
            ui::text(t, "Parts", TextSize::Caption, TextTone::Primary),
            ui::num(t, app.parts.len().to_string(), "00"),
        ]),
        htight(head_end),
    )
    .shrink(0);

    let ordered = app.view.selection.ordered_indices(&app.parts);
    let active_slot = app.view.selection.active_slot;
    let total = ordered.len();
    let mut rows = Vec::with_capacity(total);
    let mut select_slot: Option<usize> = None;
    let mut move_slot: Option<(usize, isize)> = None;

    for (pos, &n) in ordered.iter().enumerate() {
        let slot = slot_id_of(&app.parts, n);
        let row_id = format!("parts-row-{slot}");
        if let Some(Carried { library, preset }) = ui.dropped_on::<Carried>(row_id.as_str()) {
            out.push(Action::Replace {
                part: n,
                library,
                preset,
            });
        }
        let over = ui.group_hovered(row_id.as_str()) && ui.dragging::<Carried>().is_some();
        let selected = active_slot == Some(slot);
        let Some(p) = app.parts.get_mut(n) else {
            continue;
        };
        let playing = p.level.first().is_some_and(|l| l.iter().any(|&l| l > 0.));
        let dot = if playing {
            flat_swatch(t, part_color(slot)).size(MARK * 2., MARK * 2.)
        } else {
            morf_kit::dot(t, Tone::Raised).size(MARK * 2., MARK * 2.)
        }
        .pill()
        .shrink(0);
        let sm = solo_mute(ui, t, p, n, &format!("parts-row-{slot}-sm"), out);
        let up = (pos > 0).then(|| {
            let r = ui::press(
                ui,
                t,
                format!("parts-row-{slot}-up"),
                Some(Icon::Up),
                "Move up in list",
                PressTone::Quiet,
            );
            if r.changed {
                move_slot = Some((slot, -1));
            }
            r.el
        });
        let down = (pos + 1 < total).then(|| {
            let r = ui::press(
                ui,
                t,
                format!("parts-row-{slot}-down"),
                Some(Icon::Down),
                "Move down in list",
                PressTone::Quiet,
            );
            if r.changed {
                move_slot = Some((slot, 1));
            }
            r.el
        });
        let name_id = format!("parts-row-{slot}-pick");
        if activated(ui, &name_id) {
            select_slot = Some(slot);
        }
        let slot_tag = ui::num(t, format!("{:02}", slot + 1), "00");
        let name_el = ui::text(
            t,
            p.name.as_str(),
            TextSize::Caption,
            if selected {
                TextTone::Primary
            } else {
                TextTone::Secondary
            },
        )
        .grow(1)
        .min_w(0)
        .tip(format!("{:02} {} · {}", slot + 1, p.name, p.library));
        let pick_area = htight([slot_tag, name_el, dot])
            .grow(1)
            .min_w(0)
            .h(ROW)
            .cursor(Cursor::Pointer)
            .control(a11y_button(format!(
                "Select part {:02} {}",
                slot + 1,
                p.name
            )))
            .id(&name_id);
        let mut end = Vec::with_capacity(3);
        if let Some(u) = up {
            end.push(u);
        }
        if let Some(d) = down {
            end.push(d);
        }
        end.push(sm);
        let edge = flat_swatch(t, part_color(slot)).w(MARK).h(ROW).shrink(0);
        let plane = if selected {
            Plane::Control
        } else {
            Plane::Sidebar
        };
        let row_el = ui::region(
            t,
            plane,
            htight([edge, pick_area, htight(end).shrink(0)])
                .pad(edges(0., TIGHT, 0., 0.))
                .h(ROW),
        )
        .when(over, |e| ui::framed(t, e))
        .shrink(0)
        .id(&row_id);
        rows.push(row_el);
    }

    if let Some(slot) = select_slot {
        app.view.selection.select_slot(&app.parts, slot);
    }
    if let Some((slot, delta)) = move_slot {
        app.view.selection.move_display(slot, delta);
    }

    let drop_foot = foot(ui, t, app);
    dropped_on_rack(ui, out);
    col![
        head,
        morf_kit::rule(t),
        col(rows)
            .align(Align::Stretch)
            .scroll_y()
            .grow(1)
            .min_h(0)
            .id("parts-rail-list"),
        morf_kit::rule(t),
        drop_foot,
    ]
    .align(Align::Stretch)
    .h(Len::Pct(100.))
    .id("parts-rail-panel")
}

pub(super) fn view(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let t = app.look.kit();
    if app.parts.is_empty() && app.loading != Some(super::Loading::New) {
        if app.single {
            let detail = app
                .report
                .iter()
                .rev()
                .find(|line| !line.is_empty())
                .cloned()
                .unwrap_or_else(|| "Loading the configured instrument…".into());
            return vgroup([
                spacer(),
                title(&app.title),
                dim(detail.clone()).lines(6).tip(detail),
                spacer(),
            ])
            .align(Align::Center)
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
            .id("rack");
        }
        dropped_on_rack(ui, out);
        let open_browse = (app.view.selection.left_rail != LeftRail::Browse).then(|| {
            let btn = ui::press(
                ui,
                &t,
                "rack-open-browse",
                Some(Icon::Search),
                "Browse instruments",
                PressTone::Primary,
            );
            if btn.changed {
                app.view.selection.toggle_left_rail(LeftRail::Browse);
                app.view.browser_hidden = false;
                ui.focus("search");
            }
            btn.el
        });
        let mut empty_items = vec![
            spacer(),
            title("Pick an instrument"),
            dim("Choose one in the browser and it plays here."),
        ];
        if let Some(btn) = open_browse {
            empty_items.push(btn);
        }
        empty_items.push(spacer());
        return vgroup(empty_items)
            .align(Align::Center)
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
            .id("rack");
    }
    let room = ui
        .rect("rack")
        .map_or(0., |r| (f64::from(r.w) - 2. * f64::from(SPACE)).max(0.));
    let rack_h = ui.rect("rack").map_or(0., |r| r.h);

    // Configured single-instrument mode keeps its dedicated standalone presentation untouched.
    // Normal mode renders one active canvas (or explicit Perform-only comparison when opted in).
    let visible_indices: Vec<usize> = if app.single {
        (0..app.parts.len()).collect()
    } else if app.view.selection.workspace == Workspace::Perform && app.view.selection.compare_parts
    {
        app.view.selection.ordered_indices(&app.parts)
    } else {
        app.view
            .selection
            .active_index(&app.parts)
            .into_iter()
            .collect()
    };
    let in_edit = !app.single && app.view.selection.workspace == Workspace::Edit;
    let compare = !app.single && visible_indices.len() > 1;
    let mut strips = Vec::new();
    for n in visible_indices {
        let slot = slot_id_of(&app.parts, n);
        let cover = if in_edit { None } else { art(app, n) };
        let id = format!("part-{n}-band");
        if let Some(Carried { library, preset }) = ui.dropped_on::<Carried>(id.as_str()) {
            out.push(Action::Replace {
                part: n,
                library,
                preset,
            });
        }
        let over = ui.group_hovered(id.as_str()) && ui.dragging::<Carried>().is_some();
        let open = app.single || compare || app.parts.get(n).is_some_and(|p| p.open);
        if let Some(p) = app.parts.get_mut(n) {
            part::open_in_editor(p, &mut app.view);
        }
        let faced = app
            .parts
            .get(n)
            .is_some_and(|p| Stage::of(p) == Stage::Face);
        // A lone instrument's face is all there is; without one its stages still need their strip.
        let shows_tabs = open && !(app.single && faced);
        let edge = flat_swatch(&t, part_color(slot))
            .w(MARK)
            .h(Len::Pct(100.))
            .shrink(0);
        let tall = if in_edit {
            TABS
        } else if shows_tabs {
            ROW + TABS
        } else {
            ROW
        };
        if in_edit {
            let tab_bar = tabs(ui, &t, app, n, out).h(TABS).shrink(1).min_w(0);
            strips.push(
                band(
                    &t,
                    htight([edge, tab_bar.grow(1).min_w(0)]).align(Align::Stretch),
                    None,
                    TABS,
                )
                .when(over, |e| ui::framed(&t, e))
                .id(id),
            );
        } else {
            let head = header(ui, &t, app, n, out).h(ROW).shrink(1).min_w(0);
            let head = if shows_tabs {
                let tab_bar = ui::region(
                    &t,
                    Plane::Sidebar,
                    tabs(ui, &t, app, n, out).h(TABS).shrink(1).min_w(0),
                )
                .h(TABS)
                .shrink(0);
                col![head, tab_bar]
            } else {
                head
            };
            strips.push(
                band(
                    &t,
                    htight([edge, head.grow(1).min_w(0)]).align(Align::Stretch),
                    cover,
                    tall,
                )
                .when(over, |e| ui::framed(&t, e))
                .id(id),
            );
        }
        let has_warning = app.parts.get(n).is_some_and(Part::has_health_warning);
        let banner_h = if has_warning {
            strips.push(morf_kit::rule(&t));
            strips.push(warning_banner(ui, &t, app, n, out));
            CONTROL + HAIR
        } else {
            0.
        };
        if open && let Some(p) = app.parts.get_mut(n) {
            let below = if compare {
                let next = ROW + HAIR;
                (rack_h - tall - banner_h - HAIR - next).max(0.)
            } else {
                (rack_h - tall - banner_h - HAIR).max(0.)
            };
            let body = part::view(
                ui,
                p,
                n,
                (room, f64::from(below)),
                app.single,
                &mut app.view,
                out,
            );
            if compare || app.single {
                strips.push(body);
            } else {
                strips.push(body.grow(1).min_h(0));
            }
        }
        if compare {
            strips.push(morf_kit::rule(&t));
        }
    }
    dropped_on_rack(ui, out);
    if app.loading == Some(super::Loading::New) {
        let stripe = ui::region(&t, Plane::Control, row![])
            .w(MARK)
            .h(Len::Pct(100.))
            .shrink(0);
        strips.push(band(
            &t,
            hstrip([stripe, chip(&t, app.load_progress)]),
            None,
            ROW,
        ));
        strips.push(morf_kit::rule(&t));
    }
    if compare {
        col(strips).scroll().min_h(0).w(Len::Pct(100.)).id("rack")
    } else {
        col(strips)
            .align(Align::Stretch)
            .min_h(0)
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
            .id("rack")
    }
}

fn chip(t: &morf_kit::Tokens, progress: kontra_protocol::LoadSnapshot) -> El {
    let done = ui::region(t, Plane::Control, row![])
        .w(Len::Pct(f32::from(progress.percent)))
        .h(MARK * 2.);
    let bar = ui::region(t, Plane::Well, row![done].w(Len::Pct(100.)).h(MARK * 2.));
    let said = progress.to_string();
    vtight([ink_cap(said.clone()).lines(1), bar])
        .align(Align::Center)
        .grow(1)
        .min_w(TEXT * 11.)
        .a11y(a11y_role("Loading", "progressbar", None))
        .tip(said)
}

fn same_name(part: &str, preset: &str) -> bool {
    let (a, b) = (part.to_lowercase(), preset.to_lowercase());
    !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
}

fn art(app: &mut App, n: usize) -> Option<Arc<kontra_ui_pictures::Image>> {
    let name = &app.parts.get(n)?.library;
    let lib = app.libraries.iter().position(|l| &l.name == name)?;
    let art = &app.libraries.get(lib)?.art;
    super::browser::cover(app.banners.as_mut()?, lib, art)
}

fn band(
    t: &morf_kit::Tokens,
    content: El,
    art: Option<Arc<kontra_ui_pictures::Image>>,
    tall: f32,
) -> El {
    let mut layers = Vec::new();
    if let Some(img) = art {
        layers.push(
            image(img.morf())
                .fit(Fit::Cover)
                .filter(ImageFilter::Linear)
                .w(Len::Pct(100.))
                .h(ROW * 2.),
        );
        layers.push(
            block(Len::Fill, Len::Fill)
                .fill_gradient(kontra_design::banner_wash_gradient())
                .w(Len::Pct(75.))
                .h(ROW * 2.)
                .pass_through(),
        );
    }
    layers.push(content.w(Len::Pct(100.)).h(Len::Pct(100.)));
    ui::region(t, Plane::Panel, stack(layers).w(Len::Pct(100.)).h(tall))
        .clip()
        .shrink(0)
}

/// A part's pan: its reading over a slim bar.
pub(super) fn pan(ui: &mut Ui, id: String, value: &mut f64) -> Response {
    kontra_design::pan(ui, id, value)
}

/// Solo and mute side by side (`ui::switch` — amber Solo left, crimson Mute right).
pub(super) fn solo_mute(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    p: &mut Part,
    n: usize,
    id: &str,
    out: &mut Vec<Action>,
) -> El {
    let solo = ui::switch(
        ui,
        t,
        format!("{id}-solo"),
        SwitchKind::Solo,
        "Solo",
        &mut p.solo,
        true,
    );
    let mute = ui::switch(
        ui,
        t,
        format!("{id}-mute"),
        SwitchKind::Mute,
        "Mute",
        &mut p.mute,
        true,
    );
    if solo.changed {
        out.push(Action::Solo(n, p.solo));
    }
    if mute.changed {
        out.push(Action::Mute(n, p.mute));
    }
    ui::across(t, [solo.el, mute.el]).shrink(0)
}

/// The output choices: the host's pick, then the stereo pairs with the parts on each.
pub(super) fn outputs(parts: &[Part]) -> Vec<String> {
    let on = |k: u8| {
        parts
            .iter()
            .filter(|p| p.output == k)
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    std::iter::once("Automatic".to_owned())
        .chain((1..=16).map(|k| match on(k) {
            names if names.is_empty() => format!("st.{k}"),
            names => format!("st.{k} · {names}"),
        }))
        .collect()
}

/// A part's output dropdown with honest 1-based stereo pair labels (`st.1`..`st.16`),
/// avoiding the false `Automatic` vs `st.1` split (both encode to host pair 0).
pub(super) fn output(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    n: usize,
    id: String,
    out: &mut Vec<Action>,
) -> El {
    let on = |k: u8| {
        app.parts
            .iter()
            .filter(|p| p.output.max(1) == k)
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let labels: Vec<String> = (1..=16u8)
        .map(|k| match on(k) {
            names if names.is_empty() => format!("st.{k}"),
            names => format!("st.{k} · {names}"),
        })
        .collect();
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let Some(k) = app.parts.get(n).map(|p| p.output.max(1)) else {
        return spacer();
    };
    let label = format!("st.{k}");
    let d = super::dropdown(
        ui,
        t,
        &mut app.view.menu,
        &id,
        (Some(Icon::Output), &label, "Output"),
        &refs,
        Some(usize::from(k - 1)),
    );
    if let Some(pair) = d.changed.and_then(|idx| u8::try_from(idx + 1).ok()) {
        out.push(Action::Output(n, pair));
        if let Some(p) = app.parts.get_mut(n) {
            p.output = pair;
        }
    }
    d.el
}

#[derive(Default)]
struct RackPresetCache {
    key: u64,
    title: String,
    family: Vec<usize>,
    listed: Vec<String>,
    named: Option<String>,
    picked: Option<usize>,
    edits: &'static [&'static str],
}

fn midi_channels() -> &'static [String] {
    static CHANNELS: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        std::iter::once("Omni".to_owned())
            .chain((0..64u8).map(|c| format!("{}{}", char::from(b'A' + c / 16), c % 16 + 1)))
            .collect()
    });
    CHANNELS.as_slice()
}

fn header(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App, n: usize, out: &mut Vec<Action>) -> El {
    let id = |what: &str| format!("part-{n}-{what}");
    let tempo_el = app.single.then(|| super::tempo(ui, app, &id("tempo"), out));
    let output = output(ui, t, app, n, id("output"), out);
    let loading = app.loading == Some(super::Loading::Part(n));
    let progress = app.load_progress;

    let (title, family, listed, named, picked, edits) = {
        let Some(p) = app.parts.get(n) else {
            return spacer();
        };
        let lib = app.libraries.iter().find(|l| l.name == p.library);
        let presets: &[String] = lib.map_or(&[], |l| l.presets.as_slice());
        let recalls: &[usize] = lib.map_or(&[], |l| l.recalls.as_slice());
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (
            p.library.as_str(),
            p.name.as_str(),
            p.preset,
            presets.len(),
            presets.as_ptr() as usize,
            presets.first().map(String::as_str),
            presets.last().map(String::as_str),
            p.preset.and_then(|c| presets.get(c)).map(String::as_str),
            recalls.len(),
            recalls.as_ptr() as usize,
            recalls.first().copied(),
            recalls.last().copied(),
        )
            .hash(&mut h);
        let cache_key = h.finish();
        let cache = ui.local::<RackPresetCache>(id("preset-cache"));
        if cache.key != cache_key {
            let names = super::preset::names(presets);
            let title = match p.preset.and_then(|c| names.get(c)) {
                Some(preset) if same_name(&p.name, preset) => p.library.clone(),
                _ => p.name.clone(),
            };
            let family =
                kontra_ui_model::displayed_preset_family("".as_ref(), presets, recalls, p.preset);
            let listed: Vec<String> = family
                .iter()
                .filter_map(|&idx| names.get(idx).cloned())
                .collect();
            let current = p.preset.filter(|&idx| idx < names.len());
            let named = current.and_then(|c| names.get(c)).cloned();
            let picked = current.and_then(|c| family.iter().position(|&idx| idx == c));
            let playing = current.and_then(|c| presets.get(c)).map(String::as_str);
            let edits = super::preset::edits(playing);
            *cache = RackPresetCache {
                key: cache_key,
                title,
                family,
                listed,
                named,
                picked,
                edits,
            };
        }
        (
            cache.title.clone(),
            cache.family.clone(),
            cache.listed.clone(),
            cache.named.clone(),
            cache.picked,
            cache.edits,
        )
    };

    let slot = slot_id_of(&app.parts, n);
    let rack_full = app.parts.len() >= kontra_protocol::MAX_PARTS;
    let menu = &mut app.view.menu;
    let Some(p) = app.parts.get_mut(n) else {
        return spacer();
    };
    let slot_badge = ui::num(t, format!("{:02}", slot + 1), "00").pad(edges(0., 0., 0., TIGHT));
    let name = txt(title)
        .text_size(TEXT + HAIR)
        .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
        .lines(1)
        .min_w(TEXT * 6.)
        .shrink(1)
        .grow(1)
        .tip(format!("{:02} {}\n{}", slot + 1, p.name, p.library));
    let name = if loading {
        hstrip([name, chip(t, progress)]).grow(1).min_w(0)
    } else {
        name
    };
    let listed_refs: Vec<&str> = listed.iter().map(String::as_str).collect();
    let starred;
    let shown = match (named.as_deref(), p.modified) {
        (Some(name), true) => {
            starred = format!("{name} *");
            starred.as_str()
        }
        (Some(name), false) => name,
        (None, _) => "Select preset…",
    };
    let preset = super::dropdown(
        ui,
        t,
        menu,
        &id("preset"),
        (None, shown, &format!("Preset: {shown}")),
        &listed_refs,
        picked,
    );
    if let Some(preset) = preset.changed.and_then(|k| family.get(k).copied()) {
        out.push(Action::Switch { part: n, preset });
    }
    let mut edit = None;
    let prev = icon_button(ui, id("prev"), Icon::Left, "Previous preset", false);
    let next = icon_button(ui, id("next"), Icon::Right, "Next preset", false);
    for (r, by) in [(&prev, -1), (&next, 1)] {
        if r.changed {
            out.push(Action::Step { part: n, by });
        }
    }
    let save = app
        .single
        .then(|| ui::press(ui, t, id("save-preset"), None, "Save…", PressTone::Quiet));
    let save_name = named.as_deref().unwrap_or(&p.name).to_owned();
    let channels = midi_channels();
    let refs: Vec<&str> = channels.iter().map(String::as_str).collect();
    let ch = super::dropdown(
        ui,
        t,
        menu,
        &id("channel"),
        (
            Some(Icon::Midi),
            refs.get(usize::from(p.channel)).copied().unwrap_or("Omni"),
            "MIDI channel",
        ),
        &refs,
        Some(usize::from(p.channel)),
    );
    if let Some(c) = ch.changed.and_then(|c| u8::try_from(c).ok()) {
        p.channel = c;
        out.push(Action::Channel(n, c));
    }
    let mut value = p.pan;
    let pan = pan(ui, id("pan"), &mut value);
    if pan.changed {
        p.pan = value;
        out.push(Action::Pan(n, value));
    }
    let mut value = p.volume;
    let vol = knob(
        ui,
        id("volume"),
        ("Volume", &db(value)),
        &mut value,
        -60.0..=12.0,
        0.,
    );
    if vol.changed {
        p.volume = value;
        out.push(Action::Volume(n, value));
    }
    let mut value = p.tune;
    let readout = format!("{value:.2}");
    let tune = nudge(
        ui,
        id("tune"),
        (Icon::Tune, "Tune"),
        &mut value,
        -36.0..=36.0,
        0.,
        &readout,
    );
    if tune.changed {
        p.tune = (value * 100.).round() / 100.;
        out.push(Action::Tune(n, p.tune));
    }
    let vol_readout = tally(format!("{:.1}", p.volume), "-00.0", Tone::Ink);
    let solo_mute = solo_mute(ui, t, p, n, &id("sm"), out);
    let playing = p.level.first().is_some_and(|l| l.iter().any(|&l| l > 0.));
    let dot = if playing {
        flat_swatch(t, part_color(slot)).size(MARK * 2., MARK * 2.)
    } else {
        morf_kit::dot(t, Tone::Raised).size(MARK * 2., MARK * 2.)
    }
    .pill()
    .shrink(0)
    .tip(if playing { "Playing" } else { "Silent" });
    let open = menu.as_deref() == Some(id("more").as_str());
    let more = icon_button(
        ui,
        id("more"),
        Icon::More,
        if open { "" } else { "More" },
        false,
    );
    let bank_selector = (!p.bank_programs.is_empty()).then(|| {
        let labels: Vec<String> = p
            .bank_programs
            .iter()
            .map(|(prog, name)| format!("P{:03} · {name}", usize::from(*prog) + 1))
            .collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let active_idx = p
            .bank_program
            .and_then(|cur| p.bank_programs.iter().position(|(prog, _)| *prog == cur));
        let active_label = active_idx
            .and_then(|i| refs.get(i).copied())
            .unwrap_or("Bank");
        let drop = super::dropdown(
            ui,
            t,
            menu,
            &id("bank-program"),
            (None, active_label, "Instrument Bank Program"),
            &refs,
            active_idx,
        );
        if let Some((prog, _)) = drop
            .changed
            .and_then(|idx| p.bank_programs.get(idx).cloned())
        {
            p.bank_program = Some(prog);
            out.push(Action::BankProgram {
                part: n,
                program: prog,
            });
        }
        drop.el
    });
    let mut items = vec![
        if app.single {
            block(CONTROL, 0).shrink(0)
        } else {
            slot_badge
        },
        name,
    ];
    let preset_box = preset.el.w(TEXT * 12.).min_w(CONTROL * 4.).shrink(1);
    let preset_nav = hhair([prev.el, preset_box, next.el])
        .shrink(1)
        .min_w(CONTROL * 4.);
    items.push(preset_nav);
    if let Some(save) = &save {
        items.push(save.el.clone());
    }
    if let Some(bank_el) = bank_selector {
        items.push(bank_el.w(TEXT * 12.).min_w(CONTROL * 3.).shrink(1));
    }
    if let Some((ref armed_widget, _)) = p.cc_learn_armed {
        let mut armed = true;
        let learn_btn = ui::switch(
            ui,
            t,
            id("cc-learn-cancel"),
            SwitchKind::Plain,
            &format!("MIDI Learn ({armed_widget})"),
            &mut armed,
            true,
        );
        if learn_btn.changed {
            out.push(Action::CcLearnCancel);
        }
        items.push(learn_btn.el.tip("Click to cancel MIDI CC Learn"));
    }
    let vol_pair = htight([vol.el, vol_readout]).shrink(0);
    // Same cell for every channel and output name: columns hold from part to part.
    let cell = |el: El, room: f32| row![el].justify(Justify::Center).min_w(room).shrink(0);
    let tight = htight([
        ch.el.clone(),
        output.clone(),
        pan.el.clone(),
        tune.el.clone(),
    ]);
    let (channel, output) = (cell(ch.el, TEXT * 5.5), cell(output, TEXT * 6.));
    if let Some(tempo_el) = tempo_el {
        items.extend([tempo_el, output, pan.el, tune.el, vol_pair]);
    } else {
        // Short of room, the cells close up, then the output leaves: the mixer has it too.
        // Pan and tune stay.
        let mix = htight([pan.el, tune.el]).shrink(0);
        let secondary = fits![
            htight([channel.clone(), output, mix.clone()]).shrink(0),
            tight.shrink(0),
            htight([channel, mix.clone()]).shrink(0),
            mix
        ]
        .shrink(1)
        .min_w(0);
        items.extend([secondary, vol_pair, solo_mute, dot, more.el]);
    }
    if !app.single && toggle_menu(menu, &id("more"), more.changed) {
        let dup_label = if rack_full {
            "Duplicate (rack full)"
        } else {
            "Duplicate"
        };
        let mut more_items: Vec<&str> = edits.to_vec();
        if !p.cc_bindings.is_empty() {
            more_items.push("Clear MIDI CCs");
        }
        more_items.extend([dup_label, "Remove"]);
        let m = super::framed_menu(ui, t, menu, &id("more"), &more_items, None);
        match m.changed.and_then(|i| more_items.get(i)).copied() {
            Some("Clear MIDI CCs") => out.push(Action::CcClearAll(n)),
            Some("Duplicate") if !rack_full => out.push(Action::Duplicate(n)),
            Some("Duplicate (rack full)") => {}
            Some("Remove") => out.push(Action::Remove(n)),
            Some(pick) => edit = Some((pick, named.as_deref().unwrap_or(&p.name).to_owned())),
            None => {}
        }
        items.push(m.el);
    }
    if save.as_ref().is_some_and(|s| s.changed) && edit.is_none() {
        edit = Some(("Save preset as…", save_name));
    }
    if let Some((pick, name)) = edit {
        super::preset::picked(app, n, &name, pick, out);
        ui.focus("preset-name");
        app.view.select_name = true;
    }
    htight(items).pad(edges(0., SPACE, 0., 0.)).shrink(0)
}

/// The context bar under a part's header (Perform: Interface/Controls switcher + play options;
/// Edit: breadcrumb + editor tool strip + history/save actions).
fn tabs(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App, n: usize, out: &mut Vec<Action>) -> El {
    let slot = slot_id_of(&app.parts, n);
    let single = app.single;
    let view = &mut app.view;
    let Some(p) = app.parts.get_mut(n) else {
        return spacer();
    };
    let mut items = Vec::new();
    let stage = Stage::of(p);
    if single {
        items.push(block(CONTROL - SPACE, 0).shrink(0));
        for (which, label, tab_of) in Stage::ALL {
            if which.shows(p) {
                let tab_r = tab(ui, format!("part-{n}-tab-{label}"), label, stage == which);
                if tab_r.changed {
                    p.tab = tab_of;
                }
                items.push(tab_r.el);
            }
        }
    } else if stage == Stage::Edit {
        let crumb = format!("{:02} {}", slot + 1, p.name);
        items.push(
            ui::text(t, crumb, TextSize::Caption, TextTone::Primary)
                .pad((SPACE, 0.))
                .shrink(0),
        );
    } else {
        // Perform workspace: show Interface / Controls presentation toggle only when both exist.
        let has_face = Stage::Face.shows(p);
        let has_controls = Stage::Play.shows(p);
        if has_face && has_controls {
            let face_tab = tab(
                ui,
                format!("part-{n}-tab-Face"),
                "Interface",
                stage == Stage::Face,
            );
            if face_tab.changed {
                p.tab = super::PartTab::Interface;
                view.selection.set_perform_mode(PerformMode::Interface);
            }
            let ctrl_tab = tab(
                ui,
                format!("part-{n}-tab-Play"),
                "Controls",
                stage == Stage::Play,
            );
            if ctrl_tab.changed {
                p.tab = super::PartTab::Sound;
                view.selection.set_perform_mode(PerformMode::Controls);
            }
            items.push(block(TIGHT, 0).shrink(0));
            items.push(face_tab.el);
            items.push(ctrl_tab.el);
        } else {
            items.push(block(TIGHT, 0).shrink(0));
            let label = if stage == Stage::Face {
                "Interface"
            } else {
                "Controls"
            };
            items.push(ui::text(t, label, TextSize::Caption, TextTone::Secondary).shrink(0));
        }
    }
    let editing = (stage == Stage::Edit).then(|| super::editor::strip(ui, p, n, view, out));
    let (views, edits) = editing.unzip();
    if let Some(views) = views {
        items.extend([
            row![seam()].h(CONTROL).shrink(0),
            views.shrink(0).id(format!("part-{n}-strip-views")),
        ]);
    }
    let menu = &mut view.menu;
    if stage == Stage::Face {
        let now = p.look.unwrap_or(view.face_look);
        let at = Presentation::ALL.iter().position(|l| *l == now);
        let label = at
            .and_then(|a| Presentation::LABELS.get(a))
            .copied()
            .unwrap_or("");
        let pick = super::dropdown(
            ui,
            t,
            menu,
            &format!("part-{n}-look"),
            (None, label, "How this interface is drawn"),
            &Presentation::LABELS,
            at,
        );
        if let Some(&l) = pick.changed.and_then(|a| Presentation::ALL.get(a)) {
            p.look = Some(l);
        }
        items.push(pick.el);
    }
    let art = p
        .articulations
        .get(p.articulation)
        .map(|a| a.0.clone())
        .unwrap_or_default();
    items.push(spacer());
    if stage == Stage::Face && !art.is_empty() {
        items.push(
            dim(art.clone())
                .lines(1)
                .min_w(0)
                .shrink(1)
                .pad((SPACE, 0.))
                .tip(art),
        );
    }
    if p.has_health_warning() {
        let id = format!("part-{n}-needs");
        let tip = p
            .health_warning_summary()
            .unwrap_or_else(|| "What it needs to play fully".to_owned());
        let r = icon_button(ui, id.clone(), Icon::Warning, &tip, false);
        items.push(r.el);
        if toggle_popup(ui, menu, &id, r.changed) {
            let mut popup_lines = Vec::new();
            for issue in p.script_issues.iter().filter(|s| s.is_problem()) {
                popup_lines.push(format_script_issue_line(issue));
            }
            if let Some(health) = &p.health_summary {
                let dropped = health.dropped_zones();
                if dropped > 0 {
                    popup_lines.push(format!(
                        "Zones: {} / {} prepared ({dropped} dropped)",
                        health.zones_prepared, health.zones_translated
                    ));
                }
                popup_lines.extend(
                    health
                        .runtime_gaps
                        .iter()
                        .chain(&health.unsupported_ui)
                        .cloned(),
                );
                for (reason, count) in &health.unprepared_reasons {
                    popup_lines.push(format!("Unprepared ({count}): {reason}"));
                }
                for file in &health.missing_files {
                    popup_lines.push(format!("Missing asset: {file}"));
                }
            }
            for need in &p.needs {
                if !popup_lines.contains(need) {
                    popup_lines.push(need.clone());
                }
            }
            let lines: Vec<El> = popup_lines
                .into_iter()
                .map(|l| ink_cap(l).wrap_text().w(TEXT * 22.))
                .collect();
            let view_btn = ui::press(
                ui,
                t,
                format!("{id}-report"),
                None,
                "View Report",
                PressTone::Primary,
            );
            if view_btn.changed {
                view.tab = Tab::Report;
                *menu = None;
            }
            let copy_btn = ui::press(
                ui,
                t,
                format!("{id}-copy"),
                None,
                "Copy Report",
                PressTone::Quiet,
            );
            if copy_btn.changed {
                out.push(Action::CopyDiagnostics);
            }
            let actions_row = htight([view_btn.el, copy_btn.el]).pad(TIGHT);
            items.push(
                ui::region(
                    t,
                    Plane::Popup,
                    ui::down(
                        t,
                        [
                            vtight(lines)
                                .pad(TIGHT)
                                .scroll()
                                .max_w(TEXT * 24.)
                                .max_h(TEXT * 20.)
                                .id(format!("{id}-list")),
                            actions_row,
                        ],
                    ),
                )
                .pin(Pin::to(&id).below())
                .id(format!("{id}-popup")),
            );
        }
    }
    if let Some(edits) = edits {
        items.push(edits.id(format!("part-{n}-strip-edits")));
        return htight(items).pad(edges(0., SPACE, 0., 0.)).shrink(0);
    }
    let nl = ui::switch(
        ui,
        t,
        format!("part-{n}-note-length"),
        SwitchKind::Plain,
        "Note Length",
        &mut p.note_length,
        true,
    );
    if nl.changed {
        out.push(Action::NoteLength(n, p.note_length));
    }
    items.push(nl.el.tip("Play only for the note length (0 release)"));
    const VELOCITY: [u8; 3] = [0, 64, 127];
    let at = VELOCITY.iter().position(|&v| v == p.velocity);
    let labels = ["Auto", "64", "127"];
    let v = super::dropdown(
        ui,
        t,
        menu,
        &format!("part-{n}-velocity"),
        (
            None,
            at.and_then(|a| labels.get(a)).copied().unwrap_or("Auto"),
            "Audition velocity: as played, or fixed",
        ),
        &["Auto: as played", "64", "127"],
        at,
    );
    if let Some(&vel) = v.changed.and_then(|a| VELOCITY.get(a)) {
        p.velocity = vel;
        out.push(Action::Velocity(n, vel));
    }
    items.push(v.el);
    htight(items).pad(edges(0., SPACE, 0., 0.)).shrink(0)
}

fn format_script_issue_line(issue: &ScriptIssue) -> String {
    let slot_num = issue.slot + 1;
    let name = if issue.name.is_empty() {
        "Script"
    } else {
        issue.name.as_str()
    };
    let dialect = if issue.dialect.is_empty() {
        "Script"
    } else {
        issue.dialect.as_str()
    };
    if issue.is_compile_error() {
        if issue.detail.is_empty() {
            format!("Slot {slot_num} ({name}, {dialect}): FAILED to compile")
        } else {
            format!(
                "Slot {slot_num} ({name}, {dialect}): FAILED — {}",
                issue.detail
            )
        }
    } else if issue.is_runtime_fault() {
        let count = issue.fault_count.max(1);
        let noun = if count == 1 {
            "runtime fault"
        } else {
            "runtime faults"
        };
        if issue.detail.is_empty() {
            format!("Slot {slot_num} ({name}, {dialect}): {count} {noun}")
        } else {
            format!(
                "Slot {slot_num} ({name}, {dialect}): {count} {noun} — {}",
                issue.detail
            )
        }
    } else if issue.detail.is_empty() {
        format!("Slot {slot_num} ({name}, {dialect}): {}", issue.status)
    } else {
        format!(
            "Slot {slot_num} ({name}, {dialect}): {} — {}",
            issue.status, issue.detail
        )
    }
}

fn warning_banner(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    n: usize,
    out: &mut Vec<Action>,
) -> El {
    let (summary, severe) = app
        .parts
        .get(n)
        .map(|p| {
            (
                p.health_warning_summary()
                    .unwrap_or_else(|| "Load warnings".to_owned()),
                p.has_script_compile_error(),
            )
        })
        .unwrap_or_default();
    let view_btn = ui::press(
        ui,
        t,
        format!("part-{n}-view-report"),
        None,
        "View Report",
        PressTone::Quiet,
    );
    if view_btn.changed {
        app.view.tab = Tab::Report;
    }
    let copy_btn = ui::press(
        ui,
        t,
        format!("part-{n}-copy-report"),
        None,
        "Copy Report",
        PressTone::Quiet,
    );
    if copy_btn.changed {
        out.push(Action::CopyDiagnostics);
    }
    let tone = if severe {
        TextTone::Danger
    } else {
        TextTone::Warning
    };
    let icon_color = t.tone(if severe { Tone::Danger } else { Tone::Warning });
    let start = hstrip([
        glyph(Icon::Warning, TEXT, icon_color.into(), false),
        ui::text(t, summary.clone(), TextSize::Caption, tone)
            .grow(1)
            .tip(summary),
    ]);
    let end = htight([view_btn.el, copy_btn.el]);
    ui::head(t, Plane::Well, start, end)
        .w(Len::Pct(100.))
        .id(format!("part-{n}-warning-banner"))
}

fn foot(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App) -> El {
    let dragging = ui.dragging::<Carried>().is_some();
    let id = "rack-drop";
    let hit = activated(ui, id);
    if hit {
        app.view.browser_hidden = false;
        ui.focus("search");
    }
    let label = if dragging {
        "Drop here to add as a new part"
    } else {
        "Add an instrument"
    };
    let text = ui::text(
        t,
        label,
        TextSize::Caption,
        if dragging {
            TextTone::Primary
        } else {
            TextTone::Secondary
        },
    );
    let body = htight([
        glyph(
            Icon::Plus,
            SMALL,
            if dragging {
                ink()
            } else {
                crate::theme::secondary()
            },
            false,
        ),
        text,
    ])
    .justify(Justify::Center)
    .h(ROW)
    .w(Len::Pct(100.));
    let el = if dragging {
        ui::region(t, Plane::Panel, body)
    } else {
        body
    };
    el.control(a11y_button(label)).id(id)
}

#[cfg(test)]
mod tests {
    use super::same_name;

    #[test]
    fn same_name_spots_the_preset_that_names_the_part() {
        assert!(same_name("Vanguard", "Vanguard"));
        assert!(same_name("Vanguard.nki", "Vanguard"));
        assert!(same_name("Areia Strings", "strings"));
        assert!(!same_name("Areia", "Legato"));
        assert!(!same_name("", "Legato"));
    }
}
