//! The docked mixer: a collapsible, resizable console panel between the work
//! area and the keyboard, holding one elevated channel strip per part (colour
//! bar, name, two-triangle pan, integrated stereo dB gradient meter + fader,
//! solo/mute, and output).

use morf::prelude::*;

use super::rack::{output, pan, solo_mute};
use super::{Action, App, db};
use crate::kit::{self, Icon, icon_button, rule, section, vrule};
use crate::theme::{CONTROL, HAIR, MARK, SMALL, SPACE, TEXT, TIGHT, accent, part_color, secondary};

/// Minimum combo fader/meter travel so a dragged dock never clips.
const FADER_MIN: f64 = CONTROL * 2.;
/// Default combo fader/meter travel when docked at rest.
const FADER_DEFAULT: f64 = TEXT * 7.;
/// Overhead above and below the fader (toolbar, rule, strip header/footer, padding).
const CHROME_OVERHEAD: f64 = CONTROL * 6.5;
/// Minimum vertical room kept for the rack/report work area above the dock.
const WORK_MIN: f64 = CONTROL * 7.;

/// The docked mixer's resize edge and panel, when open.
pub(super) fn dock(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> Option<(El, El)> {
    if !app.view.mixer_open {
        return None;
    }
    let (min_h, max_h) = bounds(ui);
    let edge = edge(ui, app, min_h, max_h);
    let target = (app.view.mixer_height > 0.).then(|| app.view.mixer_height.clamp(min_h, max_h));
    let fader_h = match target {
        Some(h) => (h - CHROME_OVERHEAD).max(FADER_MIN),
        None => FADER_DEFAULT.min((max_h - CHROME_OVERHEAD).max(FADER_MIN)),
    };
    let panel = view(ui, app, fader_h, out)
        .w(Len::Pct(100.))
        .when(target.is_some(), |e| e.min_h(target.unwrap_or(min_h)))
        .shrink(0)
        .fill(Role::Surface)
        .clip()
        .id("mixer-dock");
    Some((edge, panel))
}

fn bounds(ui: &Ui) -> (f64, f64) {
    let min_h = CHROME_OVERHEAD + FADER_MIN;
    let col_h = ui
        .scene()
        .and_then(|s| s.surface("work-column"))
        .map(|s| s.frame.size.height)
        .filter(|&h| h > 0.);
    let kb_h = ui
        .scene()
        .and_then(|s| s.surface("keyboard-bar"))
        .map_or(0., |s| s.frame.size.height);
    let max_h = match col_h {
        Some(h) => (h - kb_h - WORK_MIN).max(min_h),
        None => CHROME_OVERHEAD + FADER_DEFAULT,
    };
    (min_h, max_h)
}

/// The top resize edge of the docked mixer: a drag changes its height, a
/// double-click resets it to its content-derived size.
fn edge(ui: &mut Ui, app: &mut App, min_h: f64, max_h: f64) -> El {
    let id = "mixer-edge";
    let r = ui.get(id);
    if r.dragged {
        let now = if app.view.mixer_height > 0. {
            app.view.mixer_height
        } else {
            ui.scene()
                .and_then(|s| s.surface("mixer-dock"))
                .map(|s| s.frame.size.height)
                .filter(|&h| h > 0.)
                .unwrap_or(CHROME_OVERHEAD + FADER_DEFAULT)
        };
        app.view.mixer_height = (now - r.drag_delta.y).clamp(min_h, max_h);
    }
    if r.double_clicked {
        app.view.mixer_height = 0.;
    }
    let lit = r.hovered || r.held;
    col![block(Len::Pct(100.), HAIR).fill(if lit {
        Fill::from(accent())
    } else {
        Role::Ink.alpha(0.18)
    })]
    .justify(Justify::Center)
    .w(Len::Pct(100.))
    .h(TIGHT + HAIR)
    .shrink(0)
    .cursor(Cursor::ResizeV)
    .tip("Drag to resize the mixer, double-click to reset")
    .named("Resize the mixer")
    .id(id)
}

fn view(ui: &mut Ui, app: &mut App, fader_h: f64, out: &mut Vec<Action>) -> El {
    let widths = ["Narrow", "Wide"];
    let width = kit::dropdown(
        ui,
        &mut app.view.menu,
        "mixer-strips",
        (
            None,
            if app.view.mixer_wide {
                "Wide"
            } else {
                "Narrow"
            },
            "Strip width",
        ),
        &widths,
        Some(usize::from(app.view.mixer_wide)),
    );
    if let Some(w) = width.changed {
        app.view.mixer_wide = w == 1;
    }
    let each = !app.parts.is_empty() && app.parts.iter().zip(1..).all(|(p, k)| p.output == k);
    let one = !app.parts.is_empty() && app.parts.iter().all(|p| p.output == 1);
    let layouts = ["One per instrument", "All to st.1"];
    let layout = kit::dropdown(
        ui,
        &mut app.view.menu,
        "mixer-outputs",
        (
            None,
            if each {
                "One per instrument"
            } else if one {
                "All to st.1"
            } else {
                "Custom"
            },
            "Route every part at once",
        ),
        &layouts,
        None,
    );
    if let Some(l) = layout.changed {
        for (n, p) in app.parts.iter_mut().enumerate() {
            p.output = if l == 0 { (n + 1).min(16) as u8 } else { 1 };
            out.push(Action::Output(n, p.output));
        }
    }
    let fold = icon_button(ui, "mixer-close", Icon::Down, "Hide the mixer", false);
    if fold.changed {
        app.view.mixer_open = false;
    }
    let bar = row![
        section("Mixer"),
        vrule().h(CONTROL * 0.55),
        section("Strips"),
        width.el,
        spacer(),
        section("Outputs"),
        layout.el,
        fold.el,
    ]
    .gap(SPACE)
    .align(Align::Center)
    .pad((SPACE, TIGHT * 0.5))
    .fill(Role::Raised)
    .shrink(0);

    let (strip_w, meter_w) = if app.view.mixer_wide {
        (TEXT * 8.5, TEXT * 3.5)
    } else {
        (TEXT * 6., TEXT * 2.5)
    };
    let strips: Vec<El> = (0..app.parts.len())
        .map(|n| channel(ui, app, n, strip_w, meter_w, fader_h, out))
        .collect();
    let left = if strips.is_empty() {
        caption("Load an instrument and its strip shows here.")
            .fill(secondary())
            .pad((SPACE, SPACE * 1.5))
            .grow(1)
            .min_w(0)
    } else {
        row(strips)
            .gap(TIGHT * 0.75)
            .pad((SPACE, TIGHT * 0.75))
            .align(Align::Start)
            .grow(1)
            .min_w(0)
            .scroll()
            .id("mixer-strip-scroll")
    };
    let master = row![master_channel(ui, app, strip_w, meter_w, fader_h, out)]
        .pad((SPACE, TIGHT * 0.75))
        .align(Align::Start)
        .shrink(0);
    let body = row![left, vrule(), master]
        .align(Align::Stretch)
        .w(Len::Pct(100.));
    col![bar, rule(), body]
}

fn master_channel(
    ui: &mut Ui,
    app: &mut App,
    w: f64,
    meter_w: f64,
    fader_h: f64,
    out: &mut Vec<Action>,
) -> El {
    let mut value = app.master;
    let readout = db(value);
    let fader = kit::fader_meter(
        ui,
        "mix-master-volume",
        "Master",
        &readout,
        &mut value,
        kit::WEDGE_FLOOR_DB..=kit::WEDGE_TOP_DB,
        0.,
        [app.level as f32; 2],
        (meter_w, fader_h),
    );
    if fader.changed {
        app.master = value;
        out.push(Action::Master(value));
    }
    let pct = format!("{:.0}%", (kit::wedge_at(app.master) * 200.).round());
    strip_frame(
        accent(),
        "Master",
        col![
            caption("Out").text_size(TEXT * 0.72).fill(secondary()),
            block(TEXT * 3.25, TEXT * 0.85),
        ]
        .align(Align::Center)
        .shrink(0),
        fader.el,
        db(app.master),
        col![
            row![caption(pct).text_size(SMALL - HAIR).fill(secondary())]
                .center()
                .h(CONTROL * 0.8),
            row![caption("Main").text_size(SMALL - HAIR).fill(secondary())]
                .center()
                .h(CONTROL * 0.9),
        ]
        .gap(TIGHT * 0.75)
        .align(Align::Center)
        .shrink(0),
        w,
    )
    .id("mix-master")
}

fn strip_frame(
    color: Color,
    name: &str,
    top_control: El,
    fader: El,
    db_text: String,
    footer: El,
    w: f64,
) -> El {
    col![
        block(Len::Pct(100.), MARK).fill(Fill::from(color)),
        caption(name.to_owned())
            .text_weight(Weight::SEMIBOLD)
            .lines(1)
            .w(Len::Pct(100.))
            .tip(name.to_owned()),
        top_control,
        fader,
        caption(db_text).text_size(SMALL - HAIR).reserve("-inf dB"),
        footer,
    ]
    .gap(TIGHT * 0.75)
    .align(Align::Center)
    .pad(TIGHT * 0.75)
    .w(w)
    .fill(Role::Raised)
    .stroke(Role::Ink.alpha(0.14))
    .stroke_width(HAIR)
    .shrink(0)
}

fn channel(
    ui: &mut Ui,
    app: &mut App,
    n: usize,
    w: f64,
    meter_w: f64,
    fader_h: f64,
    out: &mut Vec<Action>,
) -> El {
    let id = |what: &str| format!("mix-{n}-{what}");
    let output = output(ui, app, n, id("output"), out);
    let Some(p) = app.parts.get_mut(n) else {
        return spacer();
    };
    let mut value = p.pan;
    let pan = pan(ui, id("pan"), &mut value);
    if pan.changed {
        p.pan = value;
        out.push(Action::Pan(n, value));
    }
    let [l, r] = p.level.first().copied().unwrap_or_default();
    let mut value = p.volume;
    let readout = db(value);
    let fader = kit::fader_meter(
        ui,
        id("volume"),
        "Volume",
        &readout,
        &mut value,
        -60.0..=12.0,
        0.,
        [l as f32, r as f32],
        (meter_w, fader_h),
    );
    if fader.changed {
        p.volume = value;
        out.push(Action::Volume(n, value));
    }
    let name = p.name.clone();
    let db_text = db(p.volume);
    let footer = col![solo_mute(ui, p, n, &id("sm"), out), output]
        .gap(TIGHT * 0.75)
        .align(Align::Center)
        .shrink(0);
    strip_frame(part_color(n), &name, pan.el, fader.el, db_text, footer, w)
}
