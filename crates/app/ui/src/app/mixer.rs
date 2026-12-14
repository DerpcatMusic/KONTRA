//! The docked mixer: a collapsible, resizable console panel between the work
//! area and the keyboard, holding:
//! - One elevated channel strip per instrument part (with inline expandable
//!   format-neutral patch mixer buses),
//! - Proper rack-level stereo mixer channels (`Ch 1`..`Ch 16`) with pan,
//!   integrated stereo dB meter + fader, solo/mute, `Master`/`Direct` routing,
//!   and up to 8 live insert FX slots each,
//! - The pinned Master channel strip with its own Master insert FX slots, and
//! - A Studio One-inspired floating Small FX UI popup anchored above the clicked
//!   insert slot (with rotary knobs, color-coded header, bypass LED, swap picker,
//!   and live physical readouts) for any insert slot across channels, Master, or
//!   patch buses.

use kontra_protocol::mixer::{
    ChannelRoute, ConsoleChannel, ConsoleTarget, FxParam, InsertSlot, MixerRack, MixerStrip,
    SendTarget, SlotChoice, SlotEdit, StripKind,
};
use morf::prelude::*;

use super::rack::{output, pan, solo_mute};
use super::{Action, App, OpenFx, db};
use crate::kit::{self, Icon, icon_button, latch, rule, section, vrule};
use crate::theme::{
    CONTROL, HAIR, MARK, MICRO, MIXER_FX_KNOB_CELL_W, MIXER_FX_PANEL_W, NOTCH, SMALL, SPACE, TEXT,
    TIGHT, accent, channel_color, fx_category_border, fx_category_color, hairline, ink, part_color,
    raised, secondary, surface, well,
};
use kontra_design::{a11y_button, a11y_role, activated, fade};

/// Minimum combo fader/meter travel so a dragged dock never clips.
const FADER_MIN: f32 = CONTROL * 2.;
/// Default combo fader/meter travel when docked at rest.
const FADER_DEFAULT: f32 = TEXT * 7.;
/// Overhead above and below the fader (toolbar, rule, strip header/footer, padding).
const CHROME_OVERHEAD: f32 = CONTROL * 6.5;
/// One effect row on a strip (an insert slot, a send knob).
const FX_ROW: f32 = CONTROL * 0.8;
/// Between effect rows.
const FX_GAP: f32 = HAIR * 2.;
/// Minimum vertical room kept for the rack/report work area above the dock.
const WORK_MIN: f32 = CONTROL * 7.;
/// Maximum scrollable height for the floating Small FX UI knob grid.
const FX_POPUP_MAX_KNOBS_H: f32 = CONTROL * 8.5;

