//! ONE unified MORF 2 channel strip built on [`kontra_design::ui::strip`] for all 6 channel
//! kinds: Instrument, Main, Bus, Aux, Rack, Console, and Master.

use kontra_design::ui::{self, Plane, StripView, SwitchKind, TextSize, TextTone};
use kontra_design::{Icon, ScalarVal, a11y_button, activated, glyph, hhair, htight, toggle_menu};
use kontra_protocol::edit::{EditScope, EditorRack};
use kontra_protocol::mixer::{
    ChannelMode, ChannelRoute, ConsoleChannel, ConsoleTarget, MixerStrip, SlotChoice, StripKind,
};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::{Tokens, Tone, Type, label};
use morf_kit_controls::{fader_meter, pan_bar};
use morf_kit_overlay::{MenuItem, context_menu, item};

use super::super::rack::outputs;
use super::super::{Action, App, OpenFx, db};
use super::{
    LED_BOX_W, Layout, METER_MIN_H, ROW_H, STRIP_W, centered_row, db_scale_rail, fx_bay, fx_height,
    live_db_badge, mode_dots, run_action_menu, secondary_hit, tipped,
};
use crate::meter;
use crate::theme::{CONTROL, MICRO, NOTCH, SPACE, TEXT, TIGHT, ink, part_color, secondary};

#[derive(Clone, Copy, Default)]
struct ClipLatch {
    left: bool,
    right: bool,
}

#[derive(Clone, Copy)]
enum StripOp {
    ToggleExpand,
    AutoAssign { skip_aux: bool },
    ResetOutputs,
    ToggleMode,
    ToggleRoute,
    ResetFader,
    ResetPan,
    ClearInserts,
    Remove,
}

pub(in crate::app) enum PanSlot {
    Editable { id: String, value: f64 },
    Static(&'static str),
}

pub(in crate::app) enum SmSlot {
    Toggles {
        solo_id: String,
        mute_id: String,
        solo_tip: &'static str,
        mute_tip: &'static str,
        solo: bool,
        mute: bool,
        enabled: bool,
    },
}

pub(in crate::app) struct ModeSlot {
    pub(in crate::app) id: String,
    pub(in crate::app) mono: bool,
    pub(in crate::app) editable: bool,
    pub(in crate::app) mono_tip: &'static str,
    pub(in crate::app) stereo_tip: &'static str,
}

/// One channel, for [`render_channel_strip`]. Start from [`StripSpec::channel`] outside the mixer.
pub(in crate::app) struct StripSpec {
    pub(in crate::app) strip_id: String,
    pub(in crate::app) title_id: String,
    pub(in crate::app) vol_id: String,
    pub(in crate::app) name: String,
    pub(in crate::app) kind: &'static str,
    pub(in crate::app) badge: Option<El>,
    pub(in crate::app) color: Option<Color>,
    /// `None` where a strip cannot be selected.
    pub(in crate::app) selected: Option<bool>,
    pub(in crate::app) width: f32,
    pub(in crate::app) full_h: f32,
    pub(in crate::app) meter_w: f32,
    pub(in crate::app) fx_h: f32,
    pub(in crate::app) fader_h: f32,
    pub(in crate::app) editable: bool,
    pub(in crate::app) mono: bool,
    pub(in crate::app) show_db_scale: bool,
    pub(in crate::app) volume_db: f64,
    /// The metered peaks, linear, 1.0 at 0 dBFS. `None` where nothing meters the channel: the meter
    /// then rests. Never derive one from a voice count or a fader.
    pub(in crate::app) levels: Option<[f32; 2]>,
    pub(in crate::app) fx_bay: El,
    pub(in crate::app) pan: PanSlot,
    pub(in crate::app) sm: SmSlot,
    pub(in crate::app) mode: Option<ModeSlot>,
    pub(in crate::app) route_el: El,
    pub(in crate::app) trailing_seam: bool,
}

/// What was done to a strip this frame. The caller applies it.
#[derive(Default)]
pub(in crate::app) struct StripEvents {
    /// A press on the header, which selects the channel.
    #[allow(
        dead_code,
        reason = "Wave 12 lanes 12-1 and 12-2 select with it; the mixer keeps its own selection"
    )]
    pub(in crate::app) head_hit: bool,
    pub(in crate::app) volume: Option<f64>,
    pub(in crate::app) pan: Option<f64>,
    pub(in crate::app) solo_hit: bool,
    pub(in crate::app) mute_hit: bool,
    pub(in crate::app) mode_hit: bool,
}

#[allow(
    dead_code,
    reason = "Wave 12 lanes 12-1 and 12-2 build their strips with it"
)]
impl StripSpec {
    /// A channel of the mixer's own proportions, `height` high, for a page outside the mixer: `prefix`
    /// gives its ids (`{prefix}-strip`, `-title`, `-volume`, `-pan`, `-solo`, `-mute`). Set the rest
    /// with `..StripSpec::channel(..)`; until then it is centred, at 0 dB, unmetered and without effects.
    pub(in crate::app) fn channel(
        prefix: &str,
        name: impl Into<String>,
        kind: &'static str,
        height: f32,
    ) -> Self {
        let id = |what: &str| format!("{prefix}-{what}");
        let fx_h = fx_height(FX_SUMMARY_ROWS);
        let fader_h = (height - ui::STRIP_CHROME - fx_h).max(METER_MIN_H);
        Self {
            strip_id: id("strip"),
            title_id: id("title"),
            vol_id: id("volume"),
            name: name.into(),
            kind,
            badge: None,
            color: None,
            selected: None,
            width: STRIP_W,
            full_h: ui::STRIP_CHROME + fx_h + fader_h,
            meter_w: (STRIP_W - SPACE * 2.0).max(CONTROL),
            fx_h,
            fader_h,
            editable: true,
            mono: false,
            show_db_scale: false,
            volume_db: 0.0,
            levels: None,
            fx_bay: row([]),
            pan: PanSlot::Editable {
                id: id("pan"),
                value: 0.0,
            },
            sm: SmSlot::Toggles {
                solo_id: id("solo"),
                mute_id: id("mute"),
                solo_tip: "Solo",
                mute_tip: "Mute",
                solo: false,
                mute: false,
                enabled: true,
            },
            mode: None,
            route_el: row([]),
            trailing_seam: true,
        }
    }
}

/// The lines [`fx_summary`] has.
const FX_SUMMARY_ROWS: usize = 3;

