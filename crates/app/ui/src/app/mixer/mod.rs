//! Docked MORF 2 multi-mic console mixer: unified sharp-square channel strips,
//! one shared row grid a hairline apart, low-chroma patch tinting, calibrated
//! `-60..=+12 dB` metering shared with [`crate::meter`], 4-slot + `+N` FX/send
//! bays, sticky click-to-clear clip indicators, `Alt+Click` exclusive solo,
//! and anchored Small FX UI.

mod fx_bay;
mod strip;

use kontra_design::{WEIGHT_SEMIBOLD, a11y_role, patch_tint, place_at};
use morf::prelude::*;
use morf_kit::behavior::DragValue;
use morf_kit::container::{bar, card, group, popover, strip_nowrap};
use morf_kit::{Emphasis, Face, Radii, Role, Skin, Space, Tokens, Tone, Type, label, plate};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at};

use super::{Action, App};
use crate::kit::{self, Icon, icon_button, rule, section};
use crate::meter;
use crate::theme::{CONTROL, HAIR, MARK, MICRO, NOTCH, RADIUS_NONE, SPACE, TEXT, TIGHT, accent};

pub(super) use fx_bay::fx_popup;

pub(super) const FX_MAX_ROWS: usize = 4;
pub(super) const ROW_H: f32 = TEXT + TIGHT;
pub(super) const LED_BOX_W: f32 = TIGHT + NOTCH;
pub(super) const VLABEL_W: f32 = TEXT + NOTCH;
/// Fits the longest effect name beside its bypass mark.
const STRIP_W: f32 = TEXT * 6.0;
/// Where the strips overflow the dock, so that more of them stay in view.
const STRIP_TIGHT_W: f32 = TEXT * 5.5;
/// A part strip has no effect bay to fit.
const PART_W: f32 = TEXT * 4.5;
/// Master is a strip with the scale beside its meter.
const MASTER_W: f32 = STRIP_W + DB_SCALE_W + HAIR;
const WIDE_EXTRA: f32 = TEXT * 1.5;
const CONTENT_DEFAULT_H: f32 = TEXT * 11.0;
const METER_MIN_H: f32 = TEXT * 4.0 + TIGHT;
/// What the name rail, its gap and the strip's two insets take from a meter.
const METER_INSET: f32 = VLABEL_W + HAIR + NOTCH * 2.0;
const DB_SCALE_W: f32 = TEXT + SPACE - NOTCH;
const TOOLBAR_RULE_H: f32 = CONTROL * 0.55;
const WORK_MIN: f32 = CONTROL * 7.0;
const CHROME_BASE: f32 = CONTROL + HAIR + NOTCH * 7.0 + ROW_H * 3.0 + TEXT;

pub(super) fn mixer_tokens(unit: f32) -> Tokens {
    let mut t = kontra_design::kit();
    t.space = Space::on(unit);
    t.radius = Radii {
        control: RADIUS_NONE,
        panel: RADIUS_NONE,
        pill: RADIUS_NONE,
    };
    t
}

pub(super) fn micro_label(text_str: impl Into<String>, lit: bool, mono: bool) -> El {
    label(&mixer_tokens(NOTCH), text_str)
        .ty(Type::Micro)
        .face(if mono { Face::Mono } else { Face::Body })
        .tone(if lit { Tone::Ink } else { Tone::Dim })
        .el()
        .lines(1)
}

pub(super) fn centered_row(child: El, h: f32) -> El {
    row![child]
        .align(Align::Center)
        .justify(Justify::Center)
        .w(Len::Pct(100.))
        .h(h)
}

pub(super) fn tipped(el: El, id: String, tip: impl Into<String>) -> El {
    el.tip(tip).id(id)
}

pub(super) fn vrule() -> El {
    plate(kontra_design::kit().tone(Tone::Hairline), [])
        .w(HAIR)
        .shrink(0)
}

pub(super) fn col_notch(items: impl IntoIterator<Item = El>) -> El {
    group(&mixer_tokens(NOTCH), items).w(Len::Pct(100.))
}

