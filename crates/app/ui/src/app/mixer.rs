//! The docked mixer: a collapsible, resizable console panel between the work
//! area and the keyboard, holding one elevated channel strip per part (colour
//! bar, name, optional inline patch-mixer chevron, two-triangle pan,
//! integrated stereo dB gradient meter + fader, solo/mute, and output) and,
//! when expanded, the part's format-neutral internal bus/rack strips built
//! with the exact same strip widget.

use kontra_protocol::mixer::{
    InsertSlot, MixerRack, MixerStrip, SendTarget, SlotChoice, SlotEdit, StripKind,
};
use morf::prelude::*;

use super::rack::{output, pan, solo_mute};
use super::{Action, App, db};
use crate::kit::{self, Icon, icon_button, latch, rule, section, vrule};
use crate::theme::{
    CONTROL, HAIR, MARK, NOTCH, SMALL, SPACE, TEXT, TIGHT, accent, part_color, secondary,
};

/// Minimum combo fader/meter travel so a dragged dock never clips.
const FADER_MIN: f64 = CONTROL * 2.;
/// Default combo fader/meter travel when docked at rest.
const FADER_DEFAULT: f64 = TEXT * 7.;
/// Overhead above and below the fader (toolbar, rule, strip header/footer, padding).
const CHROME_OVERHEAD: f64 = CONTROL * 6.5;
/// One effect row on a patch strip (an insert slot, a send knob).
const FX_ROW: f64 = CONTROL * 0.8;
/// Between effect rows.
const FX_GAP: f64 = HAIR * 2.;
/// Minimum vertical room kept for the rack/report work area above the dock.
const WORK_MIN: f64 = CONTROL * 7.;

