//! The docked mixer: a collapsible, resizable console panel between the work
//! area and the keyboard, holding one elevated channel strip per part (colour
//! bar, name, optional inline patch-mixer chevron, two-triangle pan,
//! integrated stereo dB gradient meter + fader, solo/mute, and output) and,
//! when expanded, the part's format-neutral internal bus/rack strips built
//! with the exact same strip widget.

use kontra_protocol::mixer::{MixerStrip, StripKind};
use morf::prelude::*;

use super::rack::{output, pan, solo_mute};
use super::{Action, App, db};
use crate::kit::{self, Icon, icon_button, latch, rule, section, vrule};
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
    let mut strips: Vec<El> = Vec::with_capacity(app.parts.len());
    for n in 0..app.parts.len() {
        strips.push(channel(ui, app, n, strip_w, meter_w, fader_h, out));
        if let Some(tray) = patch_tray(ui, app, n, strip_w, meter_w, fader_h, out) {
            strips.push(tray);
        }
    }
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
        None,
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
        Role::Raised,
    )
    .id("mix-master")
}

#[allow(clippy::too_many_arguments)]
fn strip_frame(
    color: Color,
    name: &str,
    header_right: Option<El>,
    top_control: El,
    fader: El,
    db_text: String,
    footer: El,
    w: f64,
    surface: Role,
) -> El {
    let title = caption(name.to_owned())
        .text_weight(Weight::SEMIBOLD)
        .lines(1)
        .grow(1)
        .min_w(0)
        .tip(name.to_owned());
    let header = match header_right {
        Some(right) => row![title, right]
            .gap(HAIR * 2.)
            .align(Align::Center)
            .w(Len::Pct(100.))
            .h(TEXT * 1.25)
            .shrink(0),
        None => row![title]
            .align(Align::Center)
            .w(Len::Pct(100.))
            .h(TEXT * 1.25)
            .shrink(0),
    };
    col![
        block(Len::Pct(100.), MARK).fill(Fill::from(color)),
        header,
        top_control,
        fader,
        caption(db_text).text_size(SMALL - HAIR).reserve("-inf dB"),
        footer,
    ]
    .gap(TIGHT * 0.75)
    .align(Align::Center)
    .pad(TIGHT * 0.75)
    .w(w)
    .fill(surface)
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
    let strip_count = p.mixer.len();
    let chevron = (strip_count > 0).then(|| {
        let tip = if p.mixer_expanded {
            format!("Collapse patch mixer ({strip_count} strips)")
        } else {
            format!("Expand patch mixer ({strip_count} strips)")
        };
        let expand_id = id("expand");
        let r = ui.get(&expand_id);
        let changed = r.clicked || r.activated();
        if changed {
            p.mixer_expanded = !p.mixer_expanded;
        }
        let icon = if p.mixer_expanded {
            Icon::Down
        } else {
            Icon::Right
        };
        let fg = if p.mixer_expanded {
            Fill::from(accent())
        } else if r.hovered {
            Fill::from(Role::Ink)
        } else {
            secondary()
        };
        stack![kit::glyph(icon, SMALL, fg).centered()]
            .w(TEXT * 1.1)
            .h(TEXT * 1.25)
            .when(r.hovered || p.mixer_expanded, |e| {
                e.fill(Role::Ink.alpha(if p.mixer_expanded { 0.14 } else { 0.08 }))
            })
            .focusable()
            .a11y(A11y::Button)
            .cursor(Cursor::Hand)
            .tip(tip)
            .named("Expand patch mixer")
            .shrink(0)
            .id(expand_id)
    });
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
    strip_frame(
        part_color(n),
        &name,
        chevron,
        pan.el,
        fader.el,
        db_text,
        footer,
        w,
        Role::Raised,
    )
    .id(id("strip"))
}