pub(super) fn fx_height(rows: usize) -> f32 {
    let n = rows.clamp(1, FX_MAX_ROWS) as f32;
    n * ROW_H + (n - 1.0).max(0.0) * HAIR
}

pub(super) fn secondary_hit(ui: &Ui, ids: &[&str]) -> bool {
    ids.iter().any(|id| ui.clicked_with(*id, Button::Secondary))
}

pub(super) fn run_action_menu<M>(
    ui: &mut Ui,
    menu: &mut Option<String>,
    anchor_id: &str,
    trigger: bool,
    items: impl FnOnce() -> Vec<MenuItem<M>>,
) -> (Option<El>, Option<M>) {
    let mut open = kit::toggle(menu, anchor_id, trigger);
    if !open {
        return (None, None);
    }
    let (el, picked) = action_menu_at(
        ui,
        &mixer_tokens(TIGHT),
        anchor_id,
        MenuPlace::default(),
        &mut open,
        items(),
    );
    if !open {
        *menu = None;
        return (None, picked);
    }
    (Some(el), picked)
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) content_h: f32,
    pub(super) max_fx_h: f32,
    /// Under the strips, for the scrollbar; zero when they all fit.
    pub(super) lane: f32,
    pub(super) strip_w: f32,
    pub(super) part_w: f32,
    pub(super) master_w: f32,
    pub(super) meter_w: f32,
    pub(super) part_meter_w: f32,
    pub(super) master_meter_w: f32,
}

impl Layout {
    fn new(wide: bool, content_h: f32, max_fx_h: f32, lane: f32) -> Self {
        let extra = if wide { WIDE_EXTRA } else { 0.0 };
        let strip_w = extra + if lane > 0.0 { STRIP_TIGHT_W } else { STRIP_W };
        Self {
            content_h,
            max_fx_h,
            lane,
            strip_w,
            part_w: PART_W + extra,
            master_w: MASTER_W + extra,
            meter_w: strip_w - METER_INSET,
            part_meter_w: PART_W + extra - METER_INSET,
            master_meter_w: STRIP_W + extra - METER_INSET,
        }
    }

    pub(super) fn fx_and_fader(self) -> (f32, f32) {
        (
            self.max_fx_h,
            (self.content_h - self.max_fx_h).max(METER_MIN_H),
        )
    }

    pub(super) fn full_strip_h(self) -> f32 {
        NOTCH * 7.0 + ROW_H * 3.0 + TEXT + self.content_h
    }
}

#[derive(Clone, Copy)]
pub(super) enum StripStyle {
    Neutral,
    PatchParent(usize),
    PatchChild(usize, bool),
}

impl StripStyle {
    pub(super) const fn neutral() -> Self {
        Self::Neutral
    }
    pub(super) const fn patch_parent(part: usize) -> Self {
        Self::PatchParent(part)
    }
    pub(super) const fn patch_child(part: usize, is_aux: bool) -> Self {
        Self::PatchChild(part, is_aux)
    }

    pub(super) fn wrap_strip(self, body: El, w: f32, id: String) -> El {
        let el = match self {
            Self::Neutral => card(&mixer_tokens(HAIR), [body]),
            Self::PatchParent(p) | Self::PatchChild(p, _) => {
                let inset = col![
                    block(Len::Pct(100.), NOTCH).shrink(0),
                    row![
                        block(NOTCH, HAIR).shrink(0),
                        body.grow(1).min_w(0),
                        block(NOTCH, HAIR).shrink(0)
                    ]
                    .align(Align::Stretch)
                    .w(Len::Pct(100.)),
                    block(Len::Pct(100.), NOTCH).shrink(0),
                ]
                .align(Align::Stretch)
                .w(Len::Pct(100.));
                let bg = match self {
                    Self::PatchParent(_) => patch_tint(p, 0.055, -0.050, 0.018),
                    Self::PatchChild(_, true) => patch_tint(p, 0.016, -0.018, 0.012),
                    Self::PatchChild(_, false) | Self::Neutral => {
                        patch_tint(p, 0.028, -0.026, 0.015)
                    }
                };
                plate(bg, [inset])
            }
        };
        el.w(w).shrink(0).id(id)
    }

