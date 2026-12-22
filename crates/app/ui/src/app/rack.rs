//! The rack: one header per part, as v2 drew it (preset, channel, output,
//! pan, volume, tune, solo, mute), its tabs and view below when open.

use std::sync::Arc;

use morf::prelude::*;

use super::browser::Carried;
use super::{Action, App, Part, PartTab, Presentation, db, part};
use crate::kit::{self, Icon, Response, button, icon_button, knob, latch, nudge, rule, tab};
use crate::theme::{
    CONTROL, HAIR, MARK, SMALL, SPACE, TEXT, TIGHT, ink, lift, part_color, secondary, surface,
};
use kontra_design::{a11y_button, a11y_role, activated, fade};

/// A preset dropped on free rack space, or on its foot, adds a part. The
/// rack holds the part headers, so it asks after them: a drop on a header
/// is theirs.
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

pub(super) fn view(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    if app.parts.is_empty() && app.loading != Some(super::Loading::New) {
        if app.single {
            let failed = app
                .report
                .iter()
                .rev()
                .find(|line| !line.is_empty())
                .cloned();
            let detail = failed.unwrap_or_else(|| "Loading the configured instrument…".into());
            return col![
                spacer(),
                title(&app.title),
                caption(detail.clone())
                    .fill(secondary())
                    .lines(6)
                    .tip(detail),
                spacer(),
            ]
            .gap(SPACE)
            .align(Align::Center)
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
            .id("rack");
        }
        dropped_on_rack(ui, out);
        return col![
            spacer(),
            title("Pick an instrument"),
            caption("Choose one in the browser and it plays here.").fill(secondary()),
            spacer(),
        ]
        .gap(SPACE)
        .align(Align::Center)
        .w(Len::Pct(100.))
        .h(Len::Pct(100.))
        .id("rack");
    }
    // What the rack has of the editor's width for a library's view.
    let room = ui
        .rect("rack")
        .map_or(0., |r| (f64::from(r.w) - 2. * f64::from(SPACE)).max(0.));
    // Fit one open face inside the rack viewport with its two header rows,
    // its rule and the foot below it, so the rack itself never scrolls.
    let height = ui.rect("rack").map_or(0., |r| {
        let h = f64::from(r.h);
        if app.single {
            (h - f64::from(ROW) - f64::from(HAIR)).max(0.)
        } else {
            (h - 2. * f64::from(ROW) - f64::from(TIGHT + SPACE + FOOT) - 2.).max(0.)
        }
    });
    let mut strips = Vec::new();
    for n in 0..app.parts.len() {
        let art = art(app, n);
        // A preset dropped on a part's header replaces what it plays.
        let id = format!("part-{n}-band");
        if let Some(Carried { library, preset }) = ui.dropped_on::<Carried>(id.as_str()) {
            out.push(Action::Replace {
                part: n,
                library,
                preset,
            });
        }
        let over = ui.group_hovered(id.as_str()) && ui.dragging::<Carried>().is_some();
        let open = app.parts.get(n).is_some_and(|p| p.open);
        // One header, one or two rows: a single colour edge and artwork
        // behind both, the tabs under the name, no seam between them.
        let head = header(ui, app, n, out).h(ROW).shrink(1).min_w(0);
        let shows_tabs = open && !app.single;
        let head = if shows_tabs {
            col![head, tabs(ui, app, n, out).h(ROW).shrink(1).min_w(0)]
        } else {
            head
        };
        let edge = block(MARK, Len::Pct(100.))
            .fill(Fill::from(part_color(n)))
            .shrink(0);
        let rows = if shows_tabs { 2 } else { 1 };
        strips.push(
            band(row![edge, head.grow(1).min_w(0)].gap(TIGHT), art, rows)
                .when(over, |e| e.inset_shadow(0., 0., 0., HAIR, ink()))
                .id(id),
        );
        if open && let Some(p) = app.parts.get_mut(n) {
            strips.push(part::view(
                ui,
                p,
                n,
                (room, height),
                app.single,
                &mut app.view,
                out,
            ));
        }
        strips.push(rule());
    }
    dropped_on_rack(ui, out);
    if app.loading == Some(super::Loading::New) {
        let stripe = block(MARK, Len::Pct(100.)).fill(lift(3)).shrink(0);
        let row = row![stripe, chip(app.load_progress)].gap(SPACE);
        strips.push(band(row, None, 1));
        strips.push(rule());
    }
    if !app.single {
        strips.push(foot(ui, app));
    }
    col(strips).scroll().min_h(0).w(Len::Pct(100.)).id("rack")
}

