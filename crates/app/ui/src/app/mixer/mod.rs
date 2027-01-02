//! Docked MORF 2 multi-mic console mixer: ALL channel strip kinds (Instrument,
//! Main, Bus, Aux, Rack, Console, Master) rendered via ONE neutral `Plane::Panel`
//! [`kontra_design::ui::strip`], calibrated `-60..=+12 dB` metering shared with
//! [`crate::meter`], 4-slot + `+N` FX/send bays, sticky click-to-clear clip
//! indicators, `Alt+Click` exclusive solo, and anchored Small FX UI.

mod fx_bay;
pub(in crate::app) mod strip;

use kontra_design::ui::{self, Plane, PressTone, STRIP_CHROME, TextSize, TextTone};
use kontra_design::{
    Icon, WEIGHT_SEMIBOLD, hhair, htight, icon_button, place_at, section, toggle_menu,
};
use morf::prelude::*;
use morf_kit::{Face, Tokens, Tone, Type, label};
use morf_kit_overlay::{Edge, MenuItem, MenuPlace, action_menu_at, splitter};

use super::{Action, App};
use crate::meter;
use crate::theme::{CONTROL, HAIR, MARK, MICRO, NOTCH, SPACE, TEXT, TIGHT};

pub(super) use fx_bay::fx_popup;

pub(super) const FX_MAX_ROWS: usize = 4;
pub(super) const ROW_H: f32 = TEXT + TIGHT;
pub(super) const LED_BOX_W: f32 = TIGHT + NOTCH;
/// Fits effect names beside their bypass mark.
const STRIP_W: f32 = TEXT * 6.0;
/// Where the strips overflow the dock, so that more of them stay in view.
const STRIP_TIGHT_W: f32 = TEXT * 5.5;
/// Instrument part strip width — fits full instrument names without mid-word clipping.
const PART_W: f32 = TEXT * 6.5;
/// Compact instrument part strip width when strips overflow the dock.
const PART_TIGHT_W: f32 = TEXT * 5.0;
/// Master is a strip with the dB scale beside its meter.
const MASTER_W: f32 = STRIP_W + DB_SCALE_W + HAIR;
const WIDE_EXTRA: f32 = TEXT * 1.5;
const CONTENT_DEFAULT_H: f32 = TEXT * 12.0;
const METER_MIN_H: f32 = CONTROL * 3.0;
const DB_SCALE_W: f32 = TEXT + SPACE - NOTCH;
const WORK_MIN: f32 = CONTROL * 7.0;
const CHROME_BASE: f32 = CONTROL + HAIR + STRIP_CHROME;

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

pub(super) fn fx_height(rows: usize) -> f32 {
    let n = rows.clamp(1, FX_MAX_ROWS) as f32;
    n * ROW_H + (n - 1.0).max(0.0) * HAIR
}

pub(super) fn secondary_hit(ui: &Ui, ids: &[&str]) -> bool {
    ids.iter().any(|id| ui.clicked_with(*id, Button::Secondary))
}

pub(super) fn run_action_menu<M>(
    ui: &mut Ui,
    t: &Tokens,
    menu: &mut Option<String>,
    anchor_id: &str,
    trigger: bool,
    items: impl FnOnce() -> Vec<MenuItem<M>>,
) -> (Option<El>, Option<M>) {
    let mut open = toggle_menu(menu, anchor_id, trigger);
    if !open {
        return (None, None);
    }
    let (el, picked) = action_menu_at(ui, t, anchor_id, MenuPlace::default(), &mut open, items());
    if !open {
        *menu = None;
        return (None, picked);
    }
    (Some(ui::frame_menu(t, el)), picked)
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
        let part_w = extra + if lane > 0.0 { PART_TIGHT_W } else { PART_W };
        let master_w = MASTER_W + extra;
        Self {
            content_h,
            max_fx_h,
            lane,
            strip_w,
            part_w,
            master_w,
            meter_w: (strip_w - SPACE * 2.0).max(CONTROL),
            part_meter_w: (part_w - SPACE * 2.0).max(CONTROL),
            master_meter_w: (STRIP_W + extra - SPACE * 2.0).max(CONTROL),
        }
    }

    pub(super) fn fx_and_fader(self) -> (f32, f32) {
        (
            self.max_fx_h,
            (self.content_h - self.max_fx_h).max(METER_MIN_H),
        )
    }

    pub(super) fn full_strip_h(self) -> f32 {
        STRIP_CHROME + self.content_h
    }
}