/// The docked mixer's resize edge and panel, when open.
pub(super) fn dock(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> Option<(El, El)> {
    if !app.view.mixer_open {
        app.view.open_fx = None;
        return None;
    }
    // Every strip keeps room for the tallest open strip's effects (patch buses,
    // console mixer channels, and Master), so every fader in the dock lines up.
    let patch_max = app
        .parts
        .iter()
        .filter(|p| p.mixer_expanded)
        .flat_map(|p| p.mixer.strips.iter().map(|s| fx_rows(s, &p.mixer.kinds)))
        .max()
        .unwrap_or(0);
    let console_max = app
        .console
        .channels
        .iter()
        .filter(|c| c.visible)
        .map(|c| console_fx_rows(c, &app.console.kinds))
        .chain(std::iter::once(console_fx_rows(
            &app.console.master,
            &app.console.kinds,
        )))
        .max()
        .unwrap_or(0);
    let fx_h = fx_height(patch_max.max(console_max));
    let chrome = CHROME_OVERHEAD + fx_h;
    let (min_h, max_h) = bounds(ui, chrome);
    let edge = edge(ui, app, min_h, max_h);
    let target =
        (app.view.mixer_height > 0.).then(|| (app.view.mixer_height as f32).clamp(min_h, max_h));
    let fader_h = match target {
        Some(h) => (h - chrome).max(FADER_MIN),
        None => FADER_DEFAULT.min((max_h - chrome).max(FADER_MIN)),
    };
    let panel = view(ui, app, (fader_h, fx_h), out)
        .w(Len::Pct(100.))
        .when(target.is_some(), |e| e.min_h(target.unwrap_or(min_h)))
        .max_h(max_h)
        .shrink(0)
        .fill(surface())
        .clip()
        .id("mixer-dock");
    Some((edge, panel))
}

fn bounds(ui: &Ui, chrome: f32) -> (f32, f32) {
    let min_h = chrome + FADER_MIN;
    let col_h = ui.rect("work-column").map(|r| r.h).filter(|&h| h > 0.);
    let kb_h = ui.rect("keyboard-bar").map_or(0., |r| r.h);
    let max_h = match col_h {
        Some(h) => (h - kb_h - WORK_MIN).max(min_h),
        None => chrome + FADER_DEFAULT,
    };
    (min_h, max_h)
}

/// The top resize edge of the docked mixer: a drag changes its height, a
/// double-click resets it to its content-derived size.
fn edge(ui: &mut Ui, app: &mut App, min_h: f32, max_h: f32) -> El {
    let id = "mixer-edge";
    let delta = ui.drag_delta_px(id);
    if ui.active(id) && delta.y.abs() > 0.0 {
        let now = if app.view.mixer_height > 0. {
            app.view.mixer_height as f32
        } else {
            ui.rect("mixer-dock")
                .map(|r| r.h)
                .filter(|&h| h > 0.)
                .unwrap_or(CHROME_OVERHEAD + FADER_DEFAULT)
        };
        app.view.mixer_height = f64::from((now - delta.y).clamp(min_h, max_h));
    }
    if ui.double_click(id) {
        app.view.mixer_height = 0.;
    }
    let lit = ui.hovered(id) || ui.active(id);
    col![block(Len::Pct(100.), HAIR).fill(if lit {
        Fill::from(accent())
    } else {
        fade(Role::Ink, 0.18)
    })]
    .justify(Justify::Center)
    .w(Len::Pct(100.))
    .h(TIGHT + HAIR)
    .shrink(0)
    .cursor(Cursor::NsResize)
    .tip("Drag to resize the mixer, double-click to reset")
    .a11y(a11y_role("Resize the mixer", "separator", None))
    .id(id)
}

fn view(ui: &mut Ui, app: &mut App, (fader_h, fx_h): (f32, f32), out: &mut Vec<Action>) -> El {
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

    let can_add_channel = app.console.channels.iter().any(|c| !c.visible);
    let add_ch = can_add_channel.then(|| {
        let r = kit::button(ui, "mixer-add-channel", "+ Channel", false);
        if r.changed {
            if let Some(ch) = app.console.channels.iter_mut().find(|c| !c.visible) {
                ch.visible = true;
            }
            out.push(Action::ConsoleAddChannel);
        }
        r.el.tip("Add a stereo mixer channel with FX inserts")
    });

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
    let mut bar_items = vec![
        section("Mixer"),
        vrule().h(CONTROL * 0.55),
        section("Strips"),
        width.el,
    ];
    if let Some(btn) = add_ch {
        bar_items.push(vrule().h(CONTROL * 0.55));
        bar_items.push(btn);
    }
    bar_items.extend([spacer(), section("Outputs"), layout.el, fold.el]);
    let bar = row(bar_items)
        .gap(SPACE)
        .align(Align::Center)
        .pad((SPACE, TIGHT * 0.5))
        .fill(raised())
        .shrink(0);

    let (strip_w, meter_w) = if app.view.mixer_wide {
        (TEXT * 8.5, TEXT * 3.5)
    } else {
        (TEXT * 6.5, TEXT * 2.5)
    };
    let mut strips: Vec<El> = Vec::with_capacity(app.parts.len() + app.console.channels.len());
    for n in 0..app.parts.len() {
        strips.push(channel(ui, app, n, strip_w, meter_w, (fader_h, fx_h), out));
        if let Some(tray) = patch_tray(ui, app, n, strip_w, meter_w, (fader_h, fx_h), out) {
            strips.push(tray);
        }
    }

    let visible_indices: Vec<usize> = app
        .console
        .channels
        .iter()
        .enumerate()
        .filter(|(_, c)| c.visible)
        .map(|(i, _)| i)
        .collect();
    if !app.parts.is_empty() && !visible_indices.is_empty() {
        strips.push(vrule().h(fader_h + fx_h + CONTROL * 5.65));
    }
    for idx in visible_indices {
        strips.push(console_channel(
            ui,
            app,
            idx,
            strip_w,
            meter_w,
            (fader_h, fx_h),
            out,
        ));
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
            .scroll_x()
            .id("mixer-strip-scroll")
    };

    let strip_h = fader_h + fx_h + CONTROL * 5.65;

    let master = row![master_channel(
        ui,
        app,
        strip_w,
        meter_w,
        (fader_h, fx_h),
        out
    )]
    .pad((SPACE, TIGHT * 0.75))
    .align(Align::Start)
    .shrink(0);

    let body = row![left, vrule().h(strip_h), master]
        .align(Align::Stretch)
        .w(Len::Pct(100.));
    col![bar, rule(), body].align(Align::Stretch)
}

fn master_channel(
    ui: &mut Ui,
    app: &mut App,
    w: f32,
    meter_w: f32,
    (fader_h, fx_h): (f32, f32),
    out: &mut Vec<Action>,
) -> El {
    let master_fx = console_effects(
        ui,
        &mut app.view.menu,
        &mut app.view.open_fx,
        ConsoleTarget::Master,
        "mix-master",
        &mut app.console.master,
        &app.console.kinds,
        out,
    );
    let mut value = app.master;
    let readout = db(value);
    let levels = if app.master_level[0] > 0.0 || app.master_level[1] > 0.0 {
        [app.master_level[0] as f32, app.master_level[1] as f32]
    } else {
        [app.level as f32; 2]
    };
    let fader = kit::fader_meter(
        ui,
        "mix-master-volume",
        "Master",
        &readout,
        &mut value,
        kit::WEDGE_FLOOR_DB..=kit::WEDGE_TOP_DB,
        0.,
        levels,
        (meter_w, fader_h),
    );
    if fader.changed {
        app.master = value;
        out.push(Action::Master(value));
    }
    let pct = format!("{:.0}%", (kit::wedge_at(app.master) * 200.).round());
    strip_frame(
        accent(),
        ("Master", "mix-master-title".to_owned()),
        None,
        // The pan control's room, so every fader sits level.
        col![
            caption("Out").text_size(TEXT * 0.72).fill(secondary()),
            block(TEXT * 3.25, CONTROL * 0.75),
        ]
        .align(Align::Center)
        .shrink(0),
        (master_fx, fx_h),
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
        raised(),
    )
    .id("mix-master")
}

/// One rack-level stereo mixer channel strip (`Ch 1`..`Ch 16`) with pan,
/// insert FX bay, fader + live stereo peak meter, solo/mute, and `Master` / `st.N` route.
fn console_channel(
    ui: &mut Ui,
    app: &mut App,
    idx: usize,
    w: f32,
    meter_w: f32,
    (fader_h, fx_h): (f32, f32),
    out: &mut Vec<Action>,
) -> El {
    let ch_u8 = idx as u8;
    let prefix = format!("mix-ch-{idx}");
    let id = |what: &str| format!("{prefix}-{what}");

    let [l, r] = app.channel_levels.get(idx).copied().unwrap_or_default();
    let Some(ch) = app.console.channels.get_mut(idx) else {
        return spacer();
    };

    let remove_btn = (idx > 0).then(|| {
        let rm_id = id("remove");
        let hovered = ui.hovered(&rm_id);
        let clicked = activated(ui, &rm_id);
        if clicked {
            ch.visible = false;
            if matches!(
                app.view.open_fx,
                Some(OpenFx::Console {
                    target: ConsoleTarget::Channel(c),
                    ..
                }) if c == ch_u8
            ) {
                app.view.open_fx = None;
            }
            out.push(Action::ConsoleRemoveChannel(ch_u8));
        }
        stack![
            caption("\u{d7}")
                .text_size(SMALL)
                .fill(if hovered { ink() } else { secondary() })
                .centered()
        ]
        .w(TEXT)
        .h(TEXT * 1.1)
        .when(hovered, |e| e.fill(fade(Role::Ink, 0.1)))
        .focusable()
        .a11y(a11y_button(format!("Remove {}", ch.name)))
        .cursor(Cursor::Pointer)
        .tip("Remove mixer channel")
        .shrink(0)
        .id(rm_id)
    });

    let mut pan_val = f64::from(ch.pan);
    let pan_resp = pan(ui, id("pan"), &mut pan_val);
    if pan_resp.changed {
        ch.pan = pan_val as f32;
        out.push(Action::ConsolePan {
            channel: ch_u8,
            pan: pan_val,
        });
    }

    let fx = console_effects(
        ui,
        &mut app.view.menu,
        &mut app.view.open_fx,
        ConsoleTarget::Channel(ch_u8),
        &prefix,
        ch,
        &app.console.kinds,
        out,
    );

    let mut vol_val = f64::from(ch.volume_db);
    let readout = db(vol_val);
    let fader = kit::fader_meter(
        ui,
        id("volume"),
        &ch.name,
        &readout,
        &mut vol_val,
        -60.0..=12.0,
        0.,
        [l as f32, r as f32],
        (meter_w, fader_h),
    );
    if fader.changed {
        ch.volume_db = vol_val as f32;
        out.push(Action::ConsoleVolume {
            channel: ch_u8,
            db: vol_val,
        });
    }

    let solo = latch(ui, id("solo"), "S", "Solo channel", ch.solo);
    let mute = latch(ui, id("mute"), "M", "Mute channel", ch.mute);
    if solo.changed {
        ch.solo = !ch.solo;
        out.push(Action::ConsoleSolo {
            channel: ch_u8,
            solo: ch.solo,
        });
    }
    if mute.changed {
        ch.mute = !ch.mute;
        out.push(Action::ConsoleMute {
            channel: ch_u8,
            mute: ch.mute,
        });
    }
    let sm = row![solo.el, mute.el].gap(HAIR).shrink(0);

    let route_id = id("route");
    let route_label = if idx == 0 || ch.route == ChannelRoute::Master {
        "Master".to_owned()
    } else {
        format!("st.{}", idx + 1)
    };
    let route_el = if idx == 0 {
        tipped(
            caption(route_label)
                .text_size(SMALL - HAIR)
                .fill(secondary())
                .lines(1),
            route_id,
            "Channel 1 feeds the Master bus (st.1)",
        )
    } else {
        let hovered = ui.hovered(&route_id);
        if activated(ui, &route_id) {
            ch.route = match ch.route {
                ChannelRoute::Direct => ChannelRoute::Master,
                ChannelRoute::Master => ChannelRoute::Direct,
            };
            out.push(Action::ConsoleRoute {
                channel: ch_u8,
                route: ch.route,
            });
        }
        let tip = match ch.route {
            ChannelRoute::Master => "Routed to Master bus. Click to switch to Direct DAW output.",
            ChannelRoute::Direct => {
                "Direct DAW output (folds to Master in stereo standalone). Click to route to Master."
            }
        };
        row![
            caption(route_label)
                .text_size(SMALL - HAIR)
                .fill(if hovered { ink() } else { secondary() })
                .lines(1)
        ]
        .center()
        .pad((TIGHT * 0.75, 0.))
        .h(CONTROL * 0.8)
        .fill(if hovered { raised() } else { well() })
        .focusable()
        .a11y(a11y_button(format!("Route {}", ch.name)))
        .cursor(Cursor::Pointer)
        .tip(tip)
        .id(route_id)
    };

    let footer = col![
        sm,
        row![route_el].center().w(Len::Pct(100.)).h(CONTROL * 0.9),
    ]
    .gap(TIGHT * 0.75)
    .align(Align::Center)
    .shrink(0);

    let name = ch.name.clone();
    let db_text = db(f64::from(ch.volume_db));
    strip_frame(
        channel_color(idx),
        (&name, id("title")),
        remove_btn,
        pan_resp.el,
        (fx, fx_h),
        fader.el,
        db_text,
        footer,
        w,
        raised(),
    )
    .id(id("strip"))
}

#[allow(clippy::too_many_arguments)]
fn strip_frame(
    color: Color,
    (name, title_id): (&str, String),
    header_right: Option<El>,
    top_control: El,
    (fx, fx_h): (Option<El>, f32),
    fader: El,
    db_text: String,
    footer: El,
    w: f32,
    surface_fill: Fill,
) -> El {
    let title = tipped(
        caption(name.to_owned())
            .fill(ink())
            .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
            .lines(1)
            .grow(1)
            .min_w(0),
        title_id,
        name.to_owned(),
    );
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
    let mut items = vec![
        block(Len::Pct(100.), MARK).fill(Fill::from(color)),
        header,
        top_control,
    ];
    if fx_h > 0. {
        items.push(fx.unwrap_or_else(|| block(Len::Pct(100.), 0.)).h(fx_h));
    }
    items.extend([
        fader,
        caption(db_text)
            .text_size(SMALL - HAIR)
            .fill(ink())
            .reserve("-inf dB"),
        footer,
    ]);
    col(items)
        .gap(TIGHT * 0.75)
        .align(Align::Center)
        .pad(TIGHT * 0.75)
        .w(w)
        .fill(surface_fill)
        .stroke(fade(Role::Ink, 0.14), HAIR)
        .shrink(0)
}

fn channel(
    ui: &mut Ui,
    app: &mut App,
    n: usize,
    w: f32,
    meter_w: f32,
    (fader_h, fx_h): (f32, f32),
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
        let hovered = ui.hovered(&expand_id);
        let changed = activated(ui, &expand_id);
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
        } else if hovered {
            ink()
        } else {
            secondary()
        };
        stack![kit::glyph(icon, SMALL, fg).centered()]
            .w(TEXT * 1.1)
            .h(TEXT * 1.25)
            .when(hovered || p.mixer_expanded, |e| {
                e.fill(fade(Role::Ink, if p.mixer_expanded { 0.14 } else { 0.08 }))
            })
            .focusable()
            .a11y(a11y_button("Expand patch mixer"))
            .cursor(Cursor::Pointer)
            .tip(tip)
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
        (&name, id("title")),
        chevron,
        pan.el,
        (None, fx_h),
        fader.el,
        db_text,
        footer,
        w,
        raised(),
    )
    .id(id("strip"))
}

