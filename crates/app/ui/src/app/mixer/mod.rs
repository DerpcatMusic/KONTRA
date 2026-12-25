//! Docked MORF 2 multi-mic console mixer: unified sharp-square channel strips,
//! stepped parent/child hierarchy, low-chroma patch tinting, calibrated
//! `-60..=+12 dB` metering shared with [`crate::meter`], 4-slot + `+N` FX/send
//! bays, sticky click-to-clear clip indicators, `Alt+Click` exclusive solo,
//! and anchored Small FX UI.

mod fx_bay;
mod strip;

use kontra_design::{
    WEIGHT_SEMIBOLD, a11y_role, patch_aux_bg, patch_child_bg, patch_ctrl_bg, patch_parent_bg,
    patch_slot_active_bg, patch_slot_bg, place_at, resolve_fill,
};
use morf::prelude::*;
use morf_kit::behavior::DragValue;
use morf_kit::container::{bar, card, group, popover, strip_nowrap, well};
use morf_kit::{Emphasis, Face, Radii, Role, Skin, Space, Tokens, Tone, Type, label, plate};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at};

use super::{Action, App};
use crate::kit::{self, Icon, icon_button, rule, section, vrule};
use crate::meter;
use crate::theme::{
    CONTROL, HAIR, MARK, MIXER_CHILD_W, MIXER_CHROME_BASE, MIXER_CONSOLE_W,
    MIXER_CONTENT_DEFAULT_H, MIXER_DB_SCALE_W, MIXER_DB_TICK_H, MIXER_FX_GAP, MIXER_FX_MAX_ROWS,
    MIXER_FX_SLOT_H, MIXER_HEADER_H, MIXER_MASTER_W, MIXER_METER_MIN_H, MIXER_METER_W_CHILD,
    MIXER_METER_W_STRIP, MIXER_PAN_H, MIXER_PARENT_W, MIXER_ROUTE_H, MIXER_SM_H,
    MIXER_TOOLBAR_RULE_H, MIXER_WIDE_EXTRA, MIXER_WORK_MIN, NOTCH, RADIUS_NONE, SPACE, TEXT, TIGHT,
    accent,
};

pub(super) use fx_bay::fx_popup;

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

pub(super) fn col_notch(items: impl IntoIterator<Item = El>) -> El {
    group(&mixer_tokens(NOTCH), items).w(Len::Pct(100.))
}

pub(super) fn fx_height(rows: usize) -> f32 {
    let n = rows.clamp(1, MIXER_FX_MAX_ROWS) as f32;
    n * MIXER_FX_SLOT_H + (n - 1.0).max(0.0) * MIXER_FX_GAP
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
    pub(super) parent_w: f32,
    pub(super) child_w: f32,
    pub(super) console_w: f32,
    pub(super) master_w: f32,
    pub(super) strip_meter_w: f32,
    pub(super) child_meter_w: f32,
}

impl Layout {
    fn new(wide: bool, content_h: f32, max_fx_h: f32) -> Self {
        let extra = if wide { MIXER_WIDE_EXTRA } else { 0.0 };
        Self {
            content_h,
            max_fx_h,
            parent_w: MIXER_PARENT_W + extra,
            child_w: MIXER_CHILD_W + extra,
            console_w: MIXER_CONSOLE_W + extra,
            master_w: MIXER_MASTER_W + extra,
            strip_meter_w: MIXER_METER_W_STRIP + extra,
            child_meter_w: MIXER_METER_W_CHILD + extra,
        }
    }

    pub(super) fn fx_and_fader(self) -> (f32, f32) {
        (
            self.max_fx_h,
            (self.content_h - self.max_fx_h).max(MIXER_METER_MIN_H),
        )
    }