/// What the load is doing, in words, over a bar that fills with it.
fn chip(progress: kontra_protocol::LoadSnapshot) -> El {
    let done = block(Len::Pct(f32::from(progress.percent)), MARK * 2.).fill(fade(Role::Ink, 0.85));
    let bar = row![done]
        .w(Len::Pct(100.))
        .h(MARK * 2.)
        .fill(fade(Role::Ink, 0.1));
    let said = progress.to_string();
    let text = caption(said.clone()).text_size(SMALL).fill(ink()).lines(1);
    // Wide enough for its stage beside a part's name; the rest on hover.
    col![text, bar]
        .gap(TIGHT)
        .align(Align::Center)
        .grow(1)
        .min_w(TEXT * 11.)
        .a11y(a11y_role("Loading", "progressbar", None))
        .tip(said)
}

/// Whether a part's name and its preset's say the same: equal, or one
/// holds the other, letter case aside.
fn same_name(part: &str, preset: &str) -> bool {
    let (a, b) = (part.to_lowercase(), preset.to_lowercase());
    !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
}

/// A header row's height: both rows are one, so the artwork lines up.
const ROW: f32 = CONTROL + 2. * TIGHT;
/// The "Add an instrument" row under the parts.
const FOOT: f32 = CONTROL + 2. * SPACE;
/// The artwork behind a part's header, fading out over this width (v2's).
const BANNER: f32 = crate::artwork::BANNER.0 as f32;

/// Part `n`'s library cover, once it has decoded.
fn art(app: &mut App, n: usize) -> Option<Arc<kontra_ui_pictures::Image>> {
    let name = &app.parts.get(n)?.library;
    let lib = app.libraries.iter().position(|l| &l.name == name)?;
    let art = &app.libraries.get(lib)?.art;
    super::browser::cover(app.banners.as_mut()?, lib, art)
}

/// A part's header, `rows` rows tall, on its library's artwork, as v2 drew
/// it: one image behind both rows, so the header reads as one surface; the
/// names sit on a wash that fades out quickly.
fn band(content: El, art: Option<Arc<kontra_ui_pictures::Image>>, rows: u8) -> El {
    let mut layers = Vec::new();
    if let Some(img) = art {
        // v2's light wash over the dimmed banner, fading out quickly.
        layers.push(
            image(img.morf())
                .fit(Fit::Cover)
                .filter(ImageFilter::Linear)
                .w(BANNER)
                .h(ROW * 2.),
        );
        layers.push(
            kontra_design::banner_wash()
                .w(BANNER * 0.75)
                .h(ROW * 2.)
                .pass_through(),
        );
    }
    layers.push(content.w(Len::Pct(100.)).h(Len::Pct(100.)));
    stack(layers)
        .w(Len::Pct(100.))
        .h(ROW * f32::from(rows))
        .fill(surface())
        .clip()
        .shrink(0)
}

/// The pan a part sits at, for its readout: C, or a side and how far.
pub(super) fn pan_text(pan: f64) -> String {
    let p = (pan * 100.).round();
    match p {
        0. => "C".into(),
        p if p < 0. => format!("{:.0} L", -p),
        p => format!("{p:.0} R"),
    }
}

/// A part's pan: its readout over the classic two-triangle panner.
pub(super) fn pan(ui: &mut Ui, id: String, value: &mut f64) -> Response {
    let text = pan_text(*value);
    let s = kit::pan_wedges(ui, id, value);
    let el = col![caption(text).text_size(TEXT * 0.72).fill(secondary()), s.el]
        .align(Align::Center)
        .shrink(0);
    Response {
        el,
        changed: s.changed,
    }
}

/// Solo and mute side by side; the actions they asked for.
pub(super) fn solo_mute(
    ui: &mut Ui,
    p: &mut Part,
    n: usize,
    id: &str,
    out: &mut Vec<Action>,
) -> El {
    let solo = latch(ui, format!("{id}-solo"), "S", "Solo", p.solo);
    let mute = latch(ui, format!("{id}-mute"), "M", "Mute", p.mute);
    if solo.changed {
        p.solo = !p.solo;
        out.push(Action::Solo(n, p.solo));
    }
    if mute.changed {
        p.mute = !p.mute;
        out.push(Action::Mute(n, p.mute));
    }
    row![solo.el, mute.el].gap(HAIR).shrink(0)
}

