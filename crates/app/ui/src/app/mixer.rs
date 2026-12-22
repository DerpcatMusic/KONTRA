//! The docked mixer console: ultra-thin, sharp-square (`RADIUS_NONE`),
//! tokenized channel strips with stepped parent/child hierarchy, low-chroma
//! patch tinting, vertical bottom-to-top name rails, compact 4-slot FX bays
//! with `+N` overflow popovers, live hover/drag dB badges, inline Mono/Stereo
//! toggles, unified `-60..=+12 dB` meters (including Master), right-click
//! context menus, and a flat square anchored Small FX UI popup.

use kontra_design::{
    a11y_button, a11y_role, activated, edges, fade, mixer_floor, patch_aux_bg, patch_child_bg,
    patch_ctrl_bg, patch_edge, patch_parent_bg, patch_slot_active_bg, patch_slot_bg, place_at,
};
use kontra_protocol::mixer::{
    ChannelMode, ChannelRoute, ConsoleChannel, ConsoleTarget, FxParam, InsertSlot, MixerRack,
    MixerStrip, SendTarget, SlotChoice, SlotEdit, StripKind,
};
use morf::prelude::*;

use super::rack::{outputs, solo_mute};
use super::{Action, App, OpenFx, db};
use crate::kit::{self, Icon, icon_button, latch, rule, section, vrule};
use crate::theme::{
    CONTROL, HAIR, MARK, MICRO, MIXER_CHILD_STEP, MIXER_CHILD_W, MIXER_CHROME_BASE,
    MIXER_CONSOLE_W, MIXER_CONTENT_DEFAULT_H, MIXER_DB_SCALE_W, MIXER_DB_TICK_H,
    MIXER_EMPTY_FX_PAD_X, MIXER_EMPTY_FX_PAD_Y, MIXER_FX_CHEV_W, MIXER_FX_GAP,
    MIXER_FX_KNOB_CELL_W, MIXER_FX_MAX_ROWS, MIXER_FX_PANEL_W, MIXER_FX_POPUP_MAX_KNOBS_H,
    MIXER_FX_SLOT_H, MIXER_HEADER_H, MIXER_LED_BOX_W, MIXER_LED_SIZE, MIXER_LIVE_DB_PAD_X,
    MIXER_LIVE_DB_PAD_Y, MIXER_MASTER_W, MIXER_METER_MIN_H, MIXER_METER_W_CHILD,
    MIXER_METER_W_STRIP, MIXER_MODE_BTN_W, MIXER_OVERFLOW_BTN_W, MIXER_OVERFLOW_POPUP_W,
    MIXER_PAN_H, MIXER_PARENT_W, MIXER_ROUTE_H, MIXER_SEND_LABEL_W, MIXER_SM_H,
    MIXER_TOOLBAR_RULE_H, MIXER_VLABEL_W, MIXER_WIDE_EXTRA, MIXER_WORK_MIN, NOTCH, RADIUS_NONE,
    SMALL, SPACE, TEXT, TIGHT, accent, hairline, ink, lift, raised, secondary, surface, well,
};

/// Unified mixer meter range across every strip including Master.
const METER_FLOOR_DB: f64 = -60.0;
const METER_CEIL_DB: f64 = 12.0;
/// Floor of a send level bar: at or below it the send is off.
const SEND_FLOOR_DB: f64 = -60.0;

/// Per-frame visual geometry derived once from dock bounds and open strips.
/// Each strip divides `content_h` between its own FX bay and its meter so
/// fewer-FX strips grow taller meters with zero blank slabs.
#[derive(Clone, Copy)]
struct Layout {
    content_h: f32,
    parent_w: f32,
    child_w: f32,
    console_w: f32,
    master_w: f32,
    strip_meter_w: f32,
    child_meter_w: f32,
}

impl Layout {
    fn new(wide: bool, content_h: f32) -> Self {
        let extra = if wide { MIXER_WIDE_EXTRA } else { 0.0 };
        Self {
            content_h,
            parent_w: MIXER_PARENT_W + extra,
            child_w: MIXER_CHILD_W + extra,
            console_w: MIXER_CONSOLE_W + extra,
            master_w: MIXER_MASTER_W + extra,
            strip_meter_w: MIXER_METER_W_STRIP + extra,
            child_meter_w: MIXER_METER_W_CHILD + extra,
        }
    }

    fn fx_and_fader(self, rows: usize) -> (f32, f32) {
        let fx_h = fx_height(rows.clamp(1, MIXER_FX_MAX_ROWS));
        let fader_h = (self.content_h - fx_h).max(MIXER_METER_MIN_H);
        (fx_h, fader_h)
    }

    fn full_strip_h(self) -> f32 {
        NOTCH * 2.0
            + MIXER_HEADER_H
            + self.content_h
            + MIXER_PAN_H
            + MIXER_SM_H
            + MIXER_ROUTE_H
            + NOTCH * 5.0
    }
}

/// Palette selector so patch strips sit in subtle low-chroma tinted planes
/// while console and Master strips remain neutral graphite.
#[derive(Clone, Copy)]
enum StripStyle {
    Neutral,
    PatchParent(usize),
    PatchChild(usize, bool),
}

impl StripStyle {
    const fn neutral() -> Self {
        Self::Neutral
    }

    const fn patch_parent(part: usize) -> Self {
        Self::PatchParent(part)
    }

    const fn patch_child(part: usize, is_aux: bool) -> Self {
        Self::PatchChild(part, is_aux)
    }

    fn bg(self) -> Fill {
        match self {
            Self::Neutral => raised(),
            Self::PatchParent(p) => patch_parent_bg(p),
            Self::PatchChild(p, true) => patch_aux_bg(p),
            Self::PatchChild(p, false) => patch_child_bg(p),
        }
    }

    fn slot_bg(self) -> Fill {
        match self {
            Self::Neutral => well(),
            Self::PatchParent(p) | Self::PatchChild(p, _) => patch_slot_bg(p),
        }
    }

    fn slot_active(self) -> Fill {
        match self {
            Self::Neutral => lift(2),
            Self::PatchParent(p) | Self::PatchChild(p, _) => patch_slot_active_bg(p),
        }
    }

    fn ctrl_bg(self) -> Fill {
        match self {
            Self::Neutral => well(),
            Self::PatchParent(p) | Self::PatchChild(p, _) => patch_ctrl_bg(p),
        }
    }

    fn edge(self) -> Fill {
        match self {
            Self::Neutral => hairline(),
            Self::PatchParent(p) | Self::PatchChild(p, _) => patch_edge(p),
        }
    }
}