/// Inline expanded tray holding the internal `MixerModel` strips for part `n`.
fn patch_tray(
    ui: &mut Ui,
    app: &mut App,
    n: usize,
    w: f32,
    meter_w: f32,
    (fader_h, fx_h): (f32, f32),
    out: &mut Vec<Action>,
) -> Option<El> {
    let menu = &mut app.view.menu;
    let open_fx = &mut app.view.open_fx;
    let p = app.parts.get_mut(n)?;
    if !p.mixer_expanded || p.mixer.is_empty() {
        return None;
    }
    let color = part_color(n);
    let level = p.level.clone();
    let mixer = &mut p.mixer;
    let mut inner: Vec<El> = Vec::with_capacity(mixer.strips.len() + 1);
    inner.push(col([]).w(MARK * 0.75).fill(Fill::from(color)).shrink(0));
    for (idx, strip) in mixer.strips.iter_mut().enumerate() {
        let fx = effects(ui, menu, open_fx, (n, idx), strip, &mixer.kinds, out);
        inner.push(bus_channel(
            ui,
            menu,
            mixer.stems,
            n,
            idx,
            strip,
            (fx, fx_h),
            &level,
            color,
            w,
            meter_w,
            fader_h,
            out,
        ));
    }
    Some(
        row(inner)
            .gap(TIGHT * 0.5)
            .pad((TIGHT * 0.5, 0.0))
            .align(Align::Stretch)
            .fill(fade(Role::Ink, 0.05))
            .stroke(fade(Role::Ink, 0.16), HAIR)
            .shrink(0)
            .id(format!("mix-{n}-patch")),
    )
}