/// The effects of a channel by name, each with whether it is bypassed, for [`StripSpec::fx_bay`]. What
/// does not fit is counted in the last line.
#[allow(
    dead_code,
    reason = "Wave 12 lanes 12-1 and 12-2 fill `StripSpec::fx_bay` with it"
)]
pub(in crate::app) fn fx_summary(t: &Tokens, effects: &[(&str, bool)]) -> El {
    let shown = if effects.len() > FX_SUMMARY_ROWS {
        FX_SUMMARY_ROWS - 1
    } else {
        effects.len()
    };
    let line = |s: String, tone| {
        row![ui::text(t, s, TextSize::Caption, tone)]
            .align(Align::Center)
            .pad((TIGHT, 0.0))
            .h(ROW_H)
            .shrink(0)
    };
    let mut rows: Vec<El> = effects
        .iter()
        .take(shown)
        .map(|&(name, bypassed)| {
            let tone = if bypassed {
                TextTone::Secondary
            } else {
                TextTone::Primary
            };
            line(name.to_owned(), tone).tip(name)
        })
        .collect();
    if effects.len() > shown {
        rows.push(line(
            format!("+{} more", effects.len() - shown),
            TextTone::Secondary,
        ));
    }
    ui::down(t, rows)
}

/// Where a channel plays, for [`StripSpec::route_el`].
#[allow(
    dead_code,
    reason = "Wave 12 lanes 12-1 and 12-2 fill `StripSpec::route_el` with it"
)]
pub(in crate::app) fn output_label(t: &Tokens, output: &str) -> El {
    strip_chip(t, output, false, true)
        .grow(1)
        .min_w(0)
        .tip(output)
}

const fn kind_label(kind: StripKind) -> &'static str {
    match kind {
        StripKind::Main => "Main",
        StripKind::Bus => "Bus",
        StripKind::Aux => "Aux",
        StripKind::Rack => "Rack",
    }
}

fn flip_mode(m: &mut ChannelMode) -> ChannelMode {
    *m = if *m == ChannelMode::Mono {
        ChannelMode::Stereo
    } else {
        ChannelMode::Mono
    };
    *m
}

fn flip_route(r: &mut ChannelRoute) -> ChannelRoute {
    *r = if *r == ChannelRoute::Direct {
        ChannelRoute::Master
    } else {
        ChannelRoute::Direct
    };
    *r
}

fn strip_chip(t: &Tokens, text_str: impl Into<String>, lit: bool, mono: bool) -> El {
    let txt = if mono {
        label(t, text_str)
            .ty(Type::Caption)
            .face(morf_kit::Face::Mono)
            .tone(if lit { Tone::Ink } else { Tone::Dim })
            .el()
            .lines(1)
    } else {
        ui::text(
            t,
            text_str,
            TextSize::Caption,
            if lit {
                TextTone::Primary
            } else {
                TextTone::Secondary
            },
        )
    };
    let inner = centered_row(txt, CONTROL - TIGHT);
    if lit {
        ui::region(t, Plane::Control, inner)
    } else {
        inner
    }
}

/// Whether the mixer's strip `strip_id` is the selected one. A press on its header selects it, and a
/// second one clears the selection.
fn mixer_selected(ui: &mut Ui, title_id: &str, strip_id: &str) -> Option<bool> {
    let hit = activated(ui, title_id);
    let picked = ui.local::<Option<String>>("mixer-selected-strip");
    let was = picked.as_deref() == Some(strip_id);
    if hit {
        *picked = (!was).then(|| strip_id.to_owned());
    }
    Some(was != hit)
}