/// The docked mixer's resize edge, panel, and hoisted overlays (context menus,
/// `+N` overflow popovers, FX menus, and active drag dB readout badge).
pub(super) fn dock(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> Option<(El, El, Vec<El>)> {
    if !app.view.mixer_open {
        app.view.open_fx = None;
        return None;
    }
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
    let visible_fx_rows = patch_max.max(console_max).clamp(1, MIXER_FX_MAX_ROWS);
    let max_fx_h = fx_height(visible_fx_rows);
    let chrome = MIXER_CHROME_BASE + max_fx_h;
    let (min_h, max_h) = bounds(ui, chrome);
    let edge = edge(ui, app, min_h, max_h);
    let default_h = (MIXER_CHROME_BASE + MIXER_CONTENT_DEFAULT_H).clamp(min_h, max_h);
    let target =
        (app.view.mixer_height > 0.).then(|| (app.view.mixer_height as f32).clamp(min_h, max_h));
    let content_h =
        (target.unwrap_or(default_h) - MIXER_CHROME_BASE).max(max_fx_h + MIXER_METER_MIN_H);
    let lay = Layout::new(app.view.mixer_wide, content_h);
    let mut overlays = Vec::new();
    let panel = view(ui, app, lay, &mut overlays, out)
        .w(Len::Pct(100.))
        .when(target.is_some(), |e| e.min_h(target.unwrap_or(min_h)))
        .max_h(max_h)
        .shrink(0)
        .fill(mixer_floor())
        .clip()
        .id("mixer-dock");
    Some((edge, panel, overlays))
}

fn bounds(ui: &Ui, chrome: f32) -> (f32, f32) {
    let min_h = chrome + MIXER_METER_MIN_H;
    let col_h = ui.rect("work-column").map(|r| r.h).filter(|&h| h > 0.);
    let kb_h = ui.rect("keyboard-bar").map_or(0., |r| r.h);
    let max_h = match col_h {
        Some(h) => (h - kb_h - MIXER_WORK_MIN).max(min_h),
        None => (MIXER_CHROME_BASE + MIXER_CONTENT_DEFAULT_H).max(min_h),
    };
    (min_h, max_h)
}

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
                .unwrap_or(MIXER_CHROME_BASE + MIXER_CONTENT_DEFAULT_H)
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

fn view(
    ui: &mut Ui,
    app: &mut App,
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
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
    let layouts = [
        "One per instrument",
        "All to st.1",
        "Auto-assign sub-channels",
    ];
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
            "Route parts and sub-channels",
        ),
        &layouts,
        None,
    );
    if let Some(l) = layout.changed {
        match l {
            0 | 1 => {
                for (n, p) in app.parts.iter_mut().enumerate() {
                    p.output = if l == 0 { (n + 1).min(16) as u8 } else { 1 };
                    out.push(Action::Output(n, p.output));
                }
            }
            2 => {
                for (n, p) in app.parts.iter().enumerate() {
                    if p.mixer.stems > 1 {
                        out.push(Action::BusAutoAssign {
                            part: n,
                            skip_aux: true,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    let fold = icon_button(ui, "mixer-close", Icon::Down, "Hide the mixer", false);
    if fold.changed {
        app.view.mixer_open = false;
    }

    let mut bar_items = vec![
        section("Mixer"),
        vrule().h(MIXER_TOOLBAR_RULE_H),
        section("Strips"),
        width.el,
    ];
    if let Some(btn) = add_ch {
        bar_items.push(vrule().h(MIXER_TOOLBAR_RULE_H));
        bar_items.push(btn);
    }
    bar_items.extend([spacer(), section("Outputs"), layout.el, fold.el]);
    let bar = row(bar_items)
        .gap(SPACE)
        .align(Align::Center)
        .pad(edges(0.0, SPACE, 0.0, SPACE))
        .h(CONTROL)
        .fill(surface())
        .shrink(0);

    let mut strips: Vec<El> = Vec::with_capacity(app.parts.len() * 2 + app.console.channels.len());
    for n in 0..app.parts.len() {
        if n > 0 {
            strips.push(block(SPACE, HAIR).shrink(0));
        }
        strips.push(channel(ui, app, n, lay, overlays, out));
        if let Some(tray) = patch_tray(ui, app, n, lay, overlays, out) {
            strips.push(block(HAIR, HAIR).shrink(0));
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
        strips.push(block(SPACE, HAIR).shrink(0));
        strips.push(vrule().h(lay.full_strip_h()));
        strips.push(block(SPACE, HAIR).shrink(0));
    }
    for (pos, idx) in visible_indices.into_iter().enumerate() {
        if pos > 0 {
            strips.push(block(HAIR, HAIR).shrink(0));
        }
        strips.push(console_channel(ui, app, idx, lay, overlays, out));
    }

    let left = if strips.is_empty() {
        caption("Load an instrument and its strip shows here.")
            .fill(secondary())
            .pad(edges(
                MIXER_EMPTY_FX_PAD_Y,
                MIXER_EMPTY_FX_PAD_X,
                MIXER_EMPTY_FX_PAD_Y,
                MIXER_EMPTY_FX_PAD_X,
            ))
            .grow(1)
            .min_w(0)
    } else {
        row(strips)
            .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
            .align(Align::Start)
            .grow(1)
            .min_w(0)
            .scroll_x()
            .id("mixer-strip-scroll")
    };

    let master = row![master_channel(ui, app, lay, overlays, out)]
        .pad(edges(TIGHT, SPACE, TIGHT, SPACE))
        .align(Align::Start)
        .shrink(0);

    let body = row![left, vrule().h(lay.full_strip_h()), master]
        .align(Align::Stretch)
        .w(Len::Pct(100.));
    col![bar, rule(), body].align(Align::Stretch)
}

fn master_channel(
    ui: &mut Ui,
    app: &mut App,
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let style = StripStyle::neutral();
    let (fx_h, fader_h) =
        lay.fx_and_fader(console_fx_rows(&app.console.master, &app.console.kinds));
    let master_fx = console_effects(
        ui,
        &mut app.view.menu,
        &mut app.view.open_fx,
        ConsoleTarget::Master,
        "mix-master",
        &mut app.console.master,
        &app.console.kinds,
        style,
        fx_h,
        overlays,
        out,
    );

    let mut value = app.master;
    let readout = db(value);
    let levels = if app.master_level[0] > 0.0 || app.master_level[1] > 0.0 {
        [app.master_level[0] as f32, app.master_level[1] as f32]
    } else {
        [app.level as f32; 2]
    };
    let vol_id = "mix-master-volume";
    let fader = kit::fader_meter_strip(
        ui,
        vol_id,
        "Master",
        &readout,
        &mut value,
        METER_FLOOR_DB..=METER_CEIL_DB,
        0.0,
        levels,
        false,
        (lay.strip_meter_w, fader_h),
    );
    if fader.changed {
        app.master = value;
        out.push(Action::Master(value));
    }
    if ui.active(vol_id) {
        overlays.push(live_db_badge(vol_id, &db(app.master)));
    }

    let header = row![
        mode_dots(false, secondary()),
        caption("OUT").text_size(MICRO).fill(secondary()).lines(1),
    ]
    .gap(NOTCH)
    .align(Align::Center)
    .justify(Justify::Center)
    .w(Len::Pct(100.))
    .h(MIXER_HEADER_H)
    .shrink(0);

    let pan_spacer = row![
        caption("L  ·  R")
            .text_size(MICRO)
            .fill(secondary())
            .lines(1),
    ]
    .align(Align::Center)
    .justify(Justify::Center)
    .w(Len::Pct(100.))
    .h(MIXER_PAN_H)
    .shrink(0);

    let meter_row = row![
        tipped(
            kit::vertical_label_centered("Master", false)
                .w(MIXER_VLABEL_W)
                .h(fader_h)
                .shrink(0),
            "mix-master-title".to_owned(),
            "Master",
        ),
        db_scale_rail(fader_h),
        fader.el,
    ]
    .gap(HAIR)
    .align(Align::Stretch)
    .justify(Justify::Center)
    .w(Len::Pct(100.))
    .h(fader_h)
    .shrink(0);

    let sm_row = row![
        caption("MAIN")
            .text_size(MICRO)
            .fill(ink())
            .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
            .lines(1),
    ]
    .align(Align::Center)
    .justify(Justify::Center)
    .w(Len::Pct(100.))
    .h(MIXER_SM_H)
    .fill(style.ctrl_bg())
    .shrink(0);

    let route_row = row![caption("1–2").text_size(MICRO).fill(secondary()).lines(1),]
        .align(Align::Center)
        .justify(Justify::Center)
        .w(Len::Pct(100.))
        .h(MIXER_ROUTE_H)
        .fill(style.ctrl_bg())
        .shrink(0);

    let ctx_id = "mix-master-ctx";
    let right_click = secondary_hit(ui, &["mix-master", "mix-master-title", vol_id]);
    if kit::toggle(ui, &mut app.view.menu, ctx_id, right_click) {
        let items = ["Reset Master fader", "Clear Master inserts"];
        let m = kit::menu(ui, ctx_id, &items, 1, None);
        match m.changed {
            Some(0) => {
                app.master = 0.0;
                out.push(Action::Master(0.0));
                app.view.menu = None;
            }
            Some(1) => {
                let slots: Vec<u8> = app
                    .console
                    .master
                    .inserts
                    .iter()
                    .filter(|i| !i.empty)
                    .map(|i| i.slot)
                    .collect();
                for slot in slots {
                    out.push(Action::ConsoleFxSwap {
                        target: ConsoleTarget::Master,
                        slot,
                        ty: None,
                    });
                }
                if matches!(
                    app.view.open_fx,
                    Some(OpenFx::Console {
                        target: ConsoleTarget::Master,
                        ..
                    })
                ) {
                    app.view.open_fx = None;
                }
                app.view.menu = None;
            }
            _ => {}
        }
        overlays.push(m.el.overlay());
    }

    col![header, master_fx, pan_spacer, meter_row, sm_row, route_row]
        .gap(NOTCH)
        .align(Align::Stretch)
        .pad(NOTCH)
        .w(lay.master_w)
        .radius(RADIUS_NONE)
        .fill(style.bg())
        .shrink(0)
        .id("mix-master")
}

/// Calibrated `-60..=+12 dB` tick labels aligned beside Master's meter well.
fn db_scale_rail(fader_h: f32) -> El {
    let span = (METER_CEIL_DB - METER_FLOOR_DB) as f32;
    let inner_h = (fader_h - HAIR * 2.0).max(1.0);
    let ticks = [
        (0.0f32, "0"),
        (-12.0, "-12"),
        (-24.0, "-24"),
        (-48.0, "-48"),
    ];
    let items: Vec<El> = ticks
        .into_iter()
        .map(|(v_db, text)| {
            let norm = ((v_db - METER_FLOOR_DB as f32) / span).clamp(0.0, 1.0);
            let y = (HAIR + inner_h * (1.0 - norm) - MIXER_DB_TICK_H * 0.5)
                .clamp(0.0, (fader_h - MIXER_DB_TICK_H).max(0.0));
            place_at(
                row![
                    caption(text)
                        .text_size(MICRO)
                        .fill(secondary())
                        .lines(1)
                        .shrink(0),
                ]
                .justify(Justify::End)
                .align(Align::Center)
                .w(MIXER_DB_SCALE_W)
                .h(MIXER_DB_TICK_H)
                .pass_through(),
                0.0,
                y,
            )
            .pass_through()
        })
        .collect();
    stack(items)
        .w(MIXER_DB_SCALE_W)
        .h(fader_h)
        .shrink(0)
        .pass_through()
}

fn channel(
    ui: &mut Ui,
    app: &mut App,
    n: usize,
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let id = |what: &str| format!("mix-{n}-{what}");
    let style = StripStyle::patch_parent(n);
    let strip_id = id("strip");
    let title_id = id("title");
    let pan_id = id("pan");
    let vol_id = id("volume");
    let sm_id = id("sm");
    let solo_id = format!("{sm_id}-solo");
    let mute_id = format!("{sm_id}-mute");
    let out_id = id("output");
    let expand_id = id("expand");
    let ctx_id = id("ctx");

    let part_out = app.parts.get(n).map_or(0, |p| p.output);
    let out_label = if part_out == 0 {
        "Auto".to_owned()
    } else {
        format!("st.{part_out}")
    };
    let out_hov = ui.hovered(&out_id);
    if kit::toggle(ui, &mut app.view.menu, &out_id, activated(ui, &out_id)) {
        let labels = outputs(&app.parts);
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let m = kit::menu(ui, &out_id, &refs, 1, Some(usize::from(part_out)));
        if let Some(k) = m.changed.and_then(|k| u8::try_from(k).ok()) {
            out.push(Action::Output(n, k));
            if let Some(p) = app.parts.get_mut(n) {
                p.output = k;
            }
            app.view.menu = None;
        }
        overlays.push(m.el.overlay());
    }
    let out_tip = if part_out == 0 {
        "Output: Automatic. Click to choose its output.".to_owned()
    } else {
        format!("Output: st.{part_out}. Click to choose its output.")
    };
    let output_el = tipped(
        row![
            caption(out_label)
                .text_size(MICRO)
                .fill(if out_hov { ink() } else { secondary() })
                .lines(1),
        ]
        .align(Align::Center)
        .justify(Justify::Center)
        .h(MIXER_ROUTE_H)
        .grow(1)
        .min_w(0)
        .radius(RADIUS_NONE)
        .fill(if out_hov {
            style.slot_active()
        } else {
            style.ctrl_bg()
        })
        .focusable()
        .a11y(a11y_button("Output"))
        .cursor(Cursor::Pointer),
        out_id.clone(),
        out_tip,
    );
    let Some(p) = app.parts.get_mut(n) else {
        return spacer();
    };
    let strip_count = p.mixer.len();
    let has_stems = p.mixer.stems > 1;
    let expanded = p.mixer_expanded;
    let chevron = (strip_count > 0).then(|| {
        let tip = if expanded {
            format!("Collapse patch mixer ({strip_count} strips)")
        } else {
            format!("Expand patch mixer ({strip_count} strips)")
        };
        let hovered = ui.hovered(&expand_id);
        if activated(ui, &expand_id) {
            p.mixer_expanded = !p.mixer_expanded;
        }
        let icon = if expanded { Icon::Down } else { Icon::Right };
        let fg = if expanded || hovered {
            ink()
        } else {
            secondary()
        };
        row![
            kit::glyph(icon, MICRO, fg.clone()),
            caption(strip_count.to_string())
                .text_size(MICRO)
                .fill(fg)
                .lines(1),
        ]
        .gap(HAIR)
        .align(Align::Center)
        .justify(Justify::Center)
        .h(MIXER_HEADER_H)
        .w(Len::Pct(100.))
        .radius(RADIUS_NONE)
        .when(hovered || expanded, |e| e.fill(style.slot_active()))
        .when(!hovered && !expanded, |e| e.fill(style.slot_bg()))
        .focusable()
        .a11y(a11y_button("Expand patch mixer"))
        .cursor(Cursor::Pointer)
        .tip(tip)
        .shrink(0)
        .id(expand_id.clone())
    });
    let header = match chevron {
        Some(ch) => ch,
        None => block(Len::Pct(100.), MIXER_HEADER_H).shrink(0),
    };

    // Parent strips carry no FX bay, so the meter reclaims `content_h` plus
    // the omitted FX gap (`NOTCH`), locking bottom edges pixel-for-pixel.
    let fader_h = (lay.content_h + NOTCH).max(MIXER_METER_MIN_H);

    let mut pan_val = p.pan;
    let pan_w = (lay.parent_w - NOTCH * 2.0).max(MIXER_VLABEL_W);
    let pan_resp = kit::pan_bar(ui, &pan_id, &mut pan_val, (pan_w, MIXER_PAN_H));
    if pan_resp.changed {
        p.pan = pan_val;
        out.push(Action::Pan(n, pan_val));
    }

    let [l, r] = p.level.first().copied().unwrap_or_default();
    let mut vol_val = p.volume;
    let readout = db(vol_val);
    let fader = kit::fader_meter_strip(
        ui,
        &vol_id,
        &p.name,
        &readout,
        &mut vol_val,
        METER_FLOOR_DB..=METER_CEIL_DB,
        0.0,
        [l as f32, r as f32],
        false,
        (lay.strip_meter_w, fader_h),
    );
    if fader.changed {
        p.volume = vol_val;
        out.push(Action::Volume(n, vol_val));
    }
    if ui.active(&vol_id) {
        overlays.push(live_db_badge(&vol_id, &db(p.volume)));
    }

    let name = p.name.clone();
    let meter_row = row![
        tipped(
            kit::vertical_label_centered(&name, false)
                .w(MIXER_VLABEL_W)
                .h(fader_h)
                .shrink(0),
            title_id.clone(),
            name,
        ),
        fader.el,
    ]
    .gap(NOTCH)
    .align(Align::Stretch)
    .w(Len::Pct(100.))
    .h(fader_h)
    .shrink(0);

    let sm_row = solo_mute(ui, p, n, &sm_id, out).h(MIXER_SM_H).shrink(0);
    let route_row = row![output_el]
        .align(Align::Center)
        .w(Len::Pct(100.))
        .h(MIXER_ROUTE_H)
        .shrink(0);

    let right_click = secondary_hit(
        ui,
        &[
            &strip_id, &title_id, &pan_id, &vol_id, &solo_id, &mute_id, &out_id, &expand_id,
        ],
    );
    if kit::toggle(ui, &mut app.view.menu, &ctx_id, right_click) {
        let mut labels: Vec<String> = Vec::new();
        enum CtxOp {
            ToggleExpand,
            AutoAssign { skip_aux: bool },
            ResetOutputs,
            ResetFader,
            ResetPan,
        }
        let mut ops = Vec::new();
        if strip_count > 0 {
            labels.push(
                if expanded {
                    "Collapse sub-channels"
                } else {
                    "Expand sub-channels"
                }
                .to_owned(),
            );
            ops.push(CtxOp::ToggleExpand);
        }
        if has_stems {
            labels.push("Auto-assign sub-channels (skip Aux)".to_owned());
            ops.push(CtxOp::AutoAssign { skip_aux: true });
            labels.push("Auto-assign all sub-channels".to_owned());
            ops.push(CtxOp::AutoAssign { skip_aux: false });
            labels.push("Reset sub-channels to st.1".to_owned());
            ops.push(CtxOp::ResetOutputs);
        }
        labels.push("Reset fader (0.0 dB)".to_owned());
        ops.push(CtxOp::ResetFader);
        labels.push("Reset pan (Center)".to_owned());
        ops.push(CtxOp::ResetPan);
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let m = kit::menu(ui, &ctx_id, &refs, 1, None);
        if let Some(op) = m.changed.and_then(|i| ops.get(i)) {
            match *op {
                CtxOp::ToggleExpand => {
                    if let Some(part) = app.parts.get_mut(n) {
                        part.mixer_expanded = !part.mixer_expanded;
                    }
                }
                CtxOp::AutoAssign { skip_aux } => {
                    out.push(Action::BusAutoAssign { part: n, skip_aux });
                }
                CtxOp::ResetOutputs => out.push(Action::BusResetOutputs { part: n }),
                CtxOp::ResetFader => {
                    if let Some(part) = app.parts.get_mut(n) {
                        part.volume = 0.0;
                    }
                    out.push(Action::Volume(n, 0.0));
                }
                CtxOp::ResetPan => {
                    if let Some(part) = app.parts.get_mut(n) {
                        part.pan = 0.0;
                    }
                    out.push(Action::Pan(n, 0.0));
                }
            }
            app.view.menu = None;
        }
        overlays.push(m.el.overlay());
    }

    col![header, pan_resp.el, meter_row, sm_row, route_row]
        .gap(NOTCH)
        .align(Align::Stretch)
        .pad(NOTCH)
        .w(lay.parent_w)
        .radius(RADIUS_NONE)
        .fill(style.bg())
        .shrink(0)
        .id(strip_id)
}

/// Stepped inline child strips belonging to part `n`. No vertical colored
/// spine, no dashed dividers, no bracket lines, no `"child tracks"` text:
/// physical step-down + darker low-chroma tint communicates hierarchy alone.
fn patch_tray(
    ui: &mut Ui,
    app: &mut App,
    n: usize,
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> Option<El> {
    let menu = &mut app.view.menu;
    let open_fx = &mut app.view.open_fx;
    let p = app.parts.get_mut(n)?;
    if !p.mixer_expanded || p.mixer.is_empty() {
        return None;
    }
    let level = p.level.clone();
    let part_output = p.output.max(1);
    let mixer = &mut p.mixer;
    let mut inner: Vec<El> = Vec::with_capacity(mixer.strips.len() * 2);
    let mut prev_kind: Option<StripKind> = None;
    for (idx, strip) in mixer.strips.iter_mut().enumerate() {
        if idx > 0 {
            let gap = if strip.kind == StripKind::Aux && prev_kind != Some(StripKind::Aux) {
                TIGHT
            } else {
                HAIR
            };
            inner.push(block(gap, HAIR).shrink(0));
        }
        prev_kind = Some(strip.kind);
        let style = StripStyle::patch_child(n, strip.kind == StripKind::Aux);
        inner.push(bus_channel(
            ui,
            menu,
            open_fx,
            (mixer.stems, part_output),
            n,
            idx,
            strip,
            &mixer.kinds,
            style,
            &level,
            lay,
            overlays,
            out,
        ));
    }
    Some(
        row(inner)
            .align(Align::Start)
            .shrink(0)
            .id(format!("mix-{n}-patch")),
    )
}

#[allow(clippy::too_many_arguments)]
fn bus_channel(
    ui: &mut Ui,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    (stems, part_output): (u8, u8),
    part: usize,
    idx: usize,
    strip: &mut MixerStrip,
    kinds: &[SlotChoice],
    style: StripStyle,
    level: &[[f64; 2]],
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let prefix = format!("mix-{part}-bus-{idx}");
    let id = |what: &str| format!("{prefix}-{what}");
    let strip_id = id("strip");
    let title_id = id("title");
    let pan_id = id("pan");
    let vol_id = id("volume");
    let solo_id = id("solo");
    let mute_id = id("mute");
    let ro_id = id("read-only");
    let out_id = id("output");
    let mode_id = id("mode");
    let ctx_id = id("ctx");

    let bus_id = strip.bus;
    let editable = bus_id.is_some() && strip.read_only_reason.is_none();
    let is_mono = strip.mode == ChannelMode::Mono;

    let (fx_h, fader_h) = lay.fx_and_fader(fx_rows(strip, kinds));
    let fx_bay = patch_effects(
        ui,
        menu,
        open_fx,
        (part, idx),
        &prefix,
        strip,
        kinds,
        style,
        fx_h,
        overlays,
        out,
    );

    let mut pan_val = f64::from(strip.pan);
    let pan_w = (lay.child_w - NOTCH * 2.0).max(MIXER_VLABEL_W);
    let pan_resp = kit::pan_bar(ui, &pan_id, &mut pan_val, (pan_w, MIXER_PAN_H));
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

    let [l, r] = strip
        .meter_bus
        .and_then(|mb| level.get(1 + usize::from(mb)))
        .copied()
        .unwrap_or_default();
    let mut vol_val = f64::from(strip.volume_db);
    let readout = db(vol_val);
    let fader = kit::fader_meter_strip(
        ui,
        &vol_id,
        &strip.name,
        &readout,
        &mut vol_val,
        METER_FLOOR_DB..=METER_CEIL_DB,
        0.0,
        [l as f32, r as f32],
        is_mono,
        (lay.child_meter_w, fader_h),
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
    if ui.active(&vol_id) {
        overlays.push(live_db_badge(&vol_id, &db(f64::from(strip.volume_db))));
    }

    let meter_row = row![
        tipped(
            kit::vertical_label_centered(&strip.name, !editable)
                .w(MIXER_VLABEL_W)
                .h(fader_h)
                .shrink(0),
            title_id.clone(),
            strip.name.clone(),
        ),
        fader.el,
    ]
    .gap(NOTCH)
    .align(Align::Stretch)
    .w(Len::Pct(100.))
    .h(fader_h)
    .shrink(0);

    let sm_row = if let Some(reason) = &strip.read_only_reason {
        row![tipped(
            caption("R/O").text_size(MICRO).fill(secondary()).lines(1),
            ro_id.clone(),
            reason.clone(),
        )]
        .align(Align::Center)
        .justify(Justify::Center)
        .w(Len::Pct(100.))
        .h(MIXER_SM_H)
        .fill(style.ctrl_bg())
        .shrink(0)
    } else {
        let solo = latch(ui, &solo_id, "S", "Solo bus", strip.solo);
        let mute = latch(ui, &mute_id, "M", "Mute bus", strip.mute);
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
        row![
            solo.el.grow(1).min_w(0).h(MIXER_SM_H),
            mute.el.grow(1).min_w(0).h(MIXER_SM_H),
        ]
        .gap(HAIR)
        .w(Len::Pct(100.))
        .h(MIXER_SM_H)
        .shrink(0)
    };

    let resolved_ch = part_output.saturating_add(strip.output);
    let where_ = match strip.output {
        0 => format!("Plays on st.{resolved_ch} (the part's output)"),
        n => format!(
            "Plays on st.{resolved_ch} (the part's output + {n}, past the instrument racks)"
        ),
    };
    let route_label = if strip.kind == StripKind::Aux && strip.output == 0 {
        "Aux".to_owned()
    } else {
        format!("st.{resolved_ch}")
    };
    let routable = editable && stems > 1;
    let reachable_stems = stems.min(16u8.saturating_sub(part_output).saturating_add(1));
    let route_hovered = ui.hovered(&out_id);
    let route_face = row![
        caption(route_label)
            .text_size(MICRO)
            .fill(if routable && route_hovered {
                ink()
            } else {
                secondary()
            })
            .lines(1),
    ]
    .align(Align::Center)
    .justify(Justify::Center)
    .h(MIXER_ROUTE_H)
    .grow(1)
    .min_w(0)
    .radius(RADIUS_NONE)
    .fill(if routable && route_hovered {
        style.slot_active()
    } else {
        style.ctrl_bg()
    });
    let route_btn = if routable
        && reachable_stems > 1
        && let Some(bus) = bus_id
    {
        if kit::toggle(ui, menu, &out_id, activated(ui, &out_id)) {
            let names: Vec<String> = (0..reachable_stems)
                .map(|s| {
                    let ch = part_output.saturating_add(s);
                    if s == 0 {
                        format!("st.{ch} (Main)")
                    } else {
                        format!("st.{ch} (+{s})")
                    }
                })
                .collect();
            let items: Vec<&str> = names.iter().map(String::as_str).collect();
            let m = kit::menu(ui, &out_id, &items, 1, Some(usize::from(strip.output)));
            if let Some(output) = m.changed.and_then(|i| u8::try_from(i).ok()) {
                strip.output = output;
                out.push(Action::BusOutput { part, bus, output });
                *menu = None;
            }
            overlays.push(m.el.overlay());
        }
        tipped(
            route_face
                .focusable()
                .a11y(a11y_button(format!("Output of {}", strip.name)))
                .cursor(Cursor::Pointer),
            out_id.clone(),
            format!("{where_}. Click to choose its output."),
        )
    } else {
        tipped(route_face, out_id.clone(), where_)
    };

    let mode_btn = if editable && let Some(bus) = bus_id {
        let m_hov = ui.hovered(&mode_id);
        if activated(ui, &mode_id) {
            strip.mode = if is_mono {
                ChannelMode::Stereo
            } else {
                ChannelMode::Mono
            };
            out.push(Action::BusMode {
                part,
                bus,
                mono: strip.mode == ChannelMode::Mono,
            });
        }
        stack![
            mode_dots(
                strip.mode == ChannelMode::Mono,
                if m_hov { ink() } else { secondary() }
            )
            .centered()
        ]
        .w(MIXER_MODE_BTN_W)
        .h(MIXER_ROUTE_H)
        .fill(if m_hov {
            style.slot_active()
        } else {
            style.ctrl_bg()
        })
        .focusable()
        .a11y(a11y_button(if is_mono {
            "Switch bus to stereo"
        } else {
            "Switch bus to mono"
        }))
        .cursor(Cursor::Pointer)
        .tip(if is_mono {
            "Mono (0.5·(L+R) pre-rack). Click for Stereo."
        } else {
            "Stereo. Click for Mono."
        })
        .shrink(0)
        .id(mode_id.clone())
    } else {
        stack![mode_dots(is_mono, secondary()).centered()]
            .w(MIXER_MODE_BTN_W)
            .h(MIXER_ROUTE_H)
            .fill(style.ctrl_bg())
            .shrink(0)
            .id(mode_id.clone())
    };

    let route_row = row![mode_btn, route_btn]
        .gap(HAIR)
        .w(Len::Pct(100.))
        .h(MIXER_ROUTE_H)
        .shrink(0);

    let right_click = secondary_hit(
        ui,
        &[
            &strip_id, &title_id, &pan_id, &vol_id, &solo_id, &mute_id, &ro_id, &out_id, &mode_id,
        ],
    );
    if editable && kit::toggle(ui, menu, &ctx_id, right_click) {
        enum CtxOp {
            ToggleMode,
            AutoAssign { skip_aux: bool },
            ResetOutputs,
            ResetFader,
            ResetPan,
            ClearInserts,
        }
        let mut labels = Vec::new();
        let mut ops = Vec::new();
        labels.push(
            if is_mono {
                "Switch to Stereo"
            } else {
                "Switch to Mono"
            }
            .to_owned(),
        );
        ops.push(CtxOp::ToggleMode);
        if stems > 1 {
            labels.push("Auto-assign sub-channels (skip Aux)".to_owned());
            ops.push(CtxOp::AutoAssign { skip_aux: true });
            labels.push("Auto-assign all sub-channels".to_owned());
            ops.push(CtxOp::AutoAssign { skip_aux: false });
            labels.push("Reset sub-channels to st.1".to_owned());
            ops.push(CtxOp::ResetOutputs);
        }
        labels.push("Reset fader (0.0 dB)".to_owned());
        ops.push(CtxOp::ResetFader);
        labels.push("Reset pan (Center)".to_owned());
        ops.push(CtxOp::ResetPan);
        if strip.rack.is_some() && strip.inserts.iter().any(|i| !i.empty && i.rack.is_none()) {
            labels.push("Clear inserts".to_owned());
            ops.push(CtxOp::ClearInserts);
        }
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let m = kit::menu(ui, &ctx_id, &refs, 1, None);
        if let Some(op) = m.changed.and_then(|i| ops.get(i)) {
            match *op {
                CtxOp::ToggleMode => {
                    if let Some(bus) = bus_id {
                        let next = !is_mono;
                        strip.mode = if next {
                            ChannelMode::Mono
                        } else {
                            ChannelMode::Stereo
                        };
                        out.push(Action::BusMode {
                            part,
                            bus,
                            mono: next,
                        });
                    }
                }
                CtxOp::AutoAssign { skip_aux } => {
                    out.push(Action::BusAutoAssign { part, skip_aux });
                }
                CtxOp::ResetOutputs => out.push(Action::BusResetOutputs { part }),
                CtxOp::ResetFader => {
                    if let Some(bus) = bus_id {
                        strip.volume_db = 0.0;
                        out.push(Action::BusVolume { part, bus, db: 0.0 });
                    }
                }
                CtxOp::ResetPan => {
                    if let Some(bus) = bus_id {
                        strip.pan = 0.0;
                        out.push(Action::BusPan {
                            part,
                            bus,
                            pan: 0.0,
                        });
                    }
                }
                CtxOp::ClearInserts => {
                    if let Some(rack) = strip.rack {
                        let empty_ty = kinds.iter().find(|k| k.empty).map(|k| k.ty);
                        let slots: Vec<u8> = strip
                            .inserts
                            .iter()
                            .filter(|i| !i.empty && i.rack.is_none())
                            .map(|i| i.slot)
                            .collect();
                        for slot in slots {
                            out.push(Action::SlotSwap {
                                part,
                                rack,
                                slot,
                                ty: empty_ty,
                            });
                        }
                        if matches!(
                            *open_fx,
                            Some(OpenFx::Patch { part: p, rack: r, .. }) if p == part && r == rack
                        ) {
                            *open_fx = None;
                        }
                    }
                }
            }
            *menu = None;
        }
        overlays.push(m.el.overlay());
    }

    let card = col![fx_bay, pan_resp.el, meter_row, sm_row, route_row]
        .gap(NOTCH)
        .align(Align::Stretch)
        .pad(NOTCH)
        .w(lay.child_w)
        .radius(RADIUS_NONE)
        .fill(style.bg())
        .shrink(0)
        .id(strip_id);

    // Physical step-down: empty space above the filled child box aligns FX,
    // pan, meter, 0 dB unity line, S|M, and route chip identically with parent.
    col![block(lay.child_w, MIXER_CHILD_STEP + NOTCH).shrink(0), card]
        .align(Align::Stretch)
        .shrink(0)
}

fn console_channel(
    ui: &mut Ui,
    app: &mut App,
    idx: usize,
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let ch_u8 = idx as u8;
    let prefix = format!("mix-ch-{idx}");
    let id = |what: &str| format!("{prefix}-{what}");
    let strip_id = id("strip");
    let title_id = id("title");
    let pan_id = id("pan");
    let vol_id = id("volume");
    let solo_id = id("solo");
    let mute_id = id("mute");
    let route_id = id("route");
    let mode_id = id("mode");
    let rm_id = id("remove");
    let ctx_id = id("ctx");

    let style = StripStyle::neutral();
    let [l, r] = app.channel_levels.get(idx).copied().unwrap_or_default();
    let Some(ch) = app.console.channels.get_mut(idx) else {
        return spacer();
    };
    let is_mono = ch.mode == ChannelMode::Mono;

    let remove_btn = (idx > 0).then(|| {
        let hovered = ui.hovered(&rm_id);
        if activated(ui, &rm_id) {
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
        .w(MIXER_HEADER_H)
        .h(MIXER_HEADER_H)
        .when(hovered, |e| e.fill(style.slot_active()))
        .focusable()
        .a11y(a11y_button(format!("Remove {}", ch.name)))
        .cursor(Cursor::Pointer)
        .tip("Remove mixer channel")
        .shrink(0)
        .id(rm_id.clone())
    });

    let header = match remove_btn {
        Some(rm) => row![
            caption(format!("{}", idx + 1))
                .text_size(MICRO)
                .fill(secondary())
                .lines(1),
            spacer(),
            rm,
        ]
        .pad(edges(0.0, 0.0, 0.0, NOTCH))
        .align(Align::Center)
        .w(Len::Pct(100.))
        .h(MIXER_HEADER_H)
        .shrink(0),
        None => row![
            caption(format!("{}", idx + 1))
                .text_size(MICRO)
                .fill(secondary())
                .lines(1),
        ]
        .align(Align::Center)
        .justify(Justify::Center)
        .w(Len::Pct(100.))
        .h(MIXER_HEADER_H)
        .shrink(0),
    };

    let (fx_h, fader_h) = lay.fx_and_fader(console_fx_rows(ch, &app.console.kinds));
    let fx_bay = console_effects(
        ui,
        &mut app.view.menu,
        &mut app.view.open_fx,
        ConsoleTarget::Channel(ch_u8),
        &prefix,
        ch,
        &app.console.kinds,
        style,
        fx_h,
        overlays,
        out,
    );

    let mut pan_val = f64::from(ch.pan);
    let pan_w = (lay.console_w - NOTCH * 2.0).max(MIXER_VLABEL_W);
    let pan_resp = kit::pan_bar(ui, &pan_id, &mut pan_val, (pan_w, MIXER_PAN_H));
    if pan_resp.changed {
        ch.pan = pan_val as f32;
        out.push(Action::ConsolePan {
            channel: ch_u8,
            pan: pan_val,
        });
    }

    let mut vol_val = f64::from(ch.volume_db);
    let readout = db(vol_val);
    let fader = kit::fader_meter_strip(
        ui,
        &vol_id,
        &ch.name,
        &readout,
        &mut vol_val,
        METER_FLOOR_DB..=METER_CEIL_DB,
        0.0,
        [l as f32, r as f32],
        is_mono,
        (lay.strip_meter_w, fader_h),
    );
    if fader.changed {
        ch.volume_db = vol_val as f32;
        out.push(Action::ConsoleVolume {
            channel: ch_u8,
            db: vol_val,
        });
    }
    if ui.active(&vol_id) {
        overlays.push(live_db_badge(&vol_id, &db(f64::from(ch.volume_db))));
    }

    let meter_row = row![
        tipped(
            kit::vertical_label_centered(&ch.name, false)
                .w(MIXER_VLABEL_W)
                .h(fader_h)
                .shrink(0),
            title_id.clone(),
            ch.name.clone(),
        ),
        fader.el,
    ]
    .gap(NOTCH)
    .align(Align::Stretch)
    .w(Len::Pct(100.))
    .h(fader_h)
    .shrink(0);

    let solo = latch(ui, &solo_id, "S", "Solo channel", ch.solo);
    let mute = latch(ui, &mute_id, "M", "Mute channel", ch.mute);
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
    let sm_row = row![
        solo.el.grow(1).min_w(0).h(MIXER_SM_H),
        mute.el.grow(1).min_w(0).h(MIXER_SM_H),
    ]
    .gap(HAIR)
    .w(Len::Pct(100.))
    .h(MIXER_SM_H)
    .shrink(0);

    let mode_hov = ui.hovered(&mode_id);
    if activated(ui, &mode_id) {
        ch.mode = if is_mono {
            ChannelMode::Stereo
        } else {
            ChannelMode::Mono
        };
        out.push(Action::ConsoleMode {
            channel: ch_u8,
            mode: ch.mode,
        });
    }
    let mode_btn = stack![
        mode_dots(
            ch.mode == ChannelMode::Mono,
            if mode_hov { ink() } else { secondary() }
        )
        .centered()
    ]
    .w(MIXER_MODE_BTN_W)
    .h(MIXER_ROUTE_H)
    .fill(if mode_hov {
        style.slot_active()
    } else {
        style.ctrl_bg()
    })
    .focusable()
    .a11y(a11y_button(if is_mono {
        "Switch channel to stereo"
    } else {
        "Switch channel to mono"
    }))
    .cursor(Cursor::Pointer)
    .tip(if is_mono {
        "Mono (0.5·(L+R) pre-FX). Click for Stereo."
    } else {
        "Stereo. Click for Mono."
    })
    .shrink(0)
    .id(mode_id.clone());

    let route_label = if idx == 0 || ch.route == ChannelRoute::Master {
        "Mstr".to_owned()
    } else {
        format!("st.{}", idx + 1)
    };
    let route_el = if idx == 0 {
        tipped(
            row![
                caption(route_label)
                    .text_size(MICRO)
                    .fill(secondary())
                    .lines(1)
            ]
            .align(Align::Center)
            .justify(Justify::Center)
            .h(MIXER_ROUTE_H)
            .grow(1)
            .min_w(0)
            .fill(style.ctrl_bg()),
            route_id.clone(),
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
                "Direct DAW output (bypasses Master fader/meter). Click to route to Master."
            }
        };
        row![
            caption(route_label)
                .text_size(MICRO)
                .fill(if hovered { ink() } else { secondary() })
                .lines(1),
        ]
        .align(Align::Center)
        .justify(Justify::Center)
        .h(MIXER_ROUTE_H)
        .grow(1)
        .min_w(0)
        .fill(if hovered {
            style.slot_active()
        } else {
            style.ctrl_bg()
        })
        .focusable()
        .a11y(a11y_button(format!("Route {}", ch.name)))
        .cursor(Cursor::Pointer)
        .tip(tip)
        .id(route_id.clone())
    };
    let route_row = row![mode_btn, route_el]
        .gap(HAIR)
        .w(Len::Pct(100.))
        .h(MIXER_ROUTE_H)
        .shrink(0);

    let right_click = secondary_hit(
        ui,
        &[
            &strip_id, &title_id, &pan_id, &vol_id, &solo_id, &mute_id, &route_id, &mode_id,
        ],
    );
    if kit::toggle(ui, &mut app.view.menu, &ctx_id, right_click) {
        enum CtxOp {
            ToggleMode,
            ToggleRoute,
            ResetFader,
            ResetPan,
            ClearInserts,
            Remove,
        }
        let mut labels = vec![
            if is_mono {
                "Switch to Stereo"
            } else {
                "Switch to Mono"
            }
            .to_owned(),
        ];
        let mut ops = vec![CtxOp::ToggleMode];
        if idx > 0 {
            labels.push(match ch.route {
                ChannelRoute::Master => format!("Route direct to st.{}", idx + 1),
                ChannelRoute::Direct => "Route to Master".to_owned(),
            });
            ops.push(CtxOp::ToggleRoute);
        }
        labels.push("Reset fader (0.0 dB)".to_owned());
        ops.push(CtxOp::ResetFader);
        labels.push("Reset pan (Center)".to_owned());
        ops.push(CtxOp::ResetPan);
        if ch.inserts.iter().any(|i| !i.empty) {
            labels.push("Clear inserts".to_owned());
            ops.push(CtxOp::ClearInserts);
        }
        if idx > 0 {
            labels.push("Remove channel".to_owned());
            ops.push(CtxOp::Remove);
        }
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let m = kit::menu(ui, &ctx_id, &refs, 1, None);
        if let Some(op) = m.changed.and_then(|i| ops.get(i)) {
            match *op {
                CtxOp::ToggleMode => {
                    let next = if is_mono {
                        ChannelMode::Stereo
                    } else {
                        ChannelMode::Mono
                    };
                    ch.mode = next;
                    out.push(Action::ConsoleMode {
                        channel: ch_u8,
                        mode: next,
                    });
                }
                CtxOp::ToggleRoute => {
                    let next = match ch.route {
                        ChannelRoute::Direct => ChannelRoute::Master,
                        ChannelRoute::Master => ChannelRoute::Direct,
                    };
                    ch.route = next;
                    out.push(Action::ConsoleRoute {
                        channel: ch_u8,
                        route: next,
                    });
                }
                CtxOp::ResetFader => {
                    ch.volume_db = 0.0;
                    out.push(Action::ConsoleVolume {
                        channel: ch_u8,
                        db: 0.0,
                    });
                }
                CtxOp::ResetPan => {
                    ch.pan = 0.0;
                    out.push(Action::ConsolePan {
                        channel: ch_u8,
                        pan: 0.0,
                    });
                }
                CtxOp::ClearInserts => {
                    let slots: Vec<u8> = ch
                        .inserts
                        .iter()
                        .filter(|i| !i.empty)
                        .map(|i| i.slot)
                        .collect();
                    for slot in slots {
                        out.push(Action::ConsoleFxSwap {
                            target: ConsoleTarget::Channel(ch_u8),
                            slot,
                            ty: None,
                        });
                    }
                    if matches!(
                        app.view.open_fx,
                        Some(OpenFx::Console {
                            target: ConsoleTarget::Channel(c),
                            ..
                        }) if c == ch_u8
                    ) {
                        app.view.open_fx = None;
                    }
                }
                CtxOp::Remove => {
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
            }
            app.view.menu = None;
        }
        overlays.push(m.el.overlay());
    }

    col![header, fx_bay, pan_resp.el, meter_row, sm_row, route_row]
        .gap(NOTCH)
        .align(Align::Stretch)
        .pad(NOTCH)
        .w(lay.console_w)
        .radius(RADIUS_NONE)
        .fill(style.bg())
        .shrink(0)
        .id(strip_id)
}

/// Compact square Mono (1 square dot) vs Stereo (2 square dots) indicator.
fn mode_dots(mono: bool, color: Fill) -> El {
    if mono {
        block(MARK, MARK).fill(color).shrink(0)
    } else {
        row![
            block(MARK, MARK).fill(color.clone()).shrink(0),
            block(MARK, MARK).fill(color).shrink(0),
        ]
        .gap(HAIR)
        .align(Align::Center)
        .shrink(0)
    }
}

fn secondary_hit(ui: &Ui, ids: &[&str]) -> bool {
    ids.iter().any(|id| ui.clicked_with(*id, Button::Secondary))
}

/// Crisp square live dB readout badge anchored directly above the active fader.
fn live_db_badge(anchor_id: &str, text: &str) -> El {
    row![
        caption(text.to_owned())
            .text_size(MICRO)
            .fill(ink())
            .axes(&[("wght", kontra_design::WEIGHT_SEMIBOLD)])
            .lines(1),
    ]
    .align(Align::Center)
    .justify(Justify::Center)
    .pad(edges(
        MIXER_LIVE_DB_PAD_Y,
        MIXER_LIVE_DB_PAD_X,
        MIXER_LIVE_DB_PAD_Y,
        MIXER_LIVE_DB_PAD_X,
    ))
    .radius(RADIUS_NONE)
    .fill(lift(3))
    .stroke(hairline(), HAIR)
    .pin(Pin::to(anchor_id).above().align_center().gap(NOTCH))
    .overlay()
    .pass_through()
    .id("mix-live-db")
}

/// Compact FX bay for a console channel or Master: up to 4 visible slots,
/// collapsing overflow items into a flat square `+N` trigger with popover.
#[allow(clippy::too_many_arguments)]
fn console_effects(
    ui: &mut Ui,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    target: ConsoleTarget,
    prefix: &str,
    ch: &mut ConsoleChannel,
    kinds: &[SlotChoice],
    style: StripStyle,
    fx_h: f32,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let empty_slot = ch.inserts.iter().find(|i| i.empty).map(|i| i.slot);
    let can_add = empty_slot.is_some() && kinds.iter().any(|k| !k.empty);
    let occupied_count = ch.inserts.iter().filter(|i| !i.empty).count();
    let total_rows = occupied_count + usize::from(can_add);
    let has_overflow = total_rows > MIXER_FX_MAX_ROWS;
    let inline_limit = if has_overflow {
        MIXER_FX_MAX_ROWS - 1
    } else {
        MIXER_FX_MAX_ROWS
    };
    let hidden_count = occupied_count.saturating_sub(inline_limit);

    let mut rows = Vec::with_capacity(MIXER_FX_MAX_ROWS);
    let mut shown_slots = Vec::new();
    for (rendered_occupied, insert) in ch.inserts.iter_mut().filter(|i| !i.empty).enumerate() {
        if rendered_occupied >= inline_limit {
            break;
        }
        let slot = insert.slot;
        shown_slots.push(slot);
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
            Some(&id),
            &byp_id,
            &ui_id,
            &insert.name,
            &tip,
            insert.bypassed,
            is_open,
            true,
            style,
        ));
        if let Some(m_el) = console_insert_menu(ui, menu, open_fx, target, &id, insert, kinds, out)
        {
            overlays.push(m_el.overlay());
        }
    }

    if has_overflow {
        let more_id = format!("{prefix}-fx-more");
        let add_id = format!("{prefix}-fx-add");
        let more_hov = ui.hovered(&more_id);
        let mut foot = vec![
            row![
                caption(format!("+{hidden_count}"))
                    .text_size(MICRO)
                    .fill(if more_hov { ink() } else { secondary() })
                    .lines(1),
            ]
            .align(Align::Center)
            .justify(Justify::Center)
            .h(MIXER_FX_SLOT_H)
            .grow(1)
            .min_w(0)
            .fill(if more_hov {
                style.slot_active()
            } else {
                style.slot_bg()
            })
            .focusable()
            .a11y(a11y_button(format!("Show {hidden_count} more effects")))
            .cursor(Cursor::Pointer)
            .tip(format!("Show all {occupied_count} inserts"))
            .id(more_id.clone()),
        ];
        if let Some(slot) = empty_slot
            && can_add
        {
            let hov = ui.hovered(&add_id);
            foot.push(compact_plus_btn(
                &add_id,
                "Insert an audio effect",
                hov,
                style,
            ));
            if let Some(m_el) =
                console_add_menu(ui, menu, open_fx, target, slot, &add_id, kinds, out)
            {
                overlays.push(m_el.overlay());
            }
        }
        rows.push(row(foot).gap(HAIR).w(Len::Pct(100.)).h(MIXER_FX_SLOT_H));

        if kit::toggle(ui, menu, &more_id, activated(ui, &more_id)) {
            let mut pop_rows = Vec::new();
            for insert in ch.inserts.iter_mut().filter(|i| !i.empty) {
                let slot = insert.slot;
                let pid = format!("{prefix}-fx-ov-{slot}");
                let byp_id = format!("{pid}-byp");
                let ui_id = format!("{pid}-ui");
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
                    *menu = None;
                }
                let state = if insert.bypassed {
                    "bypassed"
                } else {
                    "active"
                };
                let tip = format!("{} ({state}) — click to open knobs", insert.name);
                pop_rows.push(insert_pill(
                    ui,
                    None,
                    &byp_id,
                    &ui_id,
                    &insert.name,
                    &tip,
                    insert.bypassed,
                    is_open,
                    true,
                    style,
                ));
            }
            overlays.push(
                col(pop_rows)
                    .gap(MIXER_FX_GAP)
                    .pad(TIGHT)
                    .w(MIXER_OVERFLOW_POPUP_W)
                    .radius(RADIUS_NONE)
                    .fill(lift(2))
                    .stroke(hairline(), HAIR)
                    .pin(Pin::to(&more_id).above().align_center().gap(NOTCH))
                    .overlay()
                    .id(format!("{more_id}-popup")),
            );
        }
    } else if let Some(slot) = empty_slot
        && can_add
    {
        let add_id = format!("{prefix}-fx-add");
        let hovered = ui.hovered(&add_id);
        rows.push(add_slot_face(
            &add_id,
            "+ FX",
            "Insert an audio effect",
            hovered,
            style,
        ));
        if let Some(m_el) = console_add_menu(ui, menu, open_fx, target, slot, &add_id, kinds, out) {
            overlays.push(m_el.overlay());
        }
    }

    col(rows)
        .gap(MIXER_FX_GAP)
        .justify(Justify::End)
        .w(Len::Pct(100.))
        .h(fx_h)
        .shrink(0)
}

#[allow(clippy::too_many_arguments)]
fn console_insert_menu(
    ui: &mut Ui,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    target: ConsoleTarget,
    id: &str,
    insert: &mut InsertSlot,
    kinds: &[SlotChoice],
    out: &mut Vec<Action>,
) -> Option<El> {
    if !kit::toggle(ui, menu, id, activated(ui, id)) {
        return None;
    }
    let slot = insert.slot;
    let is_open = *open_fx == Some(OpenFx::Console { target, slot });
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
    Some(m.el)
}

#[allow(clippy::too_many_arguments)]
fn console_add_menu(
    ui: &mut Ui,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    target: ConsoleTarget,
    slot: u8,
    id: &str,
    kinds: &[SlotChoice],
    out: &mut Vec<Action>,
) -> Option<El> {
    if !kit::toggle(ui, menu, id, activated(ui, id)) {
        return None;
    }
    let picks: Vec<&SlotChoice> = kinds.iter().filter(|k| !k.empty).collect();
    let names: Vec<&str> = picks.iter().map(|k| k.name.as_str()).collect();
    let m = kit::menu(ui, id, &names, 1, None);
    if let Some(k) = m.changed.and_then(|i| picks.get(i)) {
        *open_fx = Some(OpenFx::Console { target, slot });
        out.push(Action::ConsoleFxSwap {
            target,
            slot,
            ty: Some(k.ty),
        });
        *menu = None;
    }
    Some(m.el)
}

fn console_fx_rows(ch: &ConsoleChannel, kinds: &[SlotChoice]) -> usize {
    let occupied = ch.inserts.iter().filter(|i| !i.empty).count();
    let has_add = ch.inserts.iter().any(|i| i.empty) && kinds.iter().any(|k| !k.empty);
    occupied + usize::from(has_add)
}

/// Patch strip FX + send bay: up to 4 visible top-down rows (`send_bar` for sends,
/// `insert_pill` for inserts), collapsing extras into a flat square `+N` popover.
#[allow(clippy::too_many_arguments)]
fn patch_effects(
    ui: &mut Ui,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    (part, _idx): (usize, usize),
    prefix: &str,
    strip: &mut MixerStrip,
    kinds: &[SlotChoice],
    style: StripStyle,
    fx_h: f32,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let rack = strip.rack;
    let empty_slot = can_add(strip, kinds)
        .then(|| {
            strip
                .inserts
                .iter()
                .find(|i| i.empty && i.rack.is_none())
                .map(|i| i.slot)
        })
        .flatten();
    let occupied_count = strip.inserts.iter().filter(|i| !i.empty).count();
    let send_count = strip.sends.len();
    let total_rows = occupied_count + send_count + usize::from(empty_slot.is_some());
    let has_overflow = total_rows > MIXER_FX_MAX_ROWS;
    let inline_limit = if has_overflow {
        MIXER_FX_MAX_ROWS - 1
    } else {
        MIXER_FX_MAX_ROWS
    };
    let hidden_count = (occupied_count + send_count).saturating_sub(inline_limit);

    let mut rows = Vec::with_capacity(MIXER_FX_MAX_ROWS);
    let mut used = 0usize;

    for (n, insert) in strip
        .inserts
        .iter_mut()
        .enumerate()
        .filter(|(_, i)| !i.empty)
    {
        if used >= inline_limit {
            break;
        }
        used += 1;
        let id = match insert.rack {
            None => format!("{prefix}-fx-{}", insert.slot),
            Some(_) => format!("{prefix}-fx-u{n}"),
        };
        let at = insert.rack.or(rack);
        let (pill, m_el) = insert_row(
            ui,
            menu,
            open_fx,
            &id,
            (part, at),
            insert,
            kinds,
            style,
            out,
        );
        rows.push(pill);
        if let Some(m) = m_el {
            overlays.push(m.overlay());
        }
    }

    let (bus, sends_rack) = (strip.bus, rack);
    for (n, send) in strip.sends.iter_mut().enumerate() {
        if used >= inline_limit {
            break;
        }
        used += 1;
        rows.push(send_row(
            ui,
            format!("{prefix}-send-{n}"),
            (part, bus, sends_rack),
            send,
            style,
            out,
        ));
    }

    if has_overflow {
        let more_id = format!("{prefix}-fx-more");
        let add_id = format!("{prefix}-fx-add");
        let more_hov = ui.hovered(&more_id);
        let mut foot = vec![
            row![
                caption(format!("+{hidden_count}"))
                    .text_size(MICRO)
                    .fill(if more_hov { ink() } else { secondary() })
                    .lines(1),
            ]
            .align(Align::Center)
            .justify(Justify::Center)
            .h(MIXER_FX_SLOT_H)
            .grow(1)
            .min_w(0)
            .fill(if more_hov {
                style.slot_active()
            } else {
                style.slot_bg()
            })
            .focusable()
            .a11y(a11y_button(format!("Show {hidden_count} more effects")))
            .cursor(Cursor::Pointer)
            .tip(format!(
                "Show all {} inserts and {} sends",
                occupied_count, send_count
            ))
            .id(more_id.clone()),
        ];
        if let (Some(slot), Some(rack)) = (empty_slot, rack) {
            let hov = ui.hovered(&add_id);
            foot.push(compact_plus_btn(&add_id, "Add an effect", hov, style));
            if let Some(m_el) =
                patch_add_menu(ui, menu, open_fx, part, rack, slot, &add_id, kinds, out)
            {
                overlays.push(m_el.overlay());
            }
        }
        rows.push(row(foot).gap(HAIR).w(Len::Pct(100.)).h(MIXER_FX_SLOT_H));

        if kit::toggle(ui, menu, &more_id, activated(ui, &more_id)) {
            let mut pop_rows = Vec::new();
            for (n, insert) in strip
                .inserts
                .iter_mut()
                .enumerate()
                .filter(|(_, i)| !i.empty)
            {
                let pid = format!("{prefix}-fx-ov-{n}");
                let byp_id = format!("{pid}-byp");
                let ui_id = format!("{pid}-ui");
                let at = insert.rack.or(rack);
                let slot = insert.slot;
                let this_fx = at.map(|r| OpenFx::Patch {
                    part,
                    rack: r,
                    slot,
                });
                let is_open = this_fx.is_some() && *open_fx == this_fx;
                if let Some(r) = at {
                    if activated(ui, &byp_id) {
                        insert.bypassed = !insert.bypassed;
                        out.push(Action::SlotEdit {
                            part,
                            rack: r,
                            slot,
                            edit: SlotEdit::Bypass(insert.bypassed),
                        });
                    }
                    if activated(ui, &ui_id) {
                        *open_fx = if is_open { None } else { this_fx };
                        *menu = None;
                    }
                }
                let state = if insert.bypassed { "bypassed" } else { "on" };
                let tip = match insert.from.as_str() {
                    "" => format!("{} ({state}) — click to open knobs", insert.name),
                    from => format!("{} on {from} ({state}) — click to open knobs", insert.name),
                };
                pop_rows.push(insert_pill(
                    ui,
                    None,
                    &byp_id,
                    &ui_id,
                    &insert.name,
                    &tip,
                    insert.bypassed,
                    is_open,
                    at.is_some(),
                    style,
                ));
            }
            for (n, send) in strip.sends.iter_mut().enumerate() {
                pop_rows.push(send_row(
                    ui,
                    format!("{prefix}-send-ov-{n}"),
                    (part, bus, sends_rack),
                    send,
                    style,
                    out,
                ));
            }
            overlays.push(
                col(pop_rows)
                    .gap(MIXER_FX_GAP)
                    .pad(TIGHT)
                    .w(MIXER_OVERFLOW_POPUP_W)
                    .radius(RADIUS_NONE)
                    .fill(lift(2))
                    .stroke(hairline(), HAIR)
                    .pin(Pin::to(&more_id).above().align_center().gap(NOTCH))
                    .overlay()
                    .id(format!("{more_id}-popup")),
            );
        }
    } else if let (Some(slot), Some(rack)) = (empty_slot, rack) {
        let add_id = format!("{prefix}-fx-add");
        let hovered = ui.hovered(&add_id);
        rows.push(add_slot_face(
            &add_id,
            "+ Effect",
            "Add an effect",
            hovered,
            style,
        ));
        if let Some(m_el) = patch_add_menu(ui, menu, open_fx, part, rack, slot, &add_id, kinds, out)
        {
            overlays.push(m_el.overlay());
        }
    }

    col(rows)
        .gap(MIXER_FX_GAP)
        .justify(Justify::End)
        .w(Len::Pct(100.))
        .h(fx_h)
        .shrink(0)
}

#[allow(clippy::too_many_arguments)]
fn patch_add_menu(
    ui: &mut Ui,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    part: usize,
    rack: MixerRack,
    slot: u8,
    id: &str,
    kinds: &[SlotChoice],
    out: &mut Vec<Action>,
) -> Option<El> {
    if !kit::toggle(ui, menu, id, activated(ui, id)) {
        return None;
    }
    let picks: Vec<&SlotChoice> = kinds.iter().filter(|k| !k.empty).collect();
    let names: Vec<&str> = picks.iter().map(|k| k.name.as_str()).collect();
    let m = kit::menu(ui, id, &names, 1, None);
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
    Some(m.el)
}

fn send_row(
    ui: &mut Ui,
    id: String,
    (part, bus, sends_rack): (usize, Option<u16>, Option<MixerRack>),
    send: &mut kontra_protocol::mixer::MixerSend,
    style: StripStyle,
    out: &mut Vec<Action>,
) -> El {
    let mut value = f64::from(send.level_db);
    let readout = if value <= SEND_FLOOR_DB {
        "Off".to_owned()
    } else {
        db(value)
    };
    let bar = kit::send_bar(
        ui,
        &id,
        &send.name,
        &readout,
        &mut value,
        SEND_FLOOR_DB..=METER_CEIL_DB,
        SEND_FLOOR_DB,
        (MIXER_MODE_BTN_W, MIXER_FX_SLOT_H),
    );
    let level = if value <= SEND_FLOOR_DB {
        0.0
    } else {
        10f64.powf(value / 20.0) as f32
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
    if bar.changed
        && let Some(action) = action
    {
        send.level_db = value as f32;
        out.push(action);
    }
    let name_id = format!("{id}-name");
    row![
        tipped(
            caption(send.name.clone())
                .text_size(MICRO)
                .fill(secondary())
                .lines(1)
                .w(MIXER_SEND_LABEL_W)
                .shrink(0),
            name_id,
            format!("Send to {}", send.name),
        ),
        bar.el.grow(1).min_w(0).h(MIXER_FX_SLOT_H),
    ]
    .gap(HAIR)
    .align(Align::Center)
    .pad(edges(0.0, 0.0, 0.0, NOTCH))
    .w(Len::Pct(100.))
    .h(MIXER_FX_SLOT_H)
    .radius(RADIUS_NONE)
    .fill(style.slot_bg())
    .shrink(0)
}

fn can_add(strip: &MixerStrip, kinds: &[SlotChoice]) -> bool {
    strip.rack.is_some()
        && strip.inserts.iter().any(|i| i.empty && i.rack.is_none())
        && kinds.iter().any(|k| !k.empty)
}

fn fx_rows(strip: &MixerStrip, kinds: &[SlotChoice]) -> usize {
    strip.inserts.iter().filter(|i| !i.empty).count()
        + usize::from(can_add(strip, kinds))
        + strip.sends.len()
}

fn fx_height(rows: usize) -> f32 {
    let n = rows as f32;
    (n * MIXER_FX_SLOT_H + (n - 1.).max(0.) * MIXER_FX_GAP).max(0.)
}

#[allow(clippy::too_many_arguments)]
fn insert_row(
    ui: &mut Ui,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    id: &str,
    (part, rack): (usize, Option<MixerRack>),
    insert: &mut InsertSlot,
    kinds: &[SlotChoice],
    style: StripStyle,
    out: &mut Vec<Action>,
) -> (El, Option<El>) {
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
    let pill = insert_pill(
        ui,
        Some(id),
        &byp_id,
        &ui_id,
        &insert.name,
        &tip,
        insert.bypassed,
        is_open,
        rack.is_some(),
        style,
    );
    let Some(rack) = rack else {
        return (pill, None);
    };
    if !kit::toggle(ui, menu, id, activated(ui, id)) {
        return (pill, None);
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
    (pill, Some(m.el))
}

/// Flat square floating Small FX UI popup anchored above the clicked insert slot
/// (or the strip's `+N` overflow button if that slot is collapsed).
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

    let (anchor_id, fallback_anchor, subtitle, slot_kind, kinds, fx_name, bypassed, params_len): (
        String,
        String,
        String,
        SlotKind,
        Vec<SlotChoice>,
        String,
        bool,
        usize,
    ) = match active {
        OpenFx::Console { target, slot } => {
            let (ch, anchor, fallback) = match target {
                ConsoleTarget::Channel(c) => {
                    let ch = app.console.channels.get(usize::from(c))?;
                    if !ch.visible {
                        app.view.open_fx = None;
                        if app.view.menu.as_deref() == Some("fx-micro-swap") {
                            app.view.menu = None;
                        }
                        return None;
                    }
                    (
                        ch,
                        format!("mix-ch-{c}-fx-{slot}-ui"),
                        format!("mix-ch-{c}-fx-more"),
                    )
                }
                ConsoleTarget::Master => (
                    &app.console.master,
                    format!("mix-master-fx-{slot}-ui"),
                    "mix-master-fx-more".to_owned(),
                ),
            };
            let ins = ch.inserts.iter().find(|i| !i.empty && i.slot == slot)?;
            let sub = format!("{} \u{b7} Slot {}", ch.name, usize::from(slot) + 1);
            (
                anchor,
                fallback,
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
            let fallback = format!("mix-{part}-bus-{idx}-fx-more");
            let sub = format!("{} \u{b7} {}", p.name, strip.name);
            (
                anchor,
                fallback,
                sub,
                SlotKind::Patch(part, rack, slot),
                p.mixer.kinds.clone(),
                ins.name.clone(),
                ins.bypassed,
                ins.params.len(),
            )
        }
    };

    let pin_anchor = if ui.rect(&anchor_id).is_some() {
        anchor_id.as_str()
    } else if ui.rect(&fallback_anchor).is_some() {
        fallback_anchor.as_str()
    } else {
        anchor_id.as_str()
    };

    let anchor_byp_id = anchor_id
        .strip_suffix("-ui")
        .map(|base| format!("{base}-byp"))
        .unwrap_or_default();
    let esc = !had_menu && ui.keys().iter().any(|k| k.key == Key::Escape);
    let outside = ui.clicked_outside(&[
        "fx-micro-panel",
        &anchor_id,
        &anchor_byp_id,
        &fallback_anchor,
        "fx-micro-swap",
        "fx-micro-swap-popup",
        "fx-micro-swap/list",
    ]);
    if !just_opened && app.view.menu.as_deref() != Some("fx-micro-swap") && (outside || esc) {
        app.view.open_fx = None;
        return None;
    }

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
            .radius(RADIUS_NONE)
            .fill(if bypassed {
                secondary()
            } else {
                Fill::from(accent())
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

    let pal = kontra_design::palette(kontra_design::LookSet::Kontra);
    let knob_accent = if bypassed { pal.muted } else { pal.accent };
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
            .pad(NOTCH)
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
            .gap(NOTCH)
            .wrap()
            .pad(TIGHT)
            .w(Len::Pct(100.))
            .max_h(MIXER_FX_POPUP_MAX_KNOBS_H)
            .scroll_y()
            .id("fx-micro-knobs-scroll")
    };

    let card = col![
        header,
        tools,
        rule(),
        body.fill(well()).stroke(hairline(), HAIR)
    ]
    .gap(TIGHT)
    .pad(TIGHT)
    .w(MIXER_FX_PANEL_W)
    .radius(RADIUS_NONE)
    .fill(raised())
    .stroke(hairline(), HAIR)
    .pin(Pin::to(pin_anchor).above().align_center().gap(TIGHT))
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

fn tipped(el: El, id: String, tip: impl Into<String>) -> El {
    el.tip(tip.into()).id(id)
}

/// Sharp square 3-part insert row:
/// `[ Square LED ({byp_id}) | FX Name ({ui_id}) | ▾ Menu ({menu_id}) ]`.
#[allow(clippy::too_many_arguments)]
fn insert_pill(
    ui: &Ui,
    menu_id: Option<&str>,
    byp_id: &str,
    ui_id: &str,
    name: &str,
    tip: &str,
    bypassed: bool,
    open: bool,
    editable: bool,
    style: StripStyle,
) -> El {
    let byp_hovered = ui.hovered(byp_id);
    let ui_hovered = ui.hovered(ui_id);
    let menu_hovered = menu_id.is_some_and(|id| ui.hovered(id));

    let fg = if bypassed { secondary() } else { ink() };
    let led_fill = if bypassed {
        secondary()
    } else {
        Fill::from(accent())
    };

    let led = stack![
        block(MIXER_LED_SIZE, MIXER_LED_SIZE)
            .radius(RADIUS_NONE)
            .fill(led_fill)
            .centered()
    ]
    .w(MIXER_LED_BOX_W)
    .h(MIXER_FX_SLOT_H)
    .when(editable && byp_hovered, |e| e.fill(style.slot_active()))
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
            .text_size(MICRO)
            .fill(fg)
            .lines(1)
            .min_w(0)
            .grow(1),
    ]
    .align(Align::Center)
    .h(MIXER_FX_SLOT_H)
    .grow(1)
    .min_w(0)
    .when(editable, |e| {
        e.focusable()
            .a11y(a11y_button(format!("Edit {name} knobs")))
            .cursor(Cursor::Pointer)
    })
    .tip(tip.to_owned())
    .id(ui_id.to_owned());

    let mut items = vec![led, label];
    if let Some(menu_id) = menu_id {
        let show_chev = ui_hovered || byp_hovered || menu_hovered || open;
        let chevron = stack![if show_chev {
            kit::glyph(
                Icon::Down,
                MICRO,
                if menu_hovered { ink() } else { secondary() },
            )
            .centered()
        } else {
            spacer()
        }]
        .w(MIXER_FX_CHEV_W)
        .h(MIXER_FX_SLOT_H)
        .when(editable && menu_hovered, |e| e.fill(style.slot_active()))
        .when(editable, |e| {
            e.focusable()
                .a11y(a11y_button(format!("{name} menu")))
                .cursor(Cursor::Pointer)
                .tip(format!("{name}: Bypass, Remove, or Replace"))
        })
        .shrink(0)
        .id(menu_id.to_owned());
        items.push(chevron);
    }

    let bg = if open || ui_hovered {
        style.slot_active()
    } else {
        style.slot_bg()
    };
    row(items)
        .gap(HAIR)
        .align(Align::Center)
        .h(MIXER_FX_SLOT_H)
        .w(Len::Pct(100.))
        .radius(RADIUS_NONE)
        .fill(bg)
        .when(open, |e| e.stroke(style.edge(), HAIR))
        .shrink(0)
}

/// Clean flat square `+` trigger button beside `+N` overflow.
fn compact_plus_btn(id: &str, tip: &str, hovered: bool, style: StripStyle) -> El {
    row![
        caption("+")
            .text_size(MICRO)
            .fill(if hovered { ink() } else { secondary() })
            .lines(1),
    ]
    .align(Align::Center)
    .justify(Justify::Center)
    .w(MIXER_OVERFLOW_BTN_W)
    .h(MIXER_FX_SLOT_H)
    .radius(RADIUS_NONE)
    .fill(if hovered {
        style.slot_active()
    } else {
        style.slot_bg()
    })
    .focusable()
    .a11y(a11y_button(tip.to_owned()))
    .cursor(Cursor::Pointer)
    .tip(tip.to_owned())
    .shrink(0)
    .id(id.to_owned())
}

/// Clean flat square `+ FX` / `+ Effect` row (no broken vertical tick block!).
fn add_slot_face(id: &str, name: &str, tip: &str, hovered: bool, style: StripStyle) -> El {
    let fg = if hovered { ink() } else { secondary() };
    row![caption(name.to_owned()).text_size(MICRO).fill(fg).lines(1)]
        .align(Align::Center)
        .justify(Justify::Center)
        .h(MIXER_FX_SLOT_H)
        .w(Len::Pct(100.))
        .radius(RADIUS_NONE)
        .fill(if hovered {
            style.slot_active()
        } else {
            style.slot_bg()
        })
        .focusable()
        .a11y(a11y_button(name.to_owned()))
        .cursor(Cursor::Pointer)
        .tip(tip.to_owned())
        .id(id.to_owned())
}