#[allow(clippy::too_many_arguments)]
fn bus_channel(
    ui: &mut Ui,
    menu: &mut Option<String>,
    stems: u8,
    part: usize,
    idx: usize,
    strip: &mut MixerStrip,
    fx: (Option<El>, f32),
    level: &[[f64; 2]],
    part_accent: Color,
    w: f32,
    meter_w: f32,
    fader_h: f32,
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
        row![tipped(
            caption("Read-only")
                .text_size(SMALL - HAIR)
                .fill(secondary()),
            id("read-only"),
            reason.clone(),
        ),]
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
    let stem = |n: u8| match n {
        0 => "Main".to_owned(),
        n => format!("+{n}"),
    };
    let where_ = match strip.output {
        0 => "Plays on the part's output".to_owned(),
        n => format!("Plays on the part's output + {n}, past the instrument racks"),
    };
    let out_id = id("output");
    let routable = editable && stems > 1;
    let text = match strip.output {
        0 => kind_label.to_owned(),
        n => format!("{kind_label} \u{b7} {}", stem(n)),
    };
    let face = caption(text)
        .text_size(SMALL - HAIR)
        .fill(secondary())
        .lines(1)
        .min_w(0);
    let mut output_menu = None;
    let kind_label = if routable && let Some(bus) = bus_id {
        if kit::toggle(ui, menu, &out_id, activated(ui, &out_id)) {
            let names: Vec<String> = (0..stems).map(stem).collect();
            let items: Vec<&str> = names.iter().map(String::as_str).collect();
            let m = kit::menu(ui, &out_id, &items, 1, Some(usize::from(strip.output)));
            if let Some(output) = m.changed.and_then(|i| u8::try_from(i).ok()) {
                strip.output = output;
                out.push(Action::BusOutput { part, bus, output });
                *menu = None;
            }
            output_menu = Some(m.el);
        }
        tipped(
            face.pad((TIGHT * 0.5, 0.))
                .focusable()
                .a11y(a11y_button(format!("Output of {}", strip.name)))
                .cursor(Cursor::Pointer),
            out_id,
            format!("{where_}. Click to choose its output."),
        )
    } else {
        tipped(face, out_id, where_)
    };
    let mut rows = vec![
        sm,
        row![kind_label].center().w(Len::Pct(100.)).h(CONTROL * 0.9),
    ];
    rows.extend(output_menu);
    let footer = col(rows).gap(TIGHT * 0.75).align(Align::Center).shrink(0);

    strip_frame(
        strip_color,
        (&strip.name, id("title")),
        None,
        pan_resp.el,
        fx,
        fader.el,
        db(f64::from(strip.volume_db)),
        footer,
        w,
        surface(),
    )
    .id(id("strip"))
}

/// Floor of a send knob: at or below it the send is off.
const SEND_FLOOR_DB: f64 = -60.0;

/// Insert bay for a rack mixer channel or Master channel.
#[allow(clippy::too_many_arguments)]
fn console_effects(
    ui: &mut Ui,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    target: ConsoleTarget,
    prefix: &str,
    ch: &mut ConsoleChannel,
    kinds: &[SlotChoice],
    out: &mut Vec<Action>,
) -> Option<El> {
    let mut rows = Vec::new();
    let empty_slot = ch.inserts.iter().find(|i| i.empty).map(|i| i.slot);

    for insert in ch.inserts.iter_mut().filter(|i| !i.empty) {
        let slot = insert.slot;
        let id = format!("{prefix}-fx-{slot}");
        let byp_id = format!("{id}-byp");
        let ui_id = format!("{id}-ui");
        let this_fx = OpenFx::Console { target, slot };
        let is_open = *open_fx == Some(this_fx);

        if activated(ui, &byp_id) {
            insert.bypassed = !insert.bypassed;
            out.push(Action::ConsoleFxBypass {
                target,
                slot,
                bypassed: insert.bypassed,
            });
        }
        if activated(ui, &ui_id) {
            *open_fx = if is_open { None } else { Some(this_fx) };
        }

        let state = if insert.bypassed {
            "bypassed"
        } else {
            "active"
        };
        let tip = format!("{} ({state}) — click to open knobs", insert.name);
        rows.push(insert_pill(
            ui,
            &id,
            &byp_id,
            &ui_id,
            &insert.name,
            &tip,
            insert.bypassed,
            is_open,
            true,
        ));

        if kit::toggle(ui, menu, &id, activated(ui, &id)) {
            let toggle = if insert.bypassed { "Turn on" } else { "Bypass" };
            let replace: Vec<&SlotChoice> = kinds
                .iter()
                .filter(|k| !k.empty && k.name != insert.name)
                .collect();
            let labels: Vec<String> = [toggle.to_owned(), "Remove".to_owned()]
                .into_iter()
                .chain(replace.iter().map(|k| format!("Replace: {}", k.name)))
                .collect();
            let items: Vec<&str> = labels.iter().map(String::as_str).collect();
            let m = kit::menu(ui, &id, &items, 1, None);
            let picked = match m.changed {
                Some(0) => {
                    insert.bypassed = !insert.bypassed;
                    Some(Action::ConsoleFxBypass {
                        target,
                        slot,
                        bypassed: insert.bypassed,
                    })
                }
                Some(1) => {
                    if is_open {
                        *open_fx = None;
                    }
                    Some(Action::ConsoleFxSwap {
                        target,
                        slot,
                        ty: None,
                    })
                }
                Some(i) => replace.get(i - 2).map(|k| Action::ConsoleFxSwap {
                    target,
                    slot,
                    ty: Some(k.ty),
                }),
                None => None,
            };
            if let Some(action) = picked {
                out.push(action);
                *menu = None;
            }
            rows.push(m.el);
        }
    }

    if let Some(slot) = empty_slot
        && kinds.iter().any(|k| !k.empty)
    {
        let id = format!("{prefix}-fx-add");
        let picks: Vec<&SlotChoice> = kinds.iter().filter(|k| !k.empty).collect();
        let hovered = ui.hovered(&id);
        rows.push(add_slot_face(
            &id,
            "+ FX",
            "Insert an audio effect",
            hovered,
        ));
        if kit::toggle(ui, menu, &id, activated(ui, &id)) {
            let names: Vec<&str> = picks.iter().map(|k| k.name.as_str()).collect();
            let m = kit::menu(ui, &id, &names, 1, None);
            if let Some(k) = m.changed.and_then(|i| picks.get(i)) {
                *open_fx = Some(OpenFx::Console { target, slot });
                out.push(Action::ConsoleFxSwap {
                    target,
                    slot,
                    ty: Some(k.ty),
                });
                *menu = None;
            }
            rows.push(m.el);
        }
    }

    (!rows.is_empty()).then(|| col(rows).gap(FX_GAP).w(Len::Pct(100.)).shrink(0))
}