/// The output choices: the host's pick, then the stereo pairs with the
/// parts on each.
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

/// A part's output dropdown.
pub(super) fn output(
    ui: &mut Ui,
    app: &mut App,
    n: usize,
    id: String,
    out: &mut Vec<Action>,
) -> El {
    let labels = outputs(&app.parts);
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let Some(k) = app.parts.get(n).map(|p| p.output) else {
        return spacer();
    };
    let label = if k == 0 {
        "Auto".into()
    } else {
        format!("st.{k}")
    };
    let d = kit::dropdown(
        ui,
        &mut app.view.menu,
        &id,
        (Some(Icon::Output), &label, "Output"),
        &refs,
        Some(usize::from(k)),
    );
    if let Some(k) = d.changed.and_then(|k| u8::try_from(k).ok()) {
        out.push(Action::Output(n, k));
        if let Some(p) = app.parts.get_mut(n) {
            p.output = k;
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

fn header(ui: &mut Ui, app: &mut App, n: usize, out: &mut Vec<Action>) -> El {
    use std::hash::{Hash, Hasher};

    let id = |what: &str| format!("part-{n}-{what}");
    let tempo_el = app.single.then(|| super::tempo(ui, app, &id("tempo"), out));
    let output = output(ui, app, n, id("output"), out);
    let loading = app.loading == Some(super::Loading::Part(n));
    let progress = app.load_progress;

    // Borrow library slices without cloning `Vec<String>` / `Vec<usize>`, and
    // memoize preset names + family projection per part keyed on O(1) state.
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

    let menu = &mut app.view.menu;
    let Some(p) = app.parts.get_mut(n) else {
        return spacer();
    };
    let fold = icon_button(
        ui,
        id("fold"),
        if p.open { Icon::Down } else { Icon::Right },
        if p.open { "Fold" } else { "Unfold" },
        false,
    );
    if fold.changed {
        p.open = !p.open;
    }
    let name = body(title)
        .text_size(TEXT + HAIR)
        .fill(ink())
        .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
        .lines(1)
        .min_w(TEXT * 6.)
        .shrink(1)
        .grow(1)
        .tip(format!("{}\n{}", p.name, p.library));
    let name = match loading {
        true => row![name, chip(progress)]
            .gap(SPACE)
            .align(Align::Center)
            .grow(1)
            .min_w(0),
        false => name,
    };
    let listed_refs: Vec<&str> = listed.iter().map(String::as_str).collect();
    // v2's preset field beside the name: what plays, or what to pick; a
    // star once the player changed it, as UVI marks an edited preset.
    let starred;
    let shown = match (named.as_deref(), p.modified) {
        (Some(name), true) => {
            starred = format!("{name} *");
            starred.as_str()
        }
        (Some(name), false) => name,
        (None, _) => "Select preset…",
    };
    let preset = kit::dropdown(
        ui,
        menu,
        &id("preset"),
        (None, shown, &format!("Preset: {shown}")),
        &listed_refs,
        picked,
    );
    if let Some(preset) = preset.changed.and_then(|k| family.get(k).copied()) {
        out.push(Action::Switch { part: n, preset });
    }
    // The player's own presets: save, rename, delete, in the More menu.
    let mut edit = None;
    let prev = icon_button(ui, id("prev"), Icon::Left, "Previous preset", false);
    let next = icon_button(ui, id("next"), Icon::Right, "Next preset", false);
    for (r, by) in [(&prev, -1), (&next, 1)] {
        if r.changed {
            out.push(Action::Step { part: n, by });
        }
    }
    // Single-library mode hides the More menu, so offer saving here; a
    // multi-part rack keeps the menu and its header layout.
    let save = app
        .single
        .then(|| button(ui, id("save-preset"), "Save…", false));
    let save_name = named.as_deref().unwrap_or(&p.name).to_owned();
    // Kontakt's channels across its ports: Omni, then A1..A16 to D16.
    let channels = midi_channels();
    let refs: Vec<&str> = channels.iter().map(String::as_str).collect();
    let ch = kit::dropdown(
        ui,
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
    let readout = caption(format!("{:.1}", p.volume))
        .fill(ink())
        .reserve("-00.0");
    let solo_mute = solo_mute(ui, p, n, &id("sm"), out);
    let playing = p.level.first().is_some_and(|l| l.iter().any(|&l| l > 0.));
    let dot = block(MARK * 2., MARK * 2.)
        .pill()
        .fill(if playing {
            Fill::from(part_color(n))
        } else {
            crate::theme::lift(3)
        })
        .shrink(0)
        .tip(if playing { "Playing" } else { "Silent" });
    // Its tip would float over its own open menu.
    let open = menu.as_deref() == Some(id("more").as_str());
    let more = icon_button(
        ui,
        id("more"),
        Icon::More,
        if open { "" } else { "More" },
        false,
    );
    let close = icon_button(ui, id("remove"), Icon::Close, "Remove", false);
    if close.changed {
        out.push(Action::Remove(n));
    }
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
        let drop = kit::dropdown(
            ui,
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
            spacer().w(0.).shrink(0)
        } else {
            fold.el
        },
        name,
        preset.el.w(TEXT * 16.).min_w(CONTROL * 4.).shrink(1),
        prev.el,
        next.el,
    ];
    if let Some(save) = &save {
        items.push(save.el.clone());
    }
    if let Some(bank_el) = bank_selector {
        items.push(bank_el.w(TEXT * 12.).min_w(CONTROL * 3.).shrink(1));
    }
    if let Some((ref armed_widget, _)) = p.cc_learn_armed {
        let learn_btn = latch(
            ui,
            id("cc-learn-cancel"),
            &format!("MIDI Learn ({armed_widget})"),
            "Click to cancel MIDI CC Learn",
            true,
        );
        if learn_btn.changed {
            out.push(Action::CcLearnCancel);
        }
        items.push(learn_btn.el);
    }
    if let Some(tempo_el) = tempo_el {
        items.push(tempo_el);
        items.extend([
            output,
            row![vol.el, readout]
                .gap(TIGHT)
                .align(Align::Center)
                .shrink(0),
        ]);
    } else {
        items.extend([
            ch.el,
            output,
            pan.el,
            row![vol.el, readout]
                .gap(TIGHT)
                .align(Align::Center)
                .shrink(0),
            tune.el,
            solo_mute,
            dot,
            more.el,
            close.el,
        ]);
    }
    if !app.single && kit::toggle(ui, menu, &id("more"), more.changed) {
        let mut more: Vec<&str> = edits.to_vec();
        if !p.cc_bindings.is_empty() {
            more.push("Clear MIDI CCs");
        }
        more.extend(["Duplicate", "Remove"]);
        let m = kit::menu(ui, &id("more"), &more, 1, None);
        match m.changed.and_then(|i| more.get(i)).copied() {
            Some("Clear MIDI CCs") => out.push(Action::CcClearAll(n)),
            Some("Duplicate") => out.push(Action::Duplicate(n)),
            Some("Remove") => out.push(Action::Remove(n)),
            Some(pick) => edit = Some((pick, named.as_deref().unwrap_or(&p.name).to_owned())),
            None => {}
        }
        if m.changed.is_some() {
            *menu = None;
        }
        items.push(m.el);
    }
    if save.as_ref().is_some_and(|s| s.changed) && edit.is_none() {
        edit = Some(("Save preset as…", save_name));
    }
    if let Some((pick, name)) = edit {
        super::preset::picked(app, n, &name, pick, out);
        // A sheet that asks a name opens with it selected, to type over.
        ui.focus("preset-name");
        app.view.select_name = true;
    }
    row(items)
        .gap(TIGHT)
        .align(Align::Center)
        .pad(kit::edges(0., SPACE, 0., 0.))
        .shrink(0)
}

/// An open part's tabs, its articulation, what it needs, its velocity.
fn tabs(ui: &mut Ui, app: &mut App, n: usize, out: &mut Vec<Action>) -> El {
    let menu = &mut app.view.menu;
    let Some(p) = app.parts.get_mut(n) else {
        return spacer();
    };
    // Under the name: past the fold chevron.
    let mut items = vec![block(CONTROL, 0).shrink(0)];
    for (which, label, there) in [
        (PartTab::Interface, "Interface", p.face.is_some()),
        (
            PartTab::Articulations,
            "Articulations",
            !p.articulations.is_empty(),
        ),
        (PartTab::Mapping, "Mapping", true),
        (PartTab::Sound, "Sound", true),
        (PartTab::Info, "Info", true),
        (PartTab::Scripts, "Scripts", true),
        (PartTab::Editor, "Editor", true),
    ] {
        if there {
            let t = tab(ui, format!("part-{n}-tab-{label}"), label, p.tab == which);
            if t.changed {
                p.tab = which;
            }
            items.push(t.el);
        }
    }
    if p.face.is_some() && p.tab == PartTab::Interface {
        let now = p.look.unwrap_or(app.view.face_look);
        let at = Presentation::ALL.iter().position(|l| *l == now);
        let label = at
            .and_then(|a| Presentation::LABELS.get(a))
            .copied()
            .unwrap_or("");
        let pick = kit::dropdown(
            ui,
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
    items.push(
        caption(art.clone())
            .fill(secondary())
            .lines(1)
            .min_w(0)
            .shrink(1)
            .grow(1)
            .pad((SPACE, 0.))
            .tip(art),
    );
    if !p.needs.is_empty() {
        let id = format!("part-{n}-needs");
        let r = icon_button(
            ui,
            id.clone(),
            Icon::Warning,
            "What it needs to play fully",
            false,
        );
        items.push(r.el);
        if kit::toggle(ui, menu, &id, r.changed) {
            let lines: Vec<El> = p
                .needs
                .iter()
                .map(|l| caption(l.clone()).fill(ink()).wrap_text().w(TEXT * 22.))
                .collect();
            items.push(kit::popup(
                ui,
                &id,
                col(lines)
                    .gap(TIGHT)
                    .pad(TIGHT)
                    .scroll()
                    .max_w(TEXT * 24.)
                    .max_h(TEXT * 20.)
                    .id(format!("{id}-list")),
            ));
        }
    }
    let nl = latch(
        ui,
        format!("part-{n}-note-length"),
        "Note Length",
        "Play only for the note length (0 release)",
        p.note_length,
    );
    if nl.changed {
        p.note_length = !p.note_length;
        out.push(Action::NoteLength(n, p.note_length));
    }
    items.push(nl.el);
    const VELOCITY: [u8; 3] = [0, 64, 127];
    let at = VELOCITY.iter().position(|&v| v == p.velocity);
    let labels = ["Auto", "64", "127"];
    let v = kit::dropdown(
        ui,
        menu,
        &format!("part-{n}-velocity"),
        (
            None,
            at.and_then(|a| labels.get(a)).copied().unwrap_or("Auto"),
            "Velocity: as played, or fixed",
        ),
        &["Auto: as played", "64", "127"],
        at,
    );
    if let Some(&vel) = v.changed.and_then(|a| VELOCITY.get(a)) {
        p.velocity = vel;
        out.push(Action::Velocity(n, vel));
    }
    items.push(v.el);
    row(items)
        .gap(TIGHT)
        .align(Align::Center)
        .pad(kit::edges(0., SPACE, 0., 0.))
        .shrink(0)
}

/// Where presets are dropped to be added, and a button that shows the
/// browser to find one (v2's `src/ui/rack.rs` `foot`).
fn foot(ui: &mut Ui, app: &mut App) -> El {
    let dragging = ui.dragging::<Carried>().is_some();
    let over = ui.group_hovered("rack-drop") && dragging;
    if activated(ui, "rack-drop") {
        app.view.browser_hidden = false;
        ui.focus("search");
    }
    let text = if dragging {
        "Drop to add to the rack".to_owned()
    } else {
        format!("Add an instrument · {} loaded", app.parts.len())
    };
    let text_ink = if dragging { ink() } else { secondary() };

    row![
        kit::glyph(Icon::Plus, TEXT, text_ink),
        caption(text).fill(secondary()).lines(1)
    ]
    .gap(SPACE)
    .align(Align::Center)
    .justify(Justify::Center)
    .pad(SPACE)
    .h(FOOT)
    .w(Len::Pct(100.))
    .when(over, |e| e.inset_shadow(0., 0., 0., HAIR, ink()))
    .focusable()
    .a11y(a11y_button("Add to rack"))
    .cursor(Cursor::Pointer)
    .tip("Drop a preset here to add it, or click to search the browser.")
    .id("rack-drop")
    .shrink(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_part_named_as_its_preset_says_it_once() {
        assert!(super::same_name(
            "01 Areia - 16 Violins - Core",
            "01 Areia - 16 Violins - Core"
        ));
        assert!(super::same_name(
            "Clarinet A",
            "Clarinet A (VWinds-AClarinet_V2)"
        ));
        assert!(super::same_name("conflux", "Conflux"));
        assert!(!super::same_name(
            "Strings Decrescendo Vel",
            "V Strings Decrescendo"
        ));
        assert!(!super::same_name("", "Conflux"));
    }
}