/// Docked mixer resize handle, panel, and hoisted overlays.
pub(super) fn dock(
    ui: &mut Ui,
    t: &Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
) -> Option<(El, El, Vec<El>)> {
    if !app.view.mixer_open {
        app.view.open_fx = None;
        fx_bay::clear_picker(ui);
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
    let strips_w = app.parts.len() as f32 * (PART_W + extra)
        + (trays.sum::<usize>() + channels) as f32 * (STRIP_W + extra);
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
    let default_h = (chrome + CONTENT_DEFAULT_H).clamp(min_h, max_h);
    let before = if app.view.mixer_height > 0. {
        (app.view.mixer_height as f32).clamp(min_h, max_h)
    } else {
        ui.rect("mixer-dock")
            .map(|r| r.h)
            .filter(|&h| h > 0.)
            .unwrap_or(default_h)
            .clamp(min_h, max_h)
    };
    let mut h = before;
    let handle = splitter("mixer-edge", &mut h, Edge::Bottom, min_h..=max_h)
        .default_size(default_h)
        .el(ui, t)
        .tip("Drag to resize the mixer, double-click to reset");
    if ui.double_click("mixer-edge") {
        app.view.mixer_height = 0.0;
    } else if (h - before).abs() > 0.01 {
        app.view.mixer_height = f64::from(h);
    }
    let target =
        (app.view.mixer_height > 0.).then(|| (app.view.mixer_height as f32).clamp(min_h, max_h));
    let content_h = (target.unwrap_or(default_h) - chrome).max(max_fx_h + METER_MIN_H);
    let lay = Layout::new(app.view.mixer_wide, content_h, max_fx_h, lane);
    let mut overlays = Vec::new();
    let panel = ui::region(t, Plane::Stage, view(ui, t, app, lay, &mut overlays, out))
        .w(Len::Pct(100.))
        .when(target.is_some(), |e| e.min_h(target.unwrap_or(min_h)))
        .max_h(max_h)
        .shrink(0)
        .clip()
        .id("mixer-dock");
    Some((handle, panel, overlays))
}

fn view(
    ui: &mut Ui,
    t: &Tokens,
    app: &mut App,
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let width = super::dropdown(
        ui,
        t,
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
        let r = ui::press(
            ui,
            t,
            "mixer-add-channel",
            None,
            "+ Channel",
            PressTone::Quiet,
        );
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
    let layout = super::dropdown(
        ui,
        t,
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

    let mut start_parts = vec![htight([section("Strips"), width.el])];
    if let Some(btn) = add_ch {
        start_parts.push(btn);
    }
    let toolbar = ui::head(
        t,
        Plane::Panel,
        ui::across(t, start_parts),
        htight([section("Outputs"), layout.el, fold.el]),
    );

    let visible: Vec<usize> = app
        .console
        .channels
        .iter()
        .enumerate()
        .filter(|(_, c)| c.visible)
        .map(|(i, _)| i)
        .collect();
    let has_console = !visible.is_empty();
    let part_count = app.parts.len();

    let mut strips: Vec<El> = Vec::with_capacity(part_count + visible.len());
    for n in 0..part_count {
        let has_tray = app
            .parts
            .get(n)
            .is_some_and(|p| p.mixer_expanded && !p.mixer.is_empty());
        let more_after_part = has_tray || n + 1 < part_count || has_console;
        strips.push(strip::part_channel(
            ui,
            t,
            app,
            n,
            lay,
            more_after_part,
            overlays,
            out,
        ));
        if has_tray {
            let more_after_tray = n + 1 < part_count || has_console;
            if let Some(tray) =
                strip::patch_tray(ui, t, app, n, lay, more_after_tray, overlays, out)
            {
                strips.push(tray);
            }
        }
    }

    let vis_count = visible.len();
    for (pos, idx) in visible.into_iter().enumerate() {
        let trailing_seam = pos + 1 < vis_count;
        strips.push(strip::console_channel(
            ui,
            t,
            app,
            idx,
            lay,
            trailing_seam,
            overlays,
            out,
        ));
    }

    // Strips draw their own right seam below the top colour bar, so they stand in a plain `row`.
    let left = if strips.is_empty() {
        row![ui::text(
            t,
            "No instruments",
            TextSize::Caption,
            TextTone::Secondary
        )]
        .align(Align::Center)
        .pad((SPACE, 0.0))
        .h(lay.full_strip_h() + lay.lane)
        .grow(1)
        .min_w(0)
    } else {
        row(strips)
            .align(Align::Start)
            .h(lay.full_strip_h() + lay.lane)
            .grow(1)
            .min_w(0)
            .scroll_x()
            .id("mixer-strip-scroll")
    };

    let master = strip::master_channel(ui, t, app, lay, overlays, out);
    let floor = ui::across(t, [left, master]).w(Len::Pct(100.));

    ui::down(t, [toolbar, floor])
}

/// Consolidated full-stage **Mix** workspace: console strips + pinned Master on the left and the
/// anchored FX Stack inspector (`fx_chain::rack_inspector`) on the right for the active part.
/// Returns `(workspace_body, overlays)` so top-level `app.rs` paints strip/FX popups above floating FX cards.
pub(in crate::app) fn workspace(
    ui: &mut Ui,
    t: &Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
) -> (El, Vec<El>) {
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
    let avail_h = ui
        .rect("mix-workspace")
        .map(|r| r.h)
        .filter(|&h| h > CONTROL * 8.0)
        .unwrap_or(CONTROL * 24.0);
    let content_h = (avail_h - CHROME_BASE).max(max_fx_h + METER_MIN_H);
    let lay = Layout::new(app.view.mixer_wide, content_h, max_fx_h, 0.0);

    let mut overlays = Vec::new();
    let console_el = ui::region(t, Plane::Stage, view(ui, t, app, lay, &mut overlays, out))
        .grow(1.0)
        .min_w(0);

    let part_idx = app
        .view
        .selection
        .active_index(&app.parts)
        .unwrap_or_else(|| {
            let active_part = usize::from(match app.view.editor_selection.scope {
                kontra_protocol::edit::EditScope::Part(p)
                | kontra_protocol::edit::EditScope::Group { part: p, .. }
                | kontra_protocol::edit::EditScope::Zone { part: p, .. }
                | kontra_protocol::edit::EditScope::Bus { part: p, .. }
                | kontra_protocol::edit::EditScope::Rack { part: p, .. }
                | kontra_protocol::edit::EditScope::Script { part: p, .. }
                | kontra_protocol::edit::EditScope::GraphNode { part: p, .. } => p,
            });
            if active_part < app.parts.len() {
                active_part
            } else {
                0
            }
        });
    let body = if let Some(snap) = app
        .parts
        .get(part_idx)
        .and_then(|p| p.editor.as_ref())
        .cloned()
    {
        let wb_id = format!("ed-{part_idx}-wb-state");
        let mut wb = std::mem::take(ui.local::<super::editor::WorkbenchUiState>(&wb_id));
        let (insp, picker) = super::editor::fx_chain::rack_inspector(
            ui,
            t,
            &snap,
            part_idx,
            &mut app.view.editor_selection,
            &mut wb,
            avail_h,
            out,
        );
        *ui.local::<super::editor::WorkbenchUiState>(&wb_id) = wb;
        overlays.push(picker);
        let insp_pane = ui::region(t, Plane::Sidebar, insp)
            .w(Len::Pct(36.0))
            .min_w(CONTROL * 13.0)
            .shrink(0)
            .id("mix-fx-inspector");
        ui::across(t, [console_el, insp_pane]).w(Len::Pct(100.))
    } else {
        console_el
    };
    (body.id("mix-workspace").w(Len::Pct(100.)), overlays)
}

/// Calibrated `-60..=+12 dB` tick rail aligned to [`meter::db_scale_y`] beside Master's meter.
pub(super) fn db_scale_rail(t: &Tokens, fader_h: f32, strip: &str) -> El {
    let tick_id = |id: &str| {
        if strip == "mix-master" {
            id.to_owned()
        } else {
            format!("{strip}-{id}")
        }
    };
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
                    label(t, txt)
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
                .id(tick_id(id)),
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
        .id(format!("{strip}-db-scale"))
}

pub(super) fn mode_dots(t: &Tokens, mono: bool, lit: bool) -> El {
    let tone = if lit { Tone::Ink } else { Tone::Dim };
    let dot = || morf_kit::dot(t, tone).size(MARK, MARK).shrink(0);
    if mono { dot() } else { hhair([dot(), dot()]) }
}

pub(super) fn live_db_badge(t: &Tokens, anchor_id: &str, text_str: &str) -> El {
    ui::region(
        t,
        Plane::Popup,
        row![
            label(t, text_str)
                .ty(Type::Caption)
                .face(Face::Mono)
                .tone(Tone::Ink)
                .weight(WEIGHT_SEMIBOLD)
                .el()
                .lines(1)
        ]
        .center()
        .pad((TIGHT, 0.0)),
    )
    .h(TEXT + TIGHT * 2.0)
    .pin(Pin::to(anchor_id).above().align_center())
    .pass_through()
    .overlay()
    .id("mix-live-db")
}