    pub(super) fn full_strip_h(self) -> f32 {
        NOTCH * 7.0 + MIXER_HEADER_H + self.content_h + MIXER_PAN_H + MIXER_SM_H + MIXER_ROUTE_H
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
                    Self::PatchParent(_) => patch_parent_bg(p),
                    Self::PatchChild(_, true) => patch_aux_bg(p),
                    Self::PatchChild(_, false) | Self::Neutral => patch_child_bg(p),
                };
                plate(resolve_fill(&bg), [inset])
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
                    patch_slot_active_bg(p)
                } else if is_ctrl {
                    patch_ctrl_bg(p)
                } else {
                    patch_slot_bg(p)
                };
                plate(resolve_fill(&bg), [inner])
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
    let max_fx_h = fx_height(patch_max.max(console_max).clamp(1, MIXER_FX_MAX_ROWS));
    let min_h = MIXER_CHROME_BASE + max_fx_h + MIXER_METER_MIN_H;
    let col_h = ui.rect("work-column").map(|r| r.h).filter(|&h| h > 0.);
    let kb_h = ui.rect("keyboard-bar").map_or(0., |r| r.h);
    let max_h = col_h.map_or(
        (MIXER_CHROME_BASE + MIXER_CONTENT_DEFAULT_H).max(min_h),
        |h| (h - kb_h - MIXER_WORK_MIN).max(min_h),
    );
    let edge_el = edge(ui, app, min_h, max_h);
    let default_h = (MIXER_CHROME_BASE + MIXER_CONTENT_DEFAULT_H).clamp(min_h, max_h);
    let target =
        (app.view.mixer_height > 0.).then(|| (app.view.mixer_height as f32).clamp(min_h, max_h));
    let content_h =
        (target.unwrap_or(default_h) - MIXER_CHROME_BASE).max(max_fx_h + MIXER_METER_MIN_H);
    let lay = Layout::new(app.view.mixer_wide, content_h, max_fx_h);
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
            .unwrap_or(MIXER_CHROME_BASE + MIXER_CONTENT_DEFAULT_H)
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

    let (t_hair, t_tight, t_space) = (mixer_tokens(HAIR), mixer_tokens(TIGHT), mixer_tokens(SPACE));
    let mut start_items = vec![
        block(SPACE, HAIR).shrink(0),
        section("Mixer"),
        vrule().h(MIXER_TOOLBAR_RULE_H),
        section("Strips"),
        width.el,
    ];
    if let Some(btn) = add_ch {
        start_items.extend([vrule().h(MIXER_TOOLBAR_RULE_H), btn]);
    }
    let toolbar = bar(
        &t_hair,
        [strip_nowrap(&t_space, start_items)],
        [strip_nowrap(
            &t_space,
            [
                section("Outputs"),
                layout.el,
                fold.el,
                block(SPACE, HAIR).shrink(0),
            ],
        )],
    )
    .h(CONTROL)
    .w(Len::Pct(100.))
    .shrink(0);

    let mut strips: Vec<El> = Vec::with_capacity(app.parts.len() * 2 + app.console.channels.len());
    for n in 0..app.parts.len() {
        if n > 0 {
            strips.push(block(SPACE, HAIR).shrink(0));
        }
        strips.push(strip::part_channel(ui, app, n, lay, overlays, out));
        if let Some(tray) = strip::patch_tray(ui, app, n, lay, overlays, out) {
            strips.extend([block(HAIR, HAIR).shrink(0), tray]);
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
    if !app.parts.is_empty() && !visible.is_empty() {
        strips.extend([
            block(SPACE, HAIR).shrink(0),
            vrule().h(lay.full_strip_h()),
            block(SPACE, HAIR).shrink(0),
        ]);
    }
    for (pos, idx) in visible.into_iter().enumerate() {
        if pos > 0 {
            strips.push(block(HAIR, HAIR).shrink(0));
        }
        strips.push(strip::console_channel(ui, app, idx, lay, overlays, out));
    }

    let left = if strips.is_empty() {
        well(
            &t_space,
            [
                label(&t_space, "Load an instrument and its strip shows here.")
                    .ty(Type::Caption)
                    .tone(Tone::Dim)
                    .el(),
            ],
        )
        .grow(1)
        .min_w(0)
    } else {
        row(strips)
            .align(Align::Start)
            .grow(1)
            .min_w(0)
            .scroll_x()
            .id("mixer-strip-scroll")
    };

    let master = strip::master_channel(ui, app, lay, overlays, out);
    let floor = well(
        &t_tight,
        [row![
            block(TIGHT, HAIR).shrink(0),
            left,
            block(TIGHT, HAIR).shrink(0),
            vrule().h(lay.full_strip_h()),
            block(TIGHT, HAIR).shrink(0),
            master,
            block(TIGHT, HAIR).shrink(0),
        ]
        .align(Align::Start)
        .w(Len::Pct(100.))],
    )
    .w(Len::Pct(100.));

    col![toolbar, rule(), floor].align(Align::Stretch)
}

/// Calibrated `-60..=+12 dB` tick rail aligned to [`meter::db_scale_y`] beside Master's meter.
pub(super) fn db_scale_rail(fader_h: f32) -> El {
    let t = mixer_tokens(HAIR);
    let dense = (fader_h - HAIR * 2.0).max(1.0) / 12.0 >= MIXER_DB_TICK_H;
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
            let y = (meter::db_scale_y(fader_h, HAIR, v_db) - MIXER_DB_TICK_H * 0.5)
                .clamp(0.0, (fader_h - MIXER_DB_TICK_H).max(0.0));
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
                .w(MIXER_DB_SCALE_W)
                .h(MIXER_DB_TICK_H)
                .pass_through()
                .id(id),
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