fn console_fx_rows(ch: &ConsoleChannel, kinds: &[SlotChoice]) -> usize {
    let occupied = ch.inserts.iter().filter(|i| !i.empty).count();
    let has_add = ch.inserts.iter().any(|i| i.empty) && kinds.iter().any(|k| !k.empty);
    occupied + usize::from(has_add)
}

/// A patch strip's effects above its fader: each occupied insert slot (left
/// LED toggles bypass, name opens the Small FX UI with knobs, right chevron
/// opens bypass/remove/replace), one row to fill an empty slot, and a knob per send.
#[allow(clippy::too_many_arguments)]
fn effects(
    ui: &mut Ui,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    (part, idx): (usize, usize),
    strip: &mut MixerStrip,
    kinds: &[SlotChoice],
    out: &mut Vec<Action>,
) -> Option<El> {
    let rack = strip.rack;
    let mut rows = Vec::new();
    let empty = can_add(strip, kinds)
        .then(|| {
            strip
                .inserts
                .iter()
                .find(|i| i.empty && i.rack.is_none())
                .map(|i| i.slot)
        })
        .flatten();
    for (n, insert) in strip
        .inserts
        .iter_mut()
        .enumerate()
        .filter(|(_, i)| !i.empty)
    {
        let id = match insert.rack {
            None => format!("mix-{part}-bus-{idx}-fx-{}", insert.slot),
            Some(_) => format!("mix-{part}-bus-{idx}-fx-u{n}"),
        };
        let at = insert.rack.or(rack);
        rows.extend(insert_row(
            ui,
            menu,
            open_fx,
            &id,
            (part, at),
            insert,
            kinds,
            out,
        ));
    }
    if let (Some(slot), Some(rack)) = (empty, rack) {
        let id = format!("mix-{part}-bus-{idx}-fx-add");
        let picks: Vec<&SlotChoice> = kinds.iter().filter(|k| !k.empty).collect();
        let hovered = ui.hovered(&id);
        let face = add_slot_face(&id, "+ Effect", "Add an effect", hovered);
        rows.push(face);
        if kit::toggle(ui, menu, &id, activated(ui, &id)) {
            let names: Vec<&str> = picks.iter().map(|k| k.name.as_str()).collect();
            let m = kit::menu(ui, &id, &names, 1, None);
            if let Some(k) = m.changed.and_then(|i| picks.get(i)) {
                *open_fx = Some(OpenFx::Patch { part, rack, slot });
                out.push(Action::SlotSwap {
                    part,
                    rack,
                    slot,
                    ty: Some(k.ty),
                });
                *menu = None;
            }
            rows.push(m.el);
        }
    }
    let (bus, sends_rack) = (strip.bus, rack);
    for (n, send) in strip.sends.iter_mut().enumerate() {
        let id = format!("mix-{part}-bus-{idx}-send-{n}");
        let mut value = f64::from(send.level_db);
        let readout = if value <= SEND_FLOOR_DB {
            "Off".to_owned()
        } else {
            db(value)
        };
        let knob = kit::knob(
            ui,
            id,
            (&send.name, &readout),
            &mut value,
            SEND_FLOOR_DB..=12.0,
            SEND_FLOOR_DB,
        );
        let level = if value <= SEND_FLOOR_DB {
            0.0
        } else {
            10f64.powf(value / 20.) as f32
        };
        let action = match send.target {
            SendTarget::BusSend { send: n, .. } => bus.map(|bus| Action::BusSend {
                part,
                bus,
                send: n,
                level,
            }),
            SendTarget::InstrumentSend {
                insert_slot,
                send_slot,
            } => sends_rack.map(|rack| Action::SlotEdit {
                part,
                rack,
                slot: insert_slot,
                edit: SlotEdit::Send {
                    send: send_slot,
                    level,
                },
            }),
        };
        if knob.changed
            && let Some(action) = action
        {
            send.level_db = value as f32;
            out.push(action);
        }
        rows.push(
            row![
                tipped(
                    caption(send.name.clone())
                        .text_size(SMALL - HAIR)
                        .fill(secondary())
                        .lines(1)
                        .min_w(0)
                        .grow(1),
                    format!("mix-{part}-bus-{idx}-send-{n}-name"),
                    format!("Send to {}", send.name),
                ),
                knob.el,
            ]
            .gap(TIGHT * 0.5)
            .align(Align::Center)
            .w(Len::Pct(100.))
            .h(FX_ROW)
            .shrink(0),
        );
    }
    (!rows.is_empty()).then(|| col(rows).gap(FX_GAP).w(Len::Pct(100.)).shrink(0))
}

/// Whether a strip shows a row to fill one of its empty slots.
fn can_add(strip: &MixerStrip, kinds: &[SlotChoice]) -> bool {
    strip.rack.is_some()
        && strip.inserts.iter().any(|i| i.empty && i.rack.is_none())
        && kinds.iter().any(|k| !k.empty)
}

/// The effect rows [`effects`] draws for `strip`.
fn fx_rows(strip: &MixerStrip, kinds: &[SlotChoice]) -> usize {
    strip.inserts.iter().filter(|i| !i.empty).count()
        + usize::from(can_add(strip, kinds))
        + strip.sends.len()
}

/// Height of `rows` effect rows.
fn fx_height(rows: usize) -> f32 {
    let n = rows as f32;
    (n * FX_ROW + (n - 1.).max(0.) * FX_GAP).max(0.)
}