/// The one channel strip with its fader, meter, pan and switches, wherever a channel is shown. The
/// mixer, the effects page and the setup page all draw this; `overlays` takes the live readout.
pub(in crate::app) fn render_channel_strip(
    ui: &mut Ui,
    t: &Tokens,
    spec: StripSpec,
    overlays: &mut Vec<El>,
) -> (El, StripEvents) {
    let mut ev = StripEvents {
        head_hit: spec.selected.is_some() && activated(ui, &spec.title_id),
        ..StripEvents::default()
    };
    let levels = spec.levels.unwrap_or_default();

    let pan_el = match spec.pan {
        PanSlot::Editable { id, value } => {
            let readout = if value.abs() < 0.01 {
                "C".to_owned()
            } else if value < 0.0 {
                format!("L{:.0}", (-value * 100.0).round())
            } else {
                format!("R{:.0}", (value * 100.0).round())
            };
            let mut v = ScalarVal::new(&id, "Pan", value, -1.0, 1.0, 0.0, &readout);
            let el = pan_bar(ui, t, &mut v)
                .el()
                .size((spec.width - TIGHT * 2.0).max(CONTROL), TEXT)
                .cursor(if spec.editable {
                    Cursor::EwResize
                } else {
                    Cursor::Default
                })
                .tip(format!("Pan {readout} · double-click to centre"))
                .shrink(0);
            if spec.editable && v.changed {
                ev.pan = Some(v.value);
            }
            centered_row(el, TEXT + TIGHT)
        }
        PanSlot::Static(txt) => centered_row(
            ui::text(t, txt, TextSize::Caption, TextTone::Secondary),
            TEXT + TIGHT,
        ),
    };

    let clip_id = format!("{}-clip", spec.vol_id);
    let clear_hit = activated(ui, &clip_id);
    let latch = {
        let st = ui.local::<ClipLatch>(&clip_id);
        if clear_hit {
            *st = ClipLatch::default();
        }
        if spec.mono {
            if levels[0].max(levels[1]) > 1.0 {
                *st = ClipLatch {
                    left: true,
                    right: true,
                };
            }
        } else {
            st.left |= levels[0] > 1.0;
            st.right |= levels[1] > 1.0;
        }
        *st
    };
    let peaks = if spec.mono {
        let n = meter::peak_to_norm(f64::from(levels[0].max(levels[1]))) as f32;
        [n, n]
    } else {
        levels.map(|p| meter::peak_to_norm(f64::from(p)) as f32)
    };
    let ticks = [-48.0, -24.0, -12.0, -6.0].map(|d| meter::db_to_norm(d) as f32);
    let mut vol_val = spec.volume_db;
    let readout = db(vol_val);
    let mut fv = ScalarVal::new(
        &spec.vol_id,
        &spec.name,
        vol_val,
        meter::MIXER_METER_FLOOR_DB,
        meter::MIXER_METER_CEIL_DB,
        0.0,
        &readout,
    );
    let fader_core = fader_meter(ui, t, &mut fv, peaks)
        .zero_at(meter::db_to_norm(0.0) as f32)
        .ticks(&ticks)
        .mono(spec.mono)
        .cap_flush(true)
        .border(false)
        .clip([latch.left, latch.right])
        .el()
        .size(spec.meter_w, spec.fader_h)
        .cursor(if spec.editable {
            Cursor::NsResize
        } else {
            Cursor::Default
        })
        .tip(format!("{}: {readout} · double-click to reset", spec.name))
        .shrink(0);
    if spec.editable && fv.changed {
        vol_val = fv.value;
        ev.volume = Some(vol_val);
    }
    let fader_el = if latch.left || latch.right {
        let clear = block(spec.meter_w, LED_BOX_W)
            .cursor(Cursor::Pointer)
            .control(a11y_button(format!("Clear {} clip indicator", spec.name)))
            .tip("Clipped (> 0 dBFS) — click to clear")
            .id(clip_id);
        stack![fader_core, clear]
            .size(spec.meter_w, spec.fader_h)
            .shrink(0)
    } else {
        fader_core
    };
    if ui.active(&spec.vol_id) {
        overlays.push(live_db_badge(t, &spec.vol_id, &db(vol_val)));
    }
    let fader_slot = if spec.show_db_scale {
        htight([db_scale_rail(t, spec.fader_h, &spec.strip_id), fader_el])
            .align(Align::Stretch)
            .justify(Justify::Center)
            .h(spec.fader_h)
            .shrink(0)
    } else {
        fader_el
    };

    let (solo_el, mute_el) = match spec.sm {
        SmSlot::Toggles {
            solo_id,
            mute_id,
            solo_tip,
            mute_tip,
            solo,
            mute,
            enabled,
        } => {
            let (mut s_val, mut m_val) = (solo, mute);
            let s_res = ui::switch(
                ui,
                t,
                &solo_id,
                SwitchKind::Solo,
                solo_tip,
                &mut s_val,
                enabled,
            );
            let m_res = ui::switch(
                ui,
                t,
                &mute_id,
                SwitchKind::Mute,
                mute_tip,
                &mut m_val,
                enabled,
            );
            ev.solo_hit = s_res.changed;
            ev.mute_hit = m_res.changed;
            (s_res.el, m_res.el)
        }
    };

    let route_row = match spec.mode {
        Some(m) => {
            let hov = m.editable && ui.hovered(&m.id);
            if m.editable && activated(ui, &m.id) {
                ev.mode_hit = true;
            }
            let dots = mode_dots(t, if ev.mode_hit { !m.mono } else { m.mono }, hov).centered();
            let btn_inner = stack![dots].w(TEXT + NOTCH).h(CONTROL - TIGHT);
            let btn = if hov {
                ui::region(t, Plane::Control, btn_inner)
            } else {
                btn_inner
            }
            .w(TEXT + NOTCH)
            .h(CONTROL - TIGHT)
            .when(m.editable, |e| {
                e.control(a11y_button(if m.mono {
                    "Switch to stereo"
                } else {
                    "Switch to mono"
                }))
                .cursor(Cursor::Pointer)
                .tip(if m.mono { m.mono_tip } else { m.stereo_tip })
            })
            .shrink(0)
            .id(m.id);
            ui::across(t, [btn, spec.route_el.flex(1.0).min_w(0)])
                .w(Len::Pct(100.))
                .h(CONTROL - TIGHT)
                .shrink(0)
        }
        None => row![spec.route_el]
            .align(Align::Center)
            .w(Len::Pct(100.))
            .h(CONTROL - TIGHT)
            .shrink(0),
    };

    let el = ui::strip(
        t,
        StripView {
            id: &spec.strip_id,
            head_id: &spec.title_id,
            name: &spec.name,
            kind: spec.kind,
            badge: spec.badge,
            color: spec.color,
            selected: spec.selected,
            effects: (spec.fx_bay, spec.fx_h),
            pan: pan_el,
            fader: fader_slot,
            solo: solo_el,
            mute: mute_el,
            route: route_row,
            trailing_seam: spec.trailing_seam,
        },
    )
    .w(spec.width)
    .h(spec.full_h);
    (el, ev)
}

fn apply_exclusive_solo<T>(
    items: &mut [T],
    target: usize,
    eligible: impl Fn(&T) -> bool,
    is_solo: impl Fn(&T) -> bool,
    mut set_solo: impl FnMut(usize, &mut T, bool),
) {
    let any_other = items
        .iter()
        .enumerate()
        .any(|(i, x)| i != target && eligible(x) && is_solo(x));
    let target_solo = items.get(target).is_some_and(&is_solo);
    let next_target = !(target_solo && !any_other);
    for (i, x) in items.iter_mut().enumerate() {
        if !eligible(x) {
            continue;
        }
        let want = i == target && next_target;
        if is_solo(x) != want {
            set_solo(i, x, want);
        }
    }
}

fn push_stem_ops(items: &mut Vec<MenuItem<StripOp>>, has_stems: bool) {
    if has_stems {
        items.extend([
            item(
                "Auto-assign outputs (keep Aux on Main)",
                StripOp::AutoAssign { skip_aux: true },
            ),
            item(
                "Auto-assign all outputs",
                StripOp::AutoAssign { skip_aux: false },
            ),
            item("Reset outputs to Main", StripOp::ResetOutputs),
        ]);
    }
}

fn close_console_fx(open_fx: &mut Option<OpenFx>, target: ConsoleTarget) {
    if matches!(*open_fx, Some(OpenFx::Console { target: t, .. }) if t == target) {
        *open_fx = None;
    }
}

fn clear_console_inserts(
    target: ConsoleTarget,
    ch: &ConsoleChannel,
    open_fx: &mut Option<OpenFx>,
    out: &mut Vec<Action>,
) {
    for slot in ch.inserts.iter().filter(|i| !i.empty).map(|i| i.slot) {
        out.push(Action::ConsoleFxSwap {
            target,
            slot,
            ty: None,
        });
    }
    close_console_fx(open_fx, target);
}

fn run_strip_ctx(
    ui: &mut Ui,
    t: &Tokens,
    menu: &mut Option<String>,
    ctx_id: &str,
    hit_ids: &[&str],
    items: impl FnOnce() -> Vec<MenuItem<StripOp>>,
    overlays: &mut Vec<El>,
) -> Option<StripOp> {
    let hit = secondary_hit(ui, hit_ids);
    let mut open = toggle_menu(menu, ctx_id, hit);
    if hit {
        *ui.local::<Point>(ctx_id) = ui
            .last_pointer()
            .map_or(Point::new(0.0, 0.0), |p| Point::new(p.x, p.y));
    }
    if !open {
        return None;
    }
    let pos = *ui.local::<Point>(ctx_id);
    let (el, pick) = context_menu(ui, &ui::menu(t), ctx_id, pos, &mut open, items());
    if !open {
        *menu = None;
    } else {
        overlays.push(ui::frame_menu(t, el));
    }
    pick
}