/// Inline expanded tray holding the internal `MixerModel` strips for part `n`.
fn patch_tray(
    ui: &mut Ui,
    app: &mut App,
    n: usize,
    w: f64,
    meter_w: f64,
    fader_h: f64,
    out: &mut Vec<Action>,
) -> Option<El> {
    let p = app.parts.get_mut(n)?;
    if !p.mixer_expanded || p.mixer.is_empty() {
        return None;
    }
    let color = part_color(n);
    let level = p.level.clone();
    let mut inner: Vec<El> = Vec::with_capacity(p.mixer.strips.len() + 1);
    inner.push(block(MARK * 0.75, Len::Pct(100.)).fill(Fill::from(color)));
    for (idx, strip) in p.mixer.strips.iter_mut().enumerate() {
        inner.push(bus_channel(
            ui, n, idx, strip, &level, color, w, meter_w, fader_h, out,
        ));
    }
    Some(
        row(inner)
            .gap(TIGHT * 0.5)
            .pad((TIGHT * 0.5, 0.))
            .align(Align::Stretch)
            .fill(Role::Ink.alpha(0.05))
            .stroke(Role::Ink.alpha(0.16))
            .stroke_width(HAIR)
            .shrink(0)
            .id(format!("mix-{n}-patch")),
    )
}

#[allow(clippy::too_many_arguments)]
fn bus_channel(
    ui: &mut Ui,
    part: usize,
    idx: usize,
    strip: &mut MixerStrip,
    level: &[[f64; 2]],
    part_accent: Color,
    w: f64,
    meter_w: f64,
    fader_h: f64,
    out: &mut Vec<Action>,
) -> El {
    let id = |what: &str| format!("mix-{part}-bus-{idx}-{what}");
    let bus_id = strip.bus;
    let editable = bus_id.is_some() && strip.read_only_reason.is_none();

    let mut pan_val = f64::from(strip.pan);
    let pan_resp = pan(ui, id("pan"), &mut pan_val);
    if editable
        && pan_resp.changed
        && let Some(bus) = bus_id
    {
        strip.pan = pan_val as f32;
        out.push(Action::BusPan {
            part,
            bus,
            pan: pan_val,
        });
    }

    // `Part::level` layout: `[part_out, ir_bus_0, ir_bus_1, ...]`.
    let [l, r] = strip
        .meter_bus
        .and_then(|mb| level.get(1 + usize::from(mb)))
        .copied()
        .unwrap_or_default();
    let mut vol_val = f64::from(strip.volume_db);
    let readout = db(vol_val);
    let fader = kit::fader_meter(
        ui,
        id("volume"),
        &strip.name,
        &readout,
        &mut vol_val,
        -60.0..=12.0,
        0.,
        [l as f32, r as f32],
        (meter_w, fader_h),
    );
    if editable
        && fader.changed
        && let Some(bus) = bus_id
    {
        strip.volume_db = vol_val as f32;
        out.push(Action::BusVolume {
            part,
            bus,
            db: vol_val,
        });
    }

    let sm = if let Some(reason) = &strip.read_only_reason {
        row![
            caption("Read-only")
                .text_size(SMALL - HAIR)
                .fill(secondary())
                .tip(reason.clone()),
        ]
        .center()
        .h(CONTROL * 0.8)
        .shrink(0)
    } else {
        let solo = latch(ui, id("solo"), "S", "Solo bus", strip.solo);
        let mute = latch(ui, id("mute"), "M", "Mute bus", strip.mute);
        if editable && let Some(bus) = bus_id {
            if solo.changed {
                strip.solo = !strip.solo;
                out.push(Action::BusSolo {
                    part,
                    bus,
                    solo: strip.solo,
                });
            }
            if mute.changed {
                strip.mute = !strip.mute;
                out.push(Action::BusMute {
                    part,
                    bus,
                    mute: strip.mute,
                });
            }
        }
        row![solo.el, mute.el].gap(HAIR).shrink(0)
    };

    let kind_label = match strip.kind {
        StripKind::Main => "Main",
        StripKind::Bus => "Bus",
        StripKind::Aux => "Aux",
        StripKind::Rack => "Rack",
    };
    let strip_color = match strip.kind {
        StripKind::Aux => accent(),
        StripKind::Main | StripKind::Bus | StripKind::Rack => part_accent,
    };
    let footer = col![
        sm,
        row![
            caption(kind_label)
                .text_size(SMALL - HAIR)
                .fill(secondary())
        ]
        .center()
        .h(CONTROL * 0.9),
    ]
    .gap(TIGHT * 0.75)
    .align(Align::Center)
    .shrink(0);

    strip_frame(
        strip_color,
        &strip.name,
        None,
        pan_resp.el,
        fader.el,
        db(f64::from(strip.volume_db)),
        footer,
        w,
        Role::Surface,
    )
    .id(id("strip"))
}