/// One occupied patch-bus insert slot: 1-click power LED, click name to open
/// Small FX UI with knobs, and `▾` menu button (`id`) for Bypass/Remove/Replace.
#[allow(clippy::too_many_arguments)]
fn insert_row(
    ui: &mut Ui,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    id: &str,
    (part, rack): (usize, Option<MixerRack>),
    insert: &mut InsertSlot,
    kinds: &[SlotChoice],
    out: &mut Vec<Action>,
) -> Vec<El> {
    let byp_id = format!("{id}-byp");
    let ui_id = format!("{id}-ui");
    let slot = insert.slot;
    let this_fx = rack.map(|r| OpenFx::Patch {
        part,
        rack: r,
        slot,
    });
    let is_open = this_fx.is_some() && *open_fx == this_fx;

    if let Some(rack) = rack {
        if activated(ui, &byp_id) {
            insert.bypassed = !insert.bypassed;
            out.push(Action::SlotEdit {
                part,
                rack,
                slot,
                edit: SlotEdit::Bypass(insert.bypassed),
            });
        }
        if activated(ui, &ui_id) {
            *open_fx = if is_open { None } else { this_fx };
        }
    }

    let state = if insert.bypassed { "bypassed" } else { "on" };
    let tip = match insert.from.as_str() {
        "" => format!("{} ({state}) — click to open knobs", insert.name),
        from => format!("{} on {from} ({state}) — click to open knobs", insert.name),
    };
    let mut els = vec![insert_pill(
        ui,
        id,
        &byp_id,
        &ui_id,
        &insert.name,
        &tip,
        insert.bypassed,
        is_open,
        rack.is_some(),
    )];
    let Some(rack) = rack else {
        return els;
    };
    if !kit::toggle(ui, menu, id, activated(ui, id)) {
        return els;
    }
    let toggle = if insert.bypassed { "Turn on" } else { "Bypass" };
    let replace: Vec<&SlotChoice> = kinds
        .iter()
        .filter(|k| !k.empty && k.name != insert.name)
        .collect();
    let labels: Vec<String> = [toggle.to_owned(), "Remove".to_owned()]
        .into_iter()
        .chain(replace.iter().map(|k| format!("Replace: {}", k.name)))
        .collect();
    let items: Vec<&str> = labels.iter().map(String::as_str).collect();
    let m = kit::menu(ui, id, &items, 1, None);
    let picked = match m.changed {
        Some(0) => {
            insert.bypassed = !insert.bypassed;
            Some(Action::SlotEdit {
                part,
                rack,
                slot,
                edit: SlotEdit::Bypass(insert.bypassed),
            })
        }
        Some(1) => {
            if is_open {
                *open_fx = None;
            }
            Some(Action::SlotSwap {
                part,
                rack,
                slot,
                ty: kinds.iter().find(|k| k.empty).map(|k| k.ty),
            })
        }
        Some(i) => replace.get(i - 2).map(|k| Action::SlotSwap {
            part,
            rack,
            slot,
            ty: Some(k.ty),
        }),
        None => None,
    };
    if let Some(action) = picked {
        out.push(action);
        *menu = None;
    }
    els.push(m.el);
    els
}