/// Pinned Master channel strip with calibrated `-60..=+12 dB` tick rail and Master FX bay.
pub(super) fn master_channel(
    ui: &mut Ui,
    t: &Tokens,
    app: &mut App,
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let (fx_h, fader_h) = lay.fx_and_fader();
    let fx_bay = fx_bay::console_effects(
        ui,
        t,
        &mut app.view.menu,
        &mut app.view.open_fx,
        ConsoleTarget::Master,
        "mix-master",
        &mut app.console.master,
        &app.console.kinds,
        fx_h,
        overlays,
        out,
    );
    let selected = mixer_selected(ui, "mix-master-title", "mix-master");
    let levels = if app.master_level[0] > 0.0 || app.master_level[1] > 0.0 {
        [app.master_level[0] as f32, app.master_level[1] as f32]
    } else {
        [app.level as f32; 2]
    };

    let (el, ev) = render_channel_strip(
        ui,
        t,
        StripSpec {
            strip_id: "mix-master".to_owned(),
            title_id: "mix-master-title".to_owned(),
            vol_id: "mix-master-volume".to_owned(),
            name: "Master".to_owned(),
            kind: "Master",
            badge: None,
            color: None,
            selected,
            width: lay.master_w,
            full_h: lay.full_strip_h(),
            meter_w: lay.master_meter_w,
            fx_h,
            fader_h,
            editable: true,
            mono: false,
            show_db_scale: true,
            volume_db: app.master,
            levels: Some(levels),
            fx_bay,
            pan: PanSlot::Static("L · R"),
            sm: SmSlot::Toggles {
                solo_id: "mix-master-solo".to_owned(),
                mute_id: "mix-master-mute".to_owned(),
                solo_tip: "Solo",
                mute_tip: "Mute",
                solo: false,
                mute: false,
                enabled: false,
            },
            mode: None,
            route_el: strip_chip(t, "1–2", false, true).grow(1),
            trailing_seam: false,
        },
        overlays,
    );
    if let Some(v) = ev.volume {
        app.master = v;
        out.push(Action::Master(v));
    }
    match run_strip_ctx(
        ui,
        t,
        &mut app.view.menu,
        "mix-master-ctx",
        &["mix-master", "mix-master-title", "mix-master-volume"],
        || {
            vec![
                item("Reset Master fader", StripOp::ResetFader),
                item("Clear Master inserts", StripOp::ClearInserts),
            ]
        },
        overlays,
    ) {
        Some(StripOp::ResetFader) => {
            app.master = 0.0;
            out.push(Action::Master(0.0));
        }
        Some(StripOp::ClearInserts) => {
            clear_console_inserts(
                ConsoleTarget::Master,
                &app.console.master,
                &mut app.view.open_fx,
                out,
            );
        }
        _ => {}
    }
    el
}