    fn wrap_surface(self, inner: El, lit: bool, is_ctrl: bool) -> El {
        let t = mixer_tokens(HAIR);
        match self {
            Self::Neutral if lit => Skin::control(Emphasis::Tonal).hover(1.0).apply(&t, inner),
            Self::Neutral => Skin::new(Role::Inset).apply(&t, inner),
            Self::PatchParent(p) | Self::PatchChild(p, _) => {
                let bg = if lit {
                    patch_tint(p, 0.095, -0.095, 0.024)
                } else if is_ctrl {
                    patch_tint(p, 0.044, -0.040, 0.016)
                } else {
                    patch_tint(p, -0.008, -0.070, 0.013)
                };
                plate(bg, [inner])
            }
        }
    }

    pub(super) fn wrap_slot(self, inner: El, lit: bool) -> El {
        self.wrap_surface(inner, lit, false)
    }
    pub(super) fn wrap_ctrl(self, inner: El, lit: bool) -> El {
        self.wrap_surface(inner, lit, true)
    }

    pub(super) fn ctrl_chip(
        self,
        text_str: impl Into<String>,
        h: f32,
        lit: bool,
        mono: bool,
    ) -> El {
        self.wrap_ctrl(centered_row(micro_label(text_str, lit, mono), h), lit)
            .h(h)
    }

    pub(super) fn slot_chip(
        self,
        text_str: impl Into<String>,
        h: f32,
        lit: bool,
        mono: bool,
    ) -> El {
        self.wrap_slot(centered_row(micro_label(text_str, lit, mono), h), lit)
            .h(h)
    }
}