/// Studio One-style floating Small FX UI popup anchored above the clicked
/// insert slot: color-coded category bar, power LED bypass, FX name + channel
/// subtitle, hoisted swap dropdown, remove button, close button, and a compact
/// wrapping grid of rotary knobs with live physical readouts.
///
/// Rendered at the root overlay layer (`app.rs`) so it floats freely above the
/// mixer and rack without shifting or squishing any mixer strip.
pub(super) fn fx_popup(
    ui: &mut Ui,
    app: &mut App,
    just_opened: bool,
    had_menu: bool,
    out: &mut Vec<Action>,
) -> Option<(El, Option<El>)> {
    if !app.view.mixer_open {
        app.view.open_fx = None;
        if app.view.menu.as_deref() == Some("fx-micro-swap") {
            app.view.menu = None;
        }
        return None;
    }
    let active = app.view.open_fx?;
    enum SlotKind {
        Console(ConsoleTarget, u8),
        Patch(usize, MixerRack, u8),
    }

    let (anchor_id, subtitle, slot_kind, kinds, fx_name, bypassed, params_len): (
        String,
        String,
        SlotKind,
        Vec<SlotChoice>,
        String,
        bool,
        usize,
    ) = match active {
        OpenFx::Console { target, slot } => {
            let (ch, anchor) = match target {
                ConsoleTarget::Channel(c) => {
                    let ch = app.console.channels.get(usize::from(c))?;
                    if !ch.visible {
                        app.view.open_fx = None;
                        if app.view.menu.as_deref() == Some("fx-micro-swap") {
                            app.view.menu = None;
                        }
                        return None;
                    }
                    (ch, format!("mix-ch-{c}-fx-{slot}-ui"))
                }
                ConsoleTarget::Master => (&app.console.master, format!("mix-master-fx-{slot}-ui")),
            };
            let ins = ch.inserts.iter().find(|i| !i.empty && i.slot == slot)?;
            let sub = format!("{} \u{b7} Slot {}", ch.name, usize::from(slot) + 1);
            (
                anchor,
                sub,
                SlotKind::Console(target, slot),
                app.console.kinds.clone(),
                ins.name.clone(),
                ins.bypassed,
                ins.params.len(),
            )
        }
        OpenFx::Patch { part, rack, slot } => {
            let p = app.parts.get(part)?;
            if !p.mixer_expanded {
                app.view.open_fx = None;
                if app.view.menu.as_deref() == Some("fx-micro-swap") {
                    app.view.menu = None;
                }
                return None;
            }
            let (idx, strip) = p.mixer.strips.iter().enumerate().find(|(_, s)| {
                s.inserts
                    .iter()
                    .any(|i| !i.empty && i.slot == slot && i.rack.or(s.rack) == Some(rack))
            })?;
            let (n, ins) =
                strip.inserts.iter().enumerate().find(|(_, i)| {
                    !i.empty && i.slot == slot && i.rack.or(strip.rack) == Some(rack)
                })?;
            let anchor = match ins.rack {
                None => format!("mix-{part}-bus-{idx}-fx-{slot}-ui"),
                Some(_) => format!("mix-{part}-bus-{idx}-fx-u{n}-ui"),
            };
            let sub = format!("{} \u{b7} {}", p.name, strip.name);
            (
                anchor,
                sub,
                SlotKind::Patch(part, rack, slot),
                p.mixer.kinds.clone(),
                ins.name.clone(),
                ins.bypassed,
                ins.params.len(),
            )
        }
    };

    // Dismiss on clicking outside the popup/anchor/swap menu, or on Escape
    // when no dropdown menu was already open (so first Escape closes only the
    // swap menu and a second Escape closes the FX popup).
    let anchor_byp_id = anchor_id
        .strip_suffix("-ui")
        .map(|base| format!("{base}-byp"))
        .unwrap_or_default();
    let esc = !had_menu && ui.keys().iter().any(|k| k.key == Key::Escape);
    let outside = ui.clicked_outside(&[
        "fx-micro-panel",
        &anchor_id,
        &anchor_byp_id,
        "fx-micro-swap",
        "fx-micro-swap-popup",
        "fx-micro-swap/list",
    ]);
    if !just_opened && app.view.menu.as_deref() != Some("fx-micro-swap") && (outside || esc) {
        app.view.open_fx = None;
        return None;
    }

    let cat_color = fx_category_color(&fx_name);

    // Header: power LED + FX name/subtitle + close button
    let byp_id = "fx-micro-bypass";
    let byp_hovered = ui.hovered(byp_id);
    if activated(ui, byp_id) {
        let next = !bypassed;
        match slot_kind {
            SlotKind::Console(target, slot) => {
                if let Some(ins) = console_slot_mut(app, target, slot) {
                    ins.bypassed = next;
                }
                out.push(Action::ConsoleFxBypass {
                    target,
                    slot,
                    bypassed: next,
                });
            }
            SlotKind::Patch(part, rack, slot) => {
                if let Some(ins) = patch_slot_mut(app, part, rack, slot) {
                    ins.bypassed = next;
                }
                out.push(Action::SlotEdit {
                    part,
                    rack,
                    slot,
                    edit: SlotEdit::Bypass(next),
                });
            }
        }
    }
    let power_dot = stack![
        block(SPACE, SPACE)
            .radius(SPACE)
            .fill(if bypassed {
                secondary()
            } else {
                Fill::from(cat_color)
            })
            .centered()
    ]
    .w(CONTROL * 0.75)
    .h(CONTROL * 0.75)
    .when(byp_hovered, |e| e.fill(fade(Role::Ink, 0.1)))
    .focusable()
    .a11y(a11y_button(if bypassed {
        "Enable effect"
    } else {
        "Bypass effect"
    }))
    .cursor(Cursor::Pointer)
    .tip(if bypassed {
        "Bypassed — click to enable"
    } else {
        "Active — click to bypass"
    })
    .shrink(0)
    .id(byp_id);

    let close_id = "fx-micro-close";
    let close_hovered = ui.hovered(close_id);
    if activated(ui, close_id) {
        app.view.open_fx = None;
        if app.view.menu.as_deref() == Some("fx-micro-swap") {
            app.view.menu = None;
        }
        return None;
    }
    let close_btn = stack![
        caption("\u{d7}")
            .text_size(TEXT)
            .fill(if close_hovered { ink() } else { secondary() })
            .centered()
    ]
    .w(CONTROL * 0.75)
    .h(CONTROL * 0.75)
    .when(close_hovered, |e| e.fill(fade(Role::Ink, 0.1)))
    .focusable()
    .a11y(a11y_button("Close FX panel"))
    .cursor(Cursor::Pointer)
    .tip("Close FX knobs")
    .shrink(0)
    .id(close_id);

    let title_col = col![
        caption(fx_name.clone())
            .text_size(TEXT)
            .fill(if bypassed { secondary() } else { ink() })
            .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
            .lines(1)
            .min_w(0),
        caption(subtitle)
            .text_size(MICRO)
            .fill(secondary())
            .lines(1)
            .min_w(0),
    ]
    .gap(HAIR)
    .grow(1)
    .min_w(0);

    let header = row![power_dot, title_col, close_btn]
        .gap(TIGHT)
        .align(Align::Center)
        .w(Len::Pct(100.))
        .shrink(0);

    // Sub-header: swap effect picker (floating popup hoisted above card) + remove button
    let picks: Vec<&SlotChoice> = kinds.iter().filter(|k| !k.empty).collect();
    let pick_names: Vec<&str> = picks.iter().map(|k| k.name.as_str()).collect();
    let current_idx = picks.iter().position(|k| k.name == fx_name);
    let (swap_el, swap_pop, swap_changed) = kontra_design::dropdown_floating(
        ui,
        &mut app.view.menu,
        "fx-micro-swap",
        (None, fx_name.as_str(), "Swap effect module"),
        &pick_names,
        current_idx,
    );
    if let Some(choice) = swap_changed
        && let Some(k) = picks.get(choice)
    {
        match slot_kind {
            SlotKind::Console(target, slot) => out.push(Action::ConsoleFxSwap {
                target,
                slot,
                ty: Some(k.ty),
            }),
            SlotKind::Patch(part, rack, slot) => out.push(Action::SlotSwap {
                part,
                rack,
                slot,
                ty: Some(k.ty),
            }),
        }
    }
    let rm_btn = kit::button(ui, "fx-micro-remove", "Remove", false);
    if rm_btn.changed {
        app.view.open_fx = None;
        if app.view.menu.as_deref() == Some("fx-micro-swap") {
            app.view.menu = None;
        }
        match slot_kind {
            SlotKind::Console(target, slot) => out.push(Action::ConsoleFxSwap {
                target,
                slot,
                ty: None,
            }),
            SlotKind::Patch(part, rack, slot) => out.push(Action::SlotSwap {
                part,
                rack,
                slot,
                ty: kinds.iter().find(|k| k.empty).map(|k| k.ty),
            }),
        }
        return None;
    }
    let tools = row![swap_el.grow(1).min_w(0), rm_btn.el]
        .gap(TIGHT)
        .align(Align::Center)
        .w(Len::Pct(100.))
        .shrink(0);

    // Compact Studio One rotary knob grid
    let knob_accent = if bypassed {
        kontra_design::palette(kontra_design::LookSet::Kontra).muted
    } else {
        cat_color
    };
    let mut knob_cells = Vec::with_capacity(params_len);
    let mut edits: Vec<(u16, f32)> = Vec::new();
    let params_snapshot: Vec<FxParam> = match slot_kind {
        SlotKind::Console(target, slot) => console_slot_mut(app, target, slot)
            .map(|s| s.params.clone())
            .unwrap_or_default(),
        SlotKind::Patch(part, rack, slot) => patch_slot_mut(app, part, rack, slot)
            .map(|s| s.params.clone())
            .unwrap_or_default(),
    };
    for p in &params_snapshot {
        let mut val = f64::from(p.norm);
        let knob_id = format!("fx-micro-p-{}", p.id);
        let r = kit::fx_knob(
            ui,
            knob_id,
            (&p.name, &p.display),
            &mut val,
            0.0..=1.0,
            f64::from(p.default_norm),
            knob_accent,
        );
        if r.changed {
            edits.push((p.id, val as f32));
        }
        knob_cells.push(
            col![
                caption(p.name.clone())
                    .text_size(MICRO)
                    .fill(secondary())
                    .lines(1),
                r.el,
                caption(p.display.clone())
                    .text_size(MICRO)
                    .fill(if bypassed { secondary() } else { ink() })
                    .lines(1),
            ]
            .gap(NOTCH)
            .align(Align::Center)
            .w(MIXER_FX_KNOB_CELL_W)
            .pad((NOTCH, NOTCH))
            .shrink(0),
        );
    }

    for (param, norm) in edits {
        match slot_kind {
            SlotKind::Console(target, slot) => {
                if let Some(ins) = console_slot_mut(app, target, slot)
                    && let Some(p) = ins.params.iter_mut().find(|p| p.id == param)
                {
                    p.norm = norm;
                }
                out.push(Action::ConsoleFxParam {
                    target,
                    slot,
                    param,
                    norm,
                });
            }
            SlotKind::Patch(part, rack, slot) => {
                if let Some(ins) = patch_slot_mut(app, part, rack, slot)
                    && let Some(p) = ins.params.iter_mut().find(|p| p.id == param)
                {
                    p.norm = norm;
                }
                out.push(Action::SlotEdit {
                    part,
                    rack,
                    slot,
                    edit: SlotEdit::Param { param, norm },
                });
            }
        }
    }

    let body = if knob_cells.is_empty() {
        caption("No editable knobs on this module.")
            .text_size(SMALL)
            .fill(secondary())
            .pad(SPACE)
    } else {
        row(knob_cells)
            .gap(TIGHT * 0.5)
            .wrap()
            .pad(TIGHT)
            .w(Len::Pct(100.))
            .max_h(FX_POPUP_MAX_KNOBS_H)
            .scroll_y()
            .id("fx-micro-knobs-scroll")
    };

    let card = col![
        block(Len::Pct(100.), MARK).fill(Fill::from(cat_color)),
        header,
        tools,
        rule(),
        body.fill(well()).stroke(hairline(), HAIR),
    ]
    .gap(TIGHT)
    .pad(TIGHT)
    .w(MIXER_FX_PANEL_W)
    .radius(NOTCH)
    .fill(raised())
    .stroke(fx_category_border(&fx_name), HAIR)
    .pin(Pin::to(&anchor_id).above().align_center().gap(TIGHT))
    .overlay()
    .id("fx-micro-panel");

    Some((card, swap_pop))
}