/// Parent instrument Part channel strip.
#[allow(clippy::too_many_arguments)]
pub(super) fn part_channel(
    ui: &mut Ui,
    t: &Tokens,
    app: &mut App,
    n: usize,
    lay: Layout,
    trailing_seam: bool,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let id = |w: &str| format!("mix-{n}-{w}");
    let (strip_id, title_id, pan_id, vol_id) = (id("strip"), id("title"), id("pan"), id("volume"));
    let (solo_id, mute_id, out_id, expand_id, ctx_id) = (
        id("sm-solo"),
        id("sm-mute"),
        id("output"),
        id("expand"),
        id("ctx"),
    );

    let part_out = app.parts.get(n).map_or(0, |p| p.output);
    let (out_menu, out_pick) = run_action_menu(
        ui,
        t,
        &mut app.view.menu,
        &out_id,
        activated(ui, &out_id),
        || {
            outputs(&app.parts)
                .into_iter()
                .enumerate()
                .map(|(k, lbl)| item(lbl, k).selected(k == usize::from(part_out)))
                .collect()
        },
    );
    if let Some(m) = out_menu {
        overlays.push(m);
    }
    if let Some(k) = out_pick.and_then(|k| u8::try_from(k).ok()) {
        out.push(Action::Output(n, k));
        if let Some(p) = app.parts.get_mut(n) {
            p.output = k;
        }
    }
    let out_lbl = if part_out == 0 {
        "Auto".to_owned()
    } else {
        format!("st.{part_out}")
    };
    let out_tip = if part_out == 0 {
        "Output: Automatic. Click to choose its output.".to_owned()
    } else {
        format!("Output: st.{part_out}. Click to choose its output.")
    };
    let route_el = tipped(
        strip_chip(t, out_lbl, ui.hovered(&out_id), true)
            .grow(1)
            .min_w(0)
            .cursor(Cursor::Pointer)
            .control(a11y_button("Output")),
        out_id.clone(),
        out_tip,
    );

    let Some(p) = app.parts.get_mut(n) else {
        return spacer();
    };
    let (strip_count, has_stems, expanded) = (p.mixer.len(), p.mixer.stems > 1, p.mixer_expanded);
    let badge = (strip_count > 0).then(|| {
        if activated(ui, &expand_id) {
            p.mixer_expanded = !p.mixer_expanded;
        }
        let lit = expanded || ui.hovered(&expand_id);
        let arrow = glyph(
            if expanded { Icon::Down } else { Icon::Right },
            MICRO,
            if lit { ink() } else { secondary() },
            false,
        );
        let count = label(t, strip_count.to_string())
            .ty(Type::Micro)
            .face(morf_kit::Face::Mono)
            .tone(if lit { Tone::Ink } else { Tone::Dim })
            .el()
            .lines(1);
        let inner = hhair([arrow, count]).pad((TIGHT, 0.0)).h(CONTROL);
        let btn = if lit {
            ui::region(t, Plane::Control, inner)
        } else {
            inner
        };
        btn.cursor(Cursor::Pointer)
            .control(a11y_button("Expand patch mixer"))
            .tip(format!(
                "{} patch mixer ({strip_count} strips)",
                if expanded { "Collapse" } else { "Expand" }
            ))
            .shrink(0)
            .id(expand_id.clone())
    });

    let (fx_h, fader_h) = lay.fx_and_fader();
    let [l, r] = p.level.first().copied().unwrap_or_default();
    let selected = mixer_selected(ui, &title_id, &strip_id);
    let (el, ev) = render_channel_strip(
        ui,
        t,
        StripSpec {
            strip_id: strip_id.clone(),
            title_id: title_id.clone(),
            vol_id: vol_id.clone(),
            name: p.name.clone(),
            kind: "Instrument",
            badge,
            color: Some(part_color(n)),
            selected,
            width: lay.part_w,
            full_h: lay.full_strip_h(),
            meter_w: lay.part_meter_w,
            fx_h,
            fader_h,
            editable: true,
            mono: false,
            show_db_scale: false,
            volume_db: p.volume,
            levels: Some([l as f32, r as f32]),
            fx_bay: block(Len::Pct(100.), fx_h).shrink(0),
            pan: PanSlot::Editable {
                id: pan_id.clone(),
                value: p.pan,
            },
            sm: SmSlot::Toggles {
                solo_id: solo_id.clone(),
                mute_id: mute_id.clone(),
                solo_tip: "Solo",
                mute_tip: "Mute",
                solo: p.solo,
                mute: p.mute,
                enabled: true,
            },
            mode: None,
            route_el,
            trailing_seam,
        },
        overlays,
    );
    if let Some(v) = ev.volume {
        p.volume = v;
        out.push(Action::Volume(n, v));
    }
    if let Some(pan) = ev.pan {
        p.pan = pan;
        out.push(Action::Pan(n, pan));
    }
    if ev.mute_hit {
        p.mute = !p.mute;
        out.push(Action::Mute(n, p.mute));
    }
    if ev.head_hit {
        let mut sel = std::mem::take(&mut app.view.selection);
        sel.select_index(&app.parts, n);
        sel.sync_to_legacy(&mut app.view, &mut app.parts, false);
        app.view.selection = sel;
        app.view.editor_selection.scope = EditScope::Part(u8::try_from(n).unwrap_or(0));
        app.view.editor_selection.active_rack = EditorRack::Main;
    }
    if ev.solo_hit {
        if ui.mods().alt {
            apply_exclusive_solo(
                &mut app.parts,
                n,
                |_| true,
                |part| part.solo,
                |i, part, next| {
                    part.solo = next;
                    out.push(Action::Solo(i, next));
                },
            );
        } else if let Some(part) = app.parts.get_mut(n) {
            part.solo = !part.solo;
            out.push(Action::Solo(n, part.solo));
        }
    }

    match run_strip_ctx(
        ui,
        t,
        &mut app.view.menu,
        &ctx_id,
        &[
            &strip_id, &title_id, &pan_id, &vol_id, &solo_id, &mute_id, &out_id, &expand_id,
        ],
        || {
            let mut items = Vec::new();
            if strip_count > 0 {
                items.push(item(
                    if expanded {
                        "Collapse sub-channels"
                    } else {
                        "Expand sub-channels"
                    },
                    StripOp::ToggleExpand,
                ));
            }
            push_stem_ops(&mut items, has_stems);
            items.extend([
                item("Reset fader (0.0 dB)", StripOp::ResetFader),
                item("Reset pan (Center)", StripOp::ResetPan),
            ]);
            items
        },
        overlays,
    ) {
        Some(StripOp::ToggleExpand) => {
            if let Some(part) = app.parts.get_mut(n) {
                part.mixer_expanded = !part.mixer_expanded;
            }
        }
        Some(StripOp::AutoAssign { skip_aux }) => {
            out.push(Action::BusAutoAssign { part: n, skip_aux })
        }
        Some(StripOp::ResetOutputs) => out.push(Action::BusResetOutputs { part: n }),
        Some(StripOp::ResetFader) => {
            if let Some(part) = app.parts.get_mut(n) {
                part.volume = 0.0;
            }
            out.push(Action::Volume(n, 0.0));
        }
        Some(StripOp::ResetPan) => {
            if let Some(part) = app.parts.get_mut(n) {
                part.pan = 0.0;
            }
            out.push(Action::Pan(n, 0.0));
        }
        _ => {}
    }
    el
}