/// Docked mixer resize edge, panel, and hoisted overlays.
pub(super) fn dock(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> Option<(El, El, Vec<El>)> {
    if !app.view.mixer_open {
        app.view.open_fx = None;
        return None;
    }
    let patch_max = app
        .parts
        .iter()
        .filter(|p| p.mixer_expanded)
        .flat_map(|p| {
            p.mixer
                .strips
                .iter()
                .map(|s| fx_bay::patch_fx_rows(s, &p.mixer.kinds))
        })
        .max()
        .unwrap_or(0);
    let console_max = app
        .console
        .channels
        .iter()
        .filter(|c| c.visible)
        .chain(std::iter::once(&app.console.master))
        .map(|c| fx_bay::console_fx_rows(c, &app.console.kinds))
        .max()
        .unwrap_or(0);
    let max_fx_h = fx_height(patch_max.max(console_max).clamp(1, FX_MAX_ROWS));
    // Strips that overflow the dock scroll, and their scrollbar takes a lane of its own under them.
    let extra = if app.view.mixer_wide { WIDE_EXTRA } else { 0.0 };
    let trays = app
        .parts
        .iter()
        .filter(|p| p.mixer_expanded)
        .map(|p| p.mixer.strips.len());
    let channels = app.console.channels.iter().filter(|c| c.visible).count();
    let strips_w = app.parts.len() as f32 * (PART_W + extra + HAIR)
        + (trays.sum::<usize>() + channels) as f32 * (STRIP_W + extra + HAIR);
    let lane = ui
        .rect("work-column")
        .filter(|r| strips_w > r.w - MASTER_W - extra)
        .map_or(0.0, |_| TIGHT + NOTCH);
    let chrome = CHROME_BASE + lane;
    let min_h = chrome + max_fx_h + METER_MIN_H;
    let col_h = ui.rect("work-column").map(|r| r.h).filter(|&h| h > 0.);
    let kb_h = ui.rect("keyboard-bar").map_or(0., |r| r.h);
    let max_h = col_h.map_or((chrome + CONTENT_DEFAULT_H).max(min_h), |h| {
        (h - kb_h - WORK_MIN).max(min_h)
    });
    let edge_el = edge(ui, app, min_h, max_h);
    let default_h = (chrome + CONTENT_DEFAULT_H).clamp(min_h, max_h);
    let target =
        (app.view.mixer_height > 0.).then(|| (app.view.mixer_height as f32).clamp(min_h, max_h));
    let content_h = (target.unwrap_or(default_h) - chrome).max(max_fx_h + METER_MIN_H);
    let lay = Layout::new(app.view.mixer_wide, content_h, max_fx_h, lane);
    let mut overlays = Vec::new();
    let panel = Skin::new(Role::Inset)
        .apply(&mixer_tokens(HAIR), view(ui, app, lay, &mut overlays, out))
        .w(Len::Pct(100.))
        .when(target.is_some(), |e| e.min_h(target.unwrap_or(min_h)))
        .max_h(max_h)
        .shrink(0)
        .clip()
        .id("mixer-dock");
    Some((edge_el, panel, overlays))
}

fn edge(ui: &mut Ui, app: &mut App, min_h: f32, max_h: f32) -> El {
    let id = "mixer-edge";
    let now = if app.view.mixer_height > 0. {
        app.view.mixer_height as f32
    } else {
        ui.rect("mixer-dock")
            .map(|r| r.h)
            .filter(|&h| h > 0.)
            .unwrap_or(CHROME_BASE + CONTENT_DEFAULT_H)
    };
    if let Some(h) = super::divider(
        ui,
        id,
        DragValue::vertical(),
        f64::from(now),
        (f64::from(min_h), f64::from(max_h)),
    ) {
        app.view.mixer_height = h;
    }
    let seam = if ui.hovered(id) || ui.active(id) {
        plate(accent(), []).w(Len::Pct(100.)).h(HAIR)
    } else {
        rule()
    };
    col![seam]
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
        &["Narrow", "Wide"],
        Some(usize::from(app.view.mixer_wide)),
    );
    if let Some(w) = width.changed {
        app.view.mixer_wide = w == 1;
    }

    let add_ch = app.console.channels.iter().any(|c| !c.visible).then(|| {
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
        &[
            "One per instrument",
            "All to st.1",
            "Auto-assign sub-channels",
        ],
        None,
    );
    match layout.changed {
        Some(l @ (0 | 1)) => {
            for (n, p) in app.parts.iter_mut().enumerate() {
                p.output = if l == 0 { (n + 1).min(16) as u8 } else { 1 };
                out.push(Action::Output(n, p.output));
            }
        }
        Some(2) => {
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

    let fold = icon_button(ui, "mixer-close", Icon::Down, "Hide the mixer", false);
    if fold.changed {
        app.view.mixer_open = false;
    }

    let (t_hair, t_space) = (mixer_tokens(HAIR), mixer_tokens(SPACE));
    let mut start_items = vec![block(NOTCH, HAIR).shrink(0), section("Strips"), width.el];
    if let Some(btn) = add_ch {
        start_items.extend([vrule().h(TOOLBAR_RULE_H), btn]);
    }
    let toolbar = bar(
        &t_hair,
        [strip_nowrap(&t_space, start_items)],
        [strip_nowrap(
            &t_space,
            [section("Outputs"), layout.el, fold.el],
        )],
    )
    .h(CONTROL)
    .w(Len::Pct(100.))
    .shrink(0);

    let mut strips: Vec<El> = Vec::with_capacity(app.parts.len() + app.console.channels.len());
    for n in 0..app.parts.len() {
        strips.push(strip::part_channel(ui, app, n, lay, overlays, out));
        if let Some(tray) = strip::patch_tray(ui, app, n, lay, overlays, out) {
            strips.push(tray);
        }
    }

    let visible: Vec<usize> = app
        .console
        .channels
        .iter()
        .enumerate()
        .filter(|(_, c)| c.visible)
        .map(|(i, _)| i)
        .collect();
    for idx in visible {
        strips.push(strip::console_channel(ui, app, idx, lay, overlays, out));
    }

    let left = if strips.is_empty() {
        strip_nowrap(
            &t_space,
            [
                block(NOTCH, HAIR).shrink(0),
                label(&t_space, "No instruments")
                    .ty(Type::Caption)
                    .tone(Tone::Dim)
                    .el(),
            ],
        )
        .grow(1)
        .min_w(0)
    } else {
        // One hairline of floor between strips is the seam.
        strip_nowrap(&t_hair, strips)
            .align(Align::Start)
            .h(lay.full_strip_h() + lay.lane)
            .grow(1)
            .min_w(0)
            .scroll_x()
            .id("mixer-strip-scroll")
    };

    let master = strip::master_channel(ui, app, lay, overlays, out);
    let floor = row![left, vrule().h(lay.full_strip_h()), master]
        .align(Align::Start)
        .w(Len::Pct(100.));

    col![toolbar, rule(), floor].align(Align::Stretch)
}

/// Calibrated `-60..=+12 dB` tick rail aligned to [`meter::db_scale_y`] beside Master's meter.
pub(super) fn db_scale_rail(fader_h: f32) -> El {
    let t = mixer_tokens(HAIR);
    let dense = (fader_h - HAIR * 2.0).max(1.0) / 12.0 >= MICRO;
    let marks: &[(f64, &str, &str)] = if dense {
        &[
            (0.0, "0", "mix-db-tick-0"),
            (-6.0, "-6", "mix-db-tick--6"),
            (-12.0, "-12", "mix-db-tick--12"),
            (-24.0, "-24", "mix-db-tick--24"),
            (-48.0, "-48", "mix-db-tick--48"),
        ]
    } else {
        &[
            (0.0, "0", "mix-db-tick-0"),
            (-12.0, "-12", "mix-db-tick--12"),
            (-24.0, "-24", "mix-db-tick--24"),
            (-48.0, "-48", "mix-db-tick--48"),
        ]
    };
    let items: Vec<El> = marks
        .iter()
        .map(|&(v_db, txt, id)| {
            let y = (meter::db_scale_y(fader_h, HAIR, v_db) - MICRO * 0.5)
                .clamp(0.0, (fader_h - MICRO).max(0.0));
            place_at(
                row![
                    label(&t, txt)
                        .ty(Type::Micro)
                        .face(Face::Mono)
                        .tone(Tone::Dim)
                        .el()
                        .lines(1)
                        .shrink(0)
                ]
                .justify(Justify::End)
                .align(Align::Center)
                .w(DB_SCALE_W)
                .h(MICRO)
                .pass_through()
                .id(id),
                0.0,
                y,
            )
            .pass_through()
        })
        .collect();
    stack(items)
        .w(DB_SCALE_W)
        .h(fader_h)
        .shrink(0)
        .pass_through()
        .id("mix-master-db-scale")
}

pub(super) fn mode_dots(mono: bool, lit: bool) -> El {
    let t = mixer_tokens(HAIR);
    let col = if lit {
        t.tone(Tone::Ink)
    } else {
        t.tone(Tone::Dim)
    };
    let dot = || plate(col, []).size(MARK, MARK).shrink(0);
    if mono {
        dot()
    } else {
        strip_nowrap(&t, [dot(), dot()])
    }
}

pub(super) fn live_db_badge(anchor_id: &str, text_str: &str) -> El {
    let t = mixer_tokens(TIGHT);
    popover(
        &t,
        [label(&t, text_str)
            .ty(Type::Caption)
            .face(Face::Mono)
            .tone(Tone::Ink)
            .weight(WEIGHT_SEMIBOLD)
            .el()
            .lines(1)],
    )
    .h(TEXT + TIGHT * 2.0)
    .pin(Pin::to(anchor_id).above().align_center())
    .pass_through()
    .overlay()
    .id("mix-live-db")
}