fn console_slot_mut(app: &mut App, target: ConsoleTarget, slot: u8) -> Option<&mut InsertSlot> {
    let ch = match target {
        ConsoleTarget::Channel(c) => app.console.channels.get_mut(usize::from(c))?,
        ConsoleTarget::Master => &mut app.console.master,
    };
    ch.inserts.iter_mut().find(|i| !i.empty && i.slot == slot)
}

fn patch_slot_mut(
    app: &mut App,
    part: usize,
    rack: MixerRack,
    slot: u8,
) -> Option<&mut InsertSlot> {
    let p = app.parts.get_mut(part)?;
    for strip in &mut p.mixer.strips {
        let own = strip.rack;
        if let Some(ins) = strip
            .inserts
            .iter_mut()
            .find(|i| !i.empty && i.slot == slot && i.rack.or(own) == Some(rack))
        {
            return Some(ins);
        }
    }
    None
}

/// `el` with a hover tip.
fn tipped(el: El, id: String, tip: impl Into<String>) -> El {
    el.tip(tip.into()).id(id)
}

/// Studio One-style 3-part insert pill:
/// `[ Power LED ({byp_id}) | FX Name ({ui_id}) | ▾ Menu ({menu_id}) ]`.
#[allow(clippy::too_many_arguments)]
fn insert_pill(
    ui: &Ui,
    menu_id: &str,
    byp_id: &str,
    ui_id: &str,
    name: &str,
    tip: &str,
    bypassed: bool,
    open: bool,
    editable: bool,
) -> El {
    let cat = fx_category_color(name);
    let byp_hovered = ui.hovered(byp_id);
    let ui_hovered = ui.hovered(ui_id);
    let menu_hovered = ui.hovered(menu_id);

    let fg = if bypassed { secondary() } else { ink() };
    let led_fill = if bypassed {
        secondary()
    } else {
        Fill::from(cat)
    };

    let led = stack![
        block(NOTCH * 2.5, NOTCH * 2.5)
            .radius(NOTCH * 2.5)
            .fill(led_fill)
            .centered()
    ]
    .w(TIGHT * 2.5)
    .h(FX_ROW)
    .when(editable && byp_hovered, |e| e.fill(fade(Role::Ink, 0.14)))
    .when(editable, |e| {
        e.focusable()
            .a11y(a11y_button(format!("Bypass {name}")))
            .cursor(Cursor::Pointer)
            .tip(if bypassed {
                "Click to enable"
            } else {
                "Click to bypass"
            })
    })
    .shrink(0)
    .id(byp_id.to_owned());

    let label = row![
        caption(name.to_owned())
            .text_size(SMALL - HAIR)
            .fill(fg)
            .lines(1)
            .min_w(0)
            .grow(1)
    ]
    .align(Align::Center)
    .h(FX_ROW)
    .grow(1)
    .min_w(0)
    .when(editable, |e| {
        e.focusable()
            .a11y(a11y_button(format!("Edit {name} knobs")))
            .cursor(Cursor::Pointer)
    })
    .tip(tip.to_owned())
    .id(ui_id.to_owned());

    let chevron = stack![
        kit::glyph(
            Icon::Down,
            MICRO,
            if menu_hovered { ink() } else { secondary() }
        )
        .centered()
    ]
    .w(TEXT)
    .h(FX_ROW)
    .when(editable && menu_hovered, |e| e.fill(fade(Role::Ink, 0.14)))
    .when(editable, |e| {
        e.focusable()
            .a11y(a11y_button(format!("{name} menu")))
            .cursor(Cursor::Pointer)
            .tip(format!("{name}: Bypass, Remove, or Replace"))
    })
    .shrink(0)
    .id(menu_id.to_owned());

    let bg = if open || ui_hovered { raised() } else { well() };
    row![led, label, chevron]
        .gap(HAIR * 2.)
        .align(Align::Center)
        .pad((NOTCH, 0.))
        .h(FX_ROW)
        .w(Len::Pct(100.))
        .fill(bg)
        .when(open, |e| e.stroke(Fill::from(cat), HAIR))
        .shrink(0)
}

/// The face of the `+ FX` / `+ Effect` add-insert row.
fn add_slot_face(id: &str, name: &str, tip: &str, hovered: bool) -> El {
    let fg = if hovered { ink() } else { secondary() };
    row![
        block(NOTCH, SMALL * 0.8)
            .fill(if hovered {
                Fill::from(accent())
            } else {
                secondary()
            })
            .shrink(0),
        caption(name.to_owned())
            .text_size(SMALL - HAIR)
            .fill(fg)
            .lines(1)
            .min_w(0)
            .grow(1),
    ]
    .gap(TIGHT * 0.5)
    .align(Align::Center)
    .pad((TIGHT * 0.75, 0.))
    .h(FX_ROW)
    .w(Len::Pct(100.))
    .fill(if hovered { raised() } else { well() })
    .focusable()
    .a11y(a11y_button(name.to_owned()))
    .cursor(Cursor::Pointer)
    .tip(tip.to_owned())
    .id(id.to_owned())
}