/// Inline child strips belonging to part `n` (multi-mic stems, buses, auxes, racks).
/// Laid out in a plain `row` so the 3px `part_color(n)` bar runs unbroken across parent and children.
#[allow(clippy::too_many_arguments)]
pub(super) fn patch_tray(
    ui: &mut Ui,
    t: &Tokens,
    app: &mut App,
    n: usize,
    lay: Layout,
    trailing_seam: bool,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> Option<El> {
    let (menu, open_fx) = (&mut app.view.menu, &mut app.view.open_fx);
    let selection = &mut app.view.editor_selection;
    let p = app.parts.get_mut(n)?;
    if !p.mixer_expanded || p.mixer.is_empty() {
        return None;
    }
    let (level, part_output, mixer) = (p.level.clone(), p.output.max(1), &mut p.mixer);
    let count = mixer.strips.len();
    let mut inner: Vec<El> = Vec::with_capacity(count);
    let mut exclusive_idx: Option<usize> = None;
    let mut picked_bus_strip = false;
    for (idx, strip) in mixer.strips.iter_mut().enumerate() {
        let strip_seam = trailing_seam || idx + 1 < count;
        let (el, excl) = bus_channel(
            ui,
            t,
            menu,
            open_fx,
            (mixer.stems, part_output),
            n,
            idx,
            strip,
            &mixer.kinds,
            &level,
            lay,
            strip_seam,
            overlays,
            out,
        );
        if excl {
            exclusive_idx = Some(idx);
        }
        // Any strip picked here keeps editor scope and active FX rack in lockstep.
        if activated(ui, format!("mix-{n}-bus-{idx}-title")) {
            picked_bus_strip = true;
            let part_u8 = u8::try_from(n).unwrap_or(0);
            match strip.kind {
                StripKind::Bus => {
                    if let Some(bus) = strip.bus.map(usize::from) {
                        selection.active_rack = EditorRack::Bus(bus);
                        selection.scope = EditScope::Bus { part: part_u8, bus };
                    }
                }
                StripKind::Main => {
                    selection.active_rack = EditorRack::Main;
                    selection.scope = EditScope::Rack {
                        part: part_u8,
                        rack: EditorRack::Main,
                    };
                }
                StripKind::Aux => {
                    selection.active_rack = EditorRack::Sends;
                    selection.scope = EditScope::Rack {
                        part: part_u8,
                        rack: EditorRack::Sends,
                    };
                }
                StripKind::Rack => {
                    selection.active_rack = EditorRack::Inserts;
                    selection.scope = EditScope::Rack {
                        part: part_u8,
                        rack: EditorRack::Inserts,
                    };
                }
            }
        }
        inner.push(el);
    }
    if let Some(target_idx) = exclusive_idx {
        apply_exclusive_solo(
            &mut mixer.strips,
            target_idx,
            |s| s.bus.is_some() && s.read_only_reason.is_none(),
            |s| s.solo,
            |_, s, next| {
                s.solo = next;
                if let Some(bus) = s.bus {
                    out.push(Action::BusSolo {
                        part: n,
                        bus,
                        solo: next,
                    });
                }
            },
        );
    }
    if picked_bus_strip {
        let updated_ed = app.view.editor_selection;
        let mut sel = std::mem::take(&mut app.view.selection);
        sel.select_index(&app.parts, n);
        sel.sync_to_legacy(&mut app.view, &mut app.parts, false);
        app.view.selection = sel;
        app.view.editor_selection = updated_ed;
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
    t: &Tokens,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    (stems, part_output): (u8, u8),
    part: usize,
    idx: usize,
    strip: &mut MixerStrip,
    kinds: &[SlotChoice],
    level: &[[f64; 2]],
    lay: Layout,
    trailing_seam: bool,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> (El, bool) {
    let prefix = format!("mix-{part}-bus-{idx}");
    let id = |w: &str| format!("{prefix}-{w}");
    let (strip_id, title_id, pan_id, vol_id) = (id("strip"), id("title"), id("pan"), id("volume"));
    let (solo_id, mute_id, ro_id, out_id, mode_id, ctx_id) = (
        id("solo"),
        id("mute"),
        id("read-only"),
        id("output"),
        id("mode"),
        id("ctx"),
    );

    let bus_id = strip.bus;
    let editable = bus_id.is_some() && strip.read_only_reason.is_none();
    let is_mono = strip.mode == ChannelMode::Mono;
    let (fx_h, fader_h) = lay.fx_and_fader();
    let fx_bay = fx_bay::patch_effects(
        ui, t, menu, open_fx, part, &prefix, strip, kinds, fx_h, overlays, out,
    );

    let resolved_ch = part_output.saturating_add(strip.output);
    let where_ = match strip.output {
        0 => format!("Plays on st.{resolved_ch} (the part's output)"),
        offset => format!(
            "Plays on st.{resolved_ch} (the part's output + {offset}, past the instrument racks)"
        ),
    };
    let route_lbl = if strip.kind == StripKind::Aux && strip.output == 0 {
        "Aux".to_owned()
    } else {
        format!("st.{resolved_ch}")
    };
    let routable = editable && stems > 1;
    let reachable = stems.min(16u8.saturating_sub(part_output).saturating_add(1));
    let route_face = strip_chip(t, route_lbl, routable && ui.hovered(&out_id), true)
        .grow(1)
        .min_w(0);
    let route_el = if routable
        && reachable > 1
        && let Some(bus) = bus_id
    {
        let (m_el, picked) = run_action_menu(ui, t, menu, &out_id, activated(ui, &out_id), || {
            (0..reachable)
                .map(|s| {
                    let ch = part_output.saturating_add(s);
                    let lbl = if s == 0 {
                        format!("st.{ch} (Main)")
                    } else {
                        format!("st.{ch} (+{s})")
                    };
                    item(lbl, s).selected(s == strip.output)
                })
                .collect()
        });
        if let Some(m) = m_el {
            overlays.push(m);
        }
        if let Some(output) = picked {
            strip.output = output;
            out.push(Action::BusOutput { part, bus, output });
        }
        tipped(
            route_face
                .cursor(Cursor::Pointer)
                .control(a11y_button(format!("Output of {}", strip.name))),
            out_id.clone(),
            format!("{where_}. Click to choose its output."),
        )
    } else {
        tipped(route_face, out_id.clone(), where_)
    };

    let [l, r] = strip
        .meter_bus
        .and_then(|mb| level.get(1 + usize::from(mb)))
        .copied()
        .unwrap_or_default();
    let badge = strip.read_only_reason.as_ref().map(|reason| {
        tipped(
            row![glyph(Icon::Lock, MICRO, secondary(), false)]
                .center()
                .size(ROW_H, ROW_H),
            ro_id.clone(),
            reason.clone(),
        )
    });
    let selected = mixer_selected(ui, &title_id, &strip_id);
    let (el, ev) = render_channel_strip(
        ui,
        t,
        StripSpec {
            strip_id: strip_id.clone(),
            title_id: title_id.clone(),
            vol_id: vol_id.clone(),
            name: strip.name.clone(),
            kind: kind_label(strip.kind),
            badge,
            color: Some(part_color(part)),
            selected,
            width: lay.strip_w,
            full_h: lay.full_strip_h(),
            meter_w: lay.meter_w,
            fx_h,
            fader_h,
            editable,
            mono: is_mono,
            show_db_scale: false,
            volume_db: f64::from(strip.volume_db),
            levels: Some([l as f32, r as f32]),
            fx_bay,
            pan: PanSlot::Editable {
                id: pan_id.clone(),
                value: f64::from(strip.pan),
            },
            sm: SmSlot::Toggles {
                solo_id: solo_id.clone(),
                mute_id: mute_id.clone(),
                solo_tip: "Solo bus",
                mute_tip: "Mute bus",
                solo: strip.solo,
                mute: strip.mute,
                enabled: editable,
            },
            mode: Some(ModeSlot {
                id: mode_id.clone(),
                mono: is_mono,
                editable,
                mono_tip: "Mono (0.5·(L+R) pre-rack). Click for Stereo.",
                stereo_tip: "Stereo. Click for Mono.",
            }),
            route_el,
            trailing_seam,
        },
        overlays,
    );

    let mut wants_exclusive = false;
    if let Some(bus) = bus_id {
        if let Some(db_v) = ev.volume {
            strip.volume_db = db_v as f32;
            out.push(Action::BusVolume {
                part,
                bus,
                db: db_v,
            });
        }
        if let Some(pan) = ev.pan {
            strip.pan = pan as f32;
            out.push(Action::BusPan { part, bus, pan });
        }
        if ev.mute_hit {
            strip.mute = !strip.mute;
            out.push(Action::BusMute {
                part,
                bus,
                mute: strip.mute,
            });
        }
        if ev.solo_hit {
            if ui.mods().alt {
                wants_exclusive = true;
            } else {
                strip.solo = !strip.solo;
                out.push(Action::BusSolo {
                    part,
                    bus,
                    solo: strip.solo,
                });
            }
        }
        if ev.mode_hit {
            let mode = flip_mode(&mut strip.mode);
            out.push(Action::BusMode {
                part,
                bus,
                mono: mode == ChannelMode::Mono,
            });
        }
    }

    let has_editable_fx =
        strip.rack.is_some() && strip.inserts.iter().any(|i| !i.empty && i.rack.is_none());
    match run_strip_ctx(
        ui,
        t,
        menu,
        &ctx_id,
        &[
            &strip_id, &title_id, &pan_id, &vol_id, &solo_id, &mute_id, &ro_id, &out_id, &mode_id,
        ],
        || {
            let mut items = Vec::new();
            if editable {
                items.push(item(
                    if is_mono {
                        "Switch to Stereo"
                    } else {
                        "Switch to Mono"
                    },
                    StripOp::ToggleMode,
                ));
                push_stem_ops(&mut items, stems > 1);
                items.extend([
                    item("Reset fader (0.0 dB)", StripOp::ResetFader),
                    item("Reset pan (Center)", StripOp::ResetPan),
                ]);
            }
            if has_editable_fx {
                items.push(item("Clear strip inserts", StripOp::ClearInserts));
            }
            items
        },
        overlays,
    ) {
        Some(StripOp::ToggleMode) if let Some(bus) = bus_id => {
            let mode = flip_mode(&mut strip.mode);
            out.push(Action::BusMode {
                part,
                bus,
                mono: mode == ChannelMode::Mono,
            });
        }
        Some(StripOp::AutoAssign { skip_aux }) => {
            out.push(Action::BusAutoAssign { part, skip_aux })
        }
        Some(StripOp::ResetOutputs) => out.push(Action::BusResetOutputs { part }),
        Some(StripOp::ResetFader) if let Some(bus) = bus_id => {
            strip.volume_db = 0.0;
            out.push(Action::BusVolume { part, bus, db: 0.0 });
        }
        Some(StripOp::ResetPan) if let Some(bus) = bus_id => {
            strip.pan = 0.0;
            out.push(Action::BusPan {
                part,
                bus,
                pan: 0.0,
            });
        }
        Some(StripOp::ClearInserts) if let Some(rack) = strip.rack => {
            let empty_ty = kinds.iter().find(|k| k.empty).map(|k| k.ty);
            for slot in strip
                .inserts
                .iter()
                .filter(|i| !i.empty && i.rack.is_none())
                .map(|i| i.slot)
            {
                out.push(Action::SlotSwap {
                    part,
                    rack,
                    slot,
                    ty: empty_ty,
                });
            }
            if matches!(*open_fx, Some(OpenFx::Patch { part: p, rack: r, .. }) if p == part && r == rack)
            {
                *open_fx = None;
            }
        }
        _ => {}
    }
    (el, wants_exclusive)
}

/// Rack-level stereo console channel strip (`Ch 1`..`Ch 16`).
#[allow(clippy::too_many_arguments)]
pub(super) fn console_channel(
    ui: &mut Ui,
    t: &Tokens,
    app: &mut App,
    idx: usize,
    lay: Layout,
    trailing_seam: bool,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let ch_u8 = idx as u8;
    let target = ConsoleTarget::Channel(ch_u8);
    let prefix = format!("mix-ch-{idx}");
    let id = |w: &str| format!("{prefix}-{w}");
    let (strip_id, title_id, pan_id, vol_id) = (id("strip"), id("title"), id("pan"), id("volume"));
    let (solo_id, mute_id, route_id, mode_id, rm_id, ctx_id) = (
        id("solo"),
        id("mute"),
        id("route"),
        id("mode"),
        id("remove"),
        id("ctx"),
    );
    let [l, r] = app.channel_levels.get(idx).copied().unwrap_or_default();
    let Some(ch) = app.console.channels.get_mut(idx) else {
        return spacer();
    };
    let is_mono = ch.mode == ChannelMode::Mono;

    let badge = (idx > 0).then(|| {
        let hov = ui.hovered(&rm_id);
        if activated(ui, &rm_id) {
            ch.visible = false;
            close_console_fx(&mut app.view.open_fx, target);
            out.push(Action::ConsoleRemoveChannel(ch_u8));
        }
        let cross = label(t, "\u{d7}")
            .ty(Type::Caption)
            .tone(if hov { Tone::Ink } else { Tone::Dim })
            .el()
            .centered();
        let bx = stack![cross].w(ROW_H).h(ROW_H);
        let btn = if hov {
            ui::region(t, Plane::Control, bx)
        } else {
            bx
        };
        btn.w(ROW_H)
            .h(ROW_H)
            .cursor(Cursor::Pointer)
            .control(a11y_button(format!("Remove {}", ch.name)))
            .tip("Remove mixer channel")
            .shrink(0)
            .id(rm_id)
    });

    let (fx_h, fader_h) = lay.fx_and_fader();
    let fx_bay = fx_bay::console_effects(
        ui,
        t,
        &mut app.view.menu,
        &mut app.view.open_fx,
        target,
        &prefix,
        ch,
        &app.console.kinds,
        fx_h,
        overlays,
        out,
    );

    let route_lbl = if idx == 0 || ch.route == ChannelRoute::Master {
        "Master".to_owned()
    } else {
        format!("st.{}", idx + 1)
    };
    let route_el = if idx == 0 {
        tipped(
            strip_chip(t, route_lbl, false, true).grow(1).min_w(0),
            route_id.clone(),
            "Channel 1 feeds the Master bus (st.1)",
        )
    } else {
        let hov = ui.hovered(&route_id);
        if activated(ui, &route_id) {
            let route = flip_route(&mut ch.route);
            out.push(Action::ConsoleRoute {
                channel: ch_u8,
                route,
            });
        }
        strip_chip(t, route_lbl, hov, true)
            .grow(1)
            .min_w(0)
            .cursor(Cursor::Pointer)
            .control(a11y_button(format!("Route {}", ch.name)))
            .tip(match ch.route {
                ChannelRoute::Master => {
                    "Routed to Master bus. Click to switch to Direct DAW output."
                }
                ChannelRoute::Direct => {
                    "Direct DAW output (bypasses Master fader/meter). Click to route to Master."
                }
            })
            .id(route_id.clone())
    };

    let selected = mixer_selected(ui, &title_id, &strip_id);
    let (el, ev) = render_channel_strip(
        ui,
        t,
        StripSpec {
            strip_id: strip_id.clone(),
            title_id: title_id.clone(),
            vol_id: vol_id.clone(),
            name: ch.name.clone(),
            kind: "Channel",
            badge,
            color: None,
            selected,
            width: lay.strip_w,
            full_h: lay.full_strip_h(),
            meter_w: lay.meter_w,
            fx_h,
            fader_h,
            editable: true,
            mono: is_mono,
            show_db_scale: false,
            volume_db: f64::from(ch.volume_db),
            levels: Some([l as f32, r as f32]),
            fx_bay,
            pan: PanSlot::Editable {
                id: pan_id.clone(),
                value: f64::from(ch.pan),
            },
            sm: SmSlot::Toggles {
                solo_id: solo_id.clone(),
                mute_id: mute_id.clone(),
                solo_tip: "Solo channel",
                mute_tip: "Mute channel",
                solo: ch.solo,
                mute: ch.mute,
                enabled: true,
            },
            mode: Some(ModeSlot {
                id: mode_id.clone(),
                mono: is_mono,
                editable: true,
                mono_tip: "Mono (0.5·(L+R) pre-FX). Click for Stereo.",
                stereo_tip: "Stereo. Click for Mono.",
            }),
            route_el,
            trailing_seam,
        },
        overlays,
    );
    if let Some(db_v) = ev.volume {
        ch.volume_db = db_v as f32;
        out.push(Action::ConsoleVolume {
            channel: ch_u8,
            db: db_v,
        });
    }
    if let Some(pan) = ev.pan {
        ch.pan = pan as f32;
        out.push(Action::ConsolePan {
            channel: ch_u8,
            pan,
        });
    }
    if ev.mute_hit {
        ch.mute = !ch.mute;
        out.push(Action::ConsoleMute {
            channel: ch_u8,
            mute: ch.mute,
        });
    }
    if ev.mode_hit {
        let mode = flip_mode(&mut ch.mode);
        out.push(Action::ConsoleMode {
            channel: ch_u8,
            mode,
        });
    }
    if ev.solo_hit {
        if ui.mods().alt {
            apply_exclusive_solo(
                &mut app.console.channels,
                idx,
                |c| c.visible,
                |c| c.solo,
                |i, c, next| {
                    c.solo = next;
                    out.push(Action::ConsoleSolo {
                        channel: i as u8,
                        solo: next,
                    });
                },
            );
        } else if let Some(c) = app.console.channels.get_mut(idx) {
            c.solo = !c.solo;
            out.push(Action::ConsoleSolo {
                channel: ch_u8,
                solo: c.solo,
            });
        }
    }

    let cur_route = app
        .console
        .channels
        .get(idx)
        .map_or(ChannelRoute::Master, |c| c.route);
    let pick = run_strip_ctx(
        ui,
        t,
        &mut app.view.menu,
        &ctx_id,
        &[
            &strip_id, &title_id, &pan_id, &vol_id, &solo_id, &mute_id, &route_id, &mode_id,
        ],
        || {
            let mut items = vec![item(
                if is_mono {
                    "Switch to Stereo"
                } else {
                    "Switch to Mono"
                },
                StripOp::ToggleMode,
            )];
            if idx > 0 {
                items.push(item(
                    if cur_route == ChannelRoute::Master {
                        "Route Direct to DAW"
                    } else {
                        "Route to Master bus"
                    },
                    StripOp::ToggleRoute,
                ));
            }
            items.extend([
                item("Reset fader (0.0 dB)", StripOp::ResetFader),
                item("Reset pan (Center)", StripOp::ResetPan),
                item("Clear inserts", StripOp::ClearInserts),
            ]);
            if idx > 0 {
                items.push(item("Remove channel", StripOp::Remove));
            }
            items
        },
        overlays,
    );
    if let Some(op) = pick
        && let Some(ch) = app.console.channels.get_mut(idx)
    {
        match op {
            StripOp::ToggleMode => {
                let mode = flip_mode(&mut ch.mode);
                out.push(Action::ConsoleMode {
                    channel: ch_u8,
                    mode,
                });
            }
            StripOp::ToggleRoute => {
                let route = flip_route(&mut ch.route);
                out.push(Action::ConsoleRoute {
                    channel: ch_u8,
                    route,
                });
            }
            StripOp::ResetFader => {
                ch.volume_db = 0.0;
                out.push(Action::ConsoleVolume {
                    channel: ch_u8,
                    db: 0.0,
                });
            }
            StripOp::ResetPan => {
                ch.pan = 0.0;
                out.push(Action::ConsolePan {
                    channel: ch_u8,
                    pan: 0.0,
                });
            }
            StripOp::ClearInserts => clear_console_inserts(target, ch, &mut app.view.open_fx, out),
            StripOp::Remove => {
                ch.visible = false;
                close_console_fx(&mut app.view.open_fx, target);
                out.push(Action::ConsoleRemoveChannel(ch_u8));
            }
            _ => {}
        }
    }
    el
}

#[cfg(test)]
mod tests {
    use kontra_design::Look;
    use morf_kit::testing::{Bench, centre};

    use super::*;

    #[test]
    fn a_strip_outside_the_mixer_reports_its_header_and_never_selects_itself() {
        let t = Look::GRAPHITE.kit();
        let mut bench = Bench::new((200.0, 400.0));
        Look::GRAPHITE.sync(&mut bench.ui);
        for selected in [Some(false), None] {
            let mut hits = 0;
            let mut build = |ui: &mut Ui| {
                let spec = StripSpec {
                    selected,
                    fx_bay: fx_summary(&t, &[("Filter", false), ("Delay", true)]),
                    route_el: output_label(&t, "Main"),
                    ..StripSpec::channel("bus-0", "Strings", "Bus", 360.0)
                };
                let (el, ev) = render_channel_strip(ui, &t, spec, &mut Vec::new());
                hits += usize::from(ev.head_hit);
                row([el]).align(Align::Start)
            };
            for _ in 0..2 {
                bench.frame(Input::default(), &mut build);
            }
            assert!((bench.rect("bus-0-strip").h - 360.0).abs() < 0.01);
            let head = centre(bench.rect("bus-0-title"));
            bench.click(head, &mut build);
            assert_eq!(hits, usize::from(selected.is_some()), "{selected:?}");
            let picked = bench.ui.local::<Option<String>>("mixer-selected-strip");
            assert_eq!(*picked, None, "the mixer's selection is its own");
        }
    }
}