/// The docked mixer's resize edge and panel, when open.
pub(super) fn dock(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> Option<(El, El)> {
    if !app.view.mixer_open {
        return None;
    }
    // Every strip keeps room for the tallest open patch strip's effects, so
    // the faders line up and a dragged dock still fits them.
    let fx_h = fx_height(
        app.parts
            .iter()
            .filter(|p| p.mixer_expanded)
            .flat_map(|p| p.mixer.strips.iter().map(|s| fx_rows(s, &p.mixer.kinds)))
            .max()
            .unwrap_or(0),
    );
    let chrome = CHROME_OVERHEAD + fx_h;
    let (min_h, max_h) = bounds(ui, chrome);
    let edge = edge(ui, app, min_h, max_h);
    let target = (app.view.mixer_height > 0.).then(|| app.view.mixer_height.clamp(min_h, max_h));
    let fader_h = match target {
        Some(h) => (h - chrome).max(FADER_MIN),
        None => FADER_DEFAULT.min((max_h - chrome).max(FADER_MIN)),
    };
    let panel = view(ui, app, (fader_h, fx_h), out)
        .w(Len::Pct(100.))
        .when(target.is_some(), |e| e.min_h(target.unwrap_or(min_h)))
        .shrink(0)
        .fill(Role::Surface)
        .clip()
        .id("mixer-dock");
    Some((edge, panel))
}

fn bounds(ui: &Ui, chrome: f64) -> (f64, f64) {
    let min_h = chrome + FADER_MIN;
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
        None => chrome + FADER_DEFAULT,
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

fn view(ui: &mut Ui, app: &mut App, (fader_h, fx_h): (f64, f64), out: &mut Vec<Action>) -> El {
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
        strips.push(channel(ui, app, n, strip_w, meter_w, (fader_h, fx_h), out));
        if let Some(tray) = patch_tray(ui, app, n, strip_w, meter_w, (fader_h, fx_h), out) {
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
    (fader_h, fx_h): (f64, f64),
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
        ("Master", "mix-master-title".to_owned()),
        None,
        col![
            caption("Out").text_size(TEXT * 0.72).fill(secondary()),
            block(TEXT * 3.25, TEXT * 0.85),
        ]
        .align(Align::Center)
        .shrink(0),
        (None, fx_h),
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
    (name, title_id): (&str, String),
    header_right: Option<El>,
    top_control: El,
    (fx, fx_h): (Option<El>, f64),
    fader: El,
    db_text: String,
    footer: El,
    w: f64,
    surface: Role,
) -> El {
    let title = tipped(
        caption(name.to_owned())
            .text_weight(Weight::SEMIBOLD)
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
        caption(db_text).text_size(SMALL - HAIR).reserve("-inf dB"),
        footer,
    ]);
    col(items)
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
    (fader_h, fx_h): (f64, f64),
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
        (&name, id("title")),
        chevron,
        pan.el,
        (None, fx_h),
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
    (fader_h, fx_h): (f64, f64),
    out: &mut Vec<Action>,
) -> Option<El> {
    let menu = &mut app.view.menu;
    let p = app.parts.get_mut(n)?;
    if !p.mixer_expanded || p.mixer.is_empty() {
        return None;
    }
    let color = part_color(n);
    let level = p.level.clone();
    let mixer = &mut p.mixer;
    let mut inner: Vec<El> = Vec::with_capacity(mixer.strips.len() + 1);
    inner.push(block(MARK * 0.75, Len::Pct(100.)).fill(Fill::from(color)));
    for (idx, strip) in mixer.strips.iter_mut().enumerate() {
        let fx = effects(ui, menu, (n, idx), strip, &mixer.kinds, out);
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
    menu: &mut Option<String>,
    stems: u8,
    part: usize,
    idx: usize,
    strip: &mut MixerStrip,
    fx: (Option<El>, f64),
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
    // A bus on another stem plays on the part's output + n, past the
    // instrument racks. Its output menu moves it while it plays.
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
        let r = ui.get(&out_id);
        if kit::toggle(ui, menu, &out_id, r.clicked || r.activated()) {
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
            kit::interactive(face.pad((TIGHT * 0.5, 0.)))
                .focusable()
                .a11y(A11y::Button)
                .named(format!("Output of {}", strip.name)),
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
        Role::Surface,
    )
    .id(id("strip"))
}

/// Floor of a send knob: at or below it the send is off.
const SEND_FLOOR_DB: f64 = -60.0;

/// A strip's effects above its fader: each occupied insert slot (a click
/// opens bypass, remove and replace), one row to fill an empty slot when the
/// patch names effect types, and a knob per send. `None` when it has none.
fn effects(
    ui: &mut Ui,
    menu: &mut Option<String>,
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
        // A group chain's slot is named by its place in the strip's list.
        let id = match insert.rack {
            None => format!("mix-{part}-bus-{idx}-fx-{}", insert.slot),
            Some(_) => format!("mix-{part}-bus-{idx}-fx-u{n}"),
        };
        let at = insert.rack.or(rack);
        rows.extend(insert_row(ui, menu, &id, (part, at), insert, kinds, out));
    }
    if let (Some(slot), Some(rack)) = (empty, rack) {
        let id = format!("mix-{part}-bus-{idx}-fx-add");
        let picks: Vec<&SlotChoice> = kinds.iter().filter(|k| !k.empty).collect();
        let r = ui.get(&id);
        let face = slot_face(&id, "+ Effect", "Add an effect", false, r.hovered);
        rows.push(face);
        if kit::toggle(ui, menu, &id, r.clicked || r.activated()) {
            let names: Vec<&str> = picks.iter().map(|k| k.name.as_str()).collect();
            let m = kit::menu(ui, &id, &names, 1, None);
            if let Some(k) = m.changed.and_then(|i| picks.get(i)) {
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
fn fx_height(rows: usize) -> f64 {
    let n = rows as f64;
    (n * FX_ROW + (n - 1.).max(0.) * FX_GAP).max(0.)
}

/// One occupied insert slot: its name (dim when bypassed) and, when its rack
/// takes edits, a menu to bypass, remove or replace it.
fn insert_row(
    ui: &mut Ui,
    menu: &mut Option<String>,
    id: &str,
    (part, rack): (usize, Option<MixerRack>),
    insert: &mut InsertSlot,
    kinds: &[SlotChoice],
    out: &mut Vec<Action>,
) -> Vec<El> {
    let r = ui.get(id);
    let state = if insert.bypassed { "bypassed" } else { "on" };
    let tip = match insert.from.as_str() {
        "" => format!("{} ({state})", insert.name),
        from => format!("{} on {from} ({state})", insert.name),
    };
    let mut els = vec![slot_face(
        id,
        &insert.name,
        &tip,
        insert.bypassed,
        r.hovered,
    )];
    let Some(rack) = rack else {
        return els;
    };
    if !kit::toggle(ui, menu, id, r.clicked || r.activated()) {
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
    let slot = insert.slot;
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
        // A neutral kind list has no empty type: `None` empties the slot.
        Some(1) => Some(Action::SlotSwap {
            part,
            rack,
            slot,
            ty: kinds.iter().find(|k| k.empty).map(|k| k.ty),
        }),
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

/// `el` with a hover tip. A tip shows only on an element with an id: the
/// pointer hovers the nearest element that has one, so an id-less tipped
/// label is covered by its strip and never shows. Every tipped label here
/// goes through this.
fn tipped(el: El, id: String, tip: impl Into<String>) -> El {
    el.tip(tip.into()).id(id)
}

/// The face of one insert row.
fn slot_face(id: &str, name: &str, tip: &str, dim: bool, hovered: bool) -> El {
    let ink = if dim {
        secondary()
    } else {
        Fill::from(Role::Ink)
    };
    let mark = if dim {
        secondary()
    } else {
        Fill::from(accent())
    };
    kit::interactive(
        row![
            block(NOTCH, SMALL * 0.8).fill(mark).shrink(0),
            caption(name.to_owned())
                .text_size(SMALL - HAIR)
                .fill(ink)
                .lines(1)
                .min_w(0)
                .grow(1),
        ]
        .gap(TIGHT * 0.5)
        .align(Align::Center)
        .pad((TIGHT * 0.75, 0.))
        .h(FX_ROW)
        .w(Len::Pct(100.))
        .fill(if hovered { Role::Raised } else { Role::Field })
        .focusable()
        .a11y(A11y::Button)
        .named(name.to_owned())
        .tip(tip.to_owned())
        .id(id.to_owned()),
    )
}
