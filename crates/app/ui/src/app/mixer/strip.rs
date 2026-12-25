//! ONE unified MORF 2 channel strip supporting Master, Part, Bus/Aux/Rack, and Console channels.

use std::ops::RangeInclusive;

use kontra_design::{WEIGHT_SEMIBOLD, a11y_button, activated};
use kontra_protocol::mixer::{
    ChannelMode, ChannelRoute, ConsoleChannel, ConsoleTarget, MixerStrip, SlotChoice, StripKind,
};
use morf::prelude::*;
use morf_kit::container::{cells, strip_nowrap};
use morf_kit::value::Value;
use morf_kit::{Tone, Type, label};
use morf_kit_controls::{ToggleStyle, fader_meter, pan_bar, toggle};
use morf_kit_overlay::{MenuItem, item};

use super::super::rack::outputs;
use super::super::{Action, App, OpenFx, db};
use super::{
    Layout, StripStyle, centered_row, col_notch, db_scale_rail, fx_bay, live_db_badge, micro_label,
    mixer_tokens, mode_dots, run_action_menu, secondary_hit, tipped,
};
use crate::kit::{self, Icon};
use crate::meter;
use crate::theme::{
    HAIR, MICRO, MIXER_CHILD_STEP, MIXER_HEADER_H, MIXER_LED_BOX_W, MIXER_MODE_BTN_W, MIXER_PAN_H,
    MIXER_ROUTE_H, MIXER_SM_H, MIXER_VLABEL_W, NOTCH, TIGHT, ink, secondary,
};

#[derive(Clone, Copy, Default)]
struct ClipLatch {
    left: bool,
    right: bool,
}

/// Unified [`morf_kit::value::Value`] adapter for mixer faders, pans, and send bars.
/// For dB faders (`-60..=+12 dB`), linear interpolation over `MIXER_METER_FLOOR_DB..=MIXER_METER_CEIL_DB`
/// matches [`meter::MIXER_DB_SCALE`] identically.
pub(super) struct MixerValue<'a> {
    id: &'a str,
    name: &'a str,
    slot: &'a mut f64,
    lo: f64,
    hi: f64,
    default: f64,
    bipolar: bool,
    readout: String,
    changed: bool,
}

impl<'a> MixerValue<'a> {
    pub(super) fn linear(
        id: &'a str,
        name: &'a str,
        slot: &'a mut f64,
        range: RangeInclusive<f64>,
        default: f64,
        readout: String,
    ) -> Self {
        let (lo, hi) = (*range.start(), *range.end());
        Self {
            id,
            name,
            slot,
            lo,
            hi,
            default,
            bipolar: lo < 0.0 && hi > 0.0 && (lo + hi).abs() < 1e-6,
            readout,
            changed: false,
        }
    }

    pub(super) const fn changed(&self) -> bool {
        self.changed
    }

    fn to_norm(&self, v: f64) -> f64 {
        ((v - self.lo) / (self.hi - self.lo).max(f64::EPSILON)).clamp(0.0, 1.0)
    }
}

impl Value for MixerValue<'_> {
    fn id(&self) -> String {
        self.id.to_owned()
    }
    fn name(&self) -> String {
        self.name.to_owned()
    }
    fn norm(&self) -> f64 {
        self.to_norm(*self.slot)
    }
    fn default_norm(&self) -> f64 {
        self.to_norm(self.default)
    }
    fn bipolar(&self) -> bool {
        self.bipolar
    }
    fn text(&self) -> String {
        self.readout.clone()
    }
    fn begin(&mut self) {}
    fn set(&mut self, n: f64) {
        let next = self.lo + n.clamp(0.0, 1.0) * (self.hi - self.lo);
        if (*self.slot - next).abs() > 1e-6 {
            *self.slot = next;
            self.changed = true;
        }
    }
    fn end(&mut self) {}
}

struct LatchVal<'a> {
    id: &'a str,
    name: &'a str,
    on: bool,
    hit: bool,
}

impl Value for LatchVal<'_> {
    fn id(&self) -> String {
        self.id.to_owned()
    }
    fn name(&self) -> String {
        self.name.to_owned()
    }
    fn norm(&self) -> f64 {
        if self.on { 1.0 } else { 0.0 }
    }
    fn steps(&self) -> usize {
        1
    }
    fn text(&self) -> String {
        if self.on { "On" } else { "Off" }.to_owned()
    }
    fn begin(&mut self) {}
    fn set(&mut self, n: f64) {
        if (n >= 0.5) != self.on {
            self.hit = true;
        }
    }
    fn end(&mut self) {}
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

enum PanSlot {
    Editable { id: String, value: f64 },
    Static(&'static str),
}

enum SmSlot {
    Toggles {
        solo_id: String,
        mute_id: String,
        solo_tip: &'static str,
        mute_tip: &'static str,
        solo: bool,
        mute: bool,
    },
    ReadOnly {
        id: String,
        reason: String,
    },
    MasterBadge,
}

struct ModeSlot {
    id: String,
    mono: bool,
    editable: bool,
    mono_tip: &'static str,
    stereo_tip: &'static str,
}

struct StripSpec {
    strip_id: String,
    title_id: String,
    vol_id: String,
    name: String,
    width: f32,
    meter_w: f32,
    fader_h: f32,
    style: StripStyle,
    step_down: bool,
    editable: bool,
    mono: bool,
    show_db_scale: bool,
    volume_db: f64,
    levels: [f32; 2],
    header: Option<El>,
    fx_bay: El,
    pan: PanSlot,
    sm: SmSlot,
    mode: Option<ModeSlot>,
    route_el: El,
}

#[derive(Default)]
struct StripEvents {
    volume: Option<f64>,
    pan: Option<f64>,
    solo_hit: bool,
    mute_hit: bool,
    mode_hit: bool,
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

fn render_channel_strip(ui: &mut Ui, spec: StripSpec, overlays: &mut Vec<El>) -> (El, StripEvents) {
    let mut ev = StripEvents::default();
    let (t_hair, t_notch) = (mixer_tokens(HAIR), mixer_tokens(NOTCH));

    let pan_el = match spec.pan {
        PanSlot::Editable { id, mut value } => {
            let readout = if value.abs() < 0.01 {
                "C".to_owned()
            } else if value < 0.0 {
                format!("L{:.0}", (-value * 100.0).round())
            } else {
                format!("R{:.0}", (value * 100.0).round())
            };
            let mut dummy = value;
            let slot = if spec.editable {
                &mut value
            } else {
                &mut dummy
            };
            let mut v = MixerValue::linear(&id, "Pan", slot, -1.0..=1.0, 0.0, readout.clone());
            let el = pan_bar(ui, &t_hair, &mut v)
                .el()
                .size((spec.width - NOTCH * 2.0).max(MIXER_VLABEL_W), MIXER_PAN_H)
                .cursor(if spec.editable {
                    Cursor::EwResize
                } else {
                    Cursor::Default
                })
                .tip(format!("Pan {readout} · double-click to centre"))
                .shrink(0);
            if spec.editable && v.changed() {
                ev.pan = Some(value);
            }
            el
        }
        PanSlot::Static(txt) => centered_row(micro_label(txt, false, false), MIXER_PAN_H).shrink(0),
    };

    let clip_id = format!("{}-clip", spec.vol_id);
    let clear_hit = activated(ui, &clip_id);
    let latch = {
        let st = ui.local::<ClipLatch>(&clip_id);
        if clear_hit {
            *st = ClipLatch::default();
        }
        if spec.mono {
            if spec.levels[0].max(spec.levels[1]) > 1.0 {
                *st = ClipLatch {
                    left: true,
                    right: true,
                };
            }
        } else {
            st.left |= spec.levels[0] > 1.0;
            st.right |= spec.levels[1] > 1.0;
        }
        *st
    };
    let peaks = if spec.mono {
        let n = meter::peak_to_norm(f64::from(spec.levels[0].max(spec.levels[1]))) as f32;
        [n, n]
    } else {
        spec.levels
            .map(|p| meter::peak_to_norm(f64::from(p)) as f32)
    };
    let ticks = [-48.0, -24.0, -12.0, -6.0].map(|d| meter::db_to_norm(d) as f32);
    let mut vol_val = spec.volume_db;
    let mut dummy_vol = vol_val;
    let readout = db(vol_val);
    let vol_slot = if spec.editable {
        &mut vol_val
    } else {
        &mut dummy_vol
    };
    let mut fv = MixerValue::linear(
        &spec.vol_id,
        &spec.name,
        vol_slot,
        meter::MIXER_METER_FLOOR_DB..=meter::MIXER_METER_CEIL_DB,
        0.0,
        readout.clone(),
    );
    let fader_core = fader_meter(ui, &t_hair, &mut fv, peaks)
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
    if spec.editable && fv.changed() {
        ev.volume = Some(vol_val);
    }
    let fader_el = if latch.left || latch.right {
        let clear = block(spec.meter_w, MIXER_LED_BOX_W)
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
        overlays.push(live_db_badge(&spec.vol_id, &db(vol_val)));
    }

    let title_el = tipped(
        kit::vertical_label_centered(&spec.name, !spec.editable)
            .w(MIXER_VLABEL_W)
            .h(spec.fader_h)
            .shrink(0),
        spec.title_id,
        spec.name,
    );
    let meter_row = if spec.show_db_scale {
        cells(&t_notch, [title_el, db_scale_rail(spec.fader_h), fader_el])
    } else {
        cells(&t_notch, [title_el, fader_el])
    }
    .justify(Justify::Center)
    .w(Len::Pct(100.))
    .h(spec.fader_h)
    .shrink(0);

    let sm_row = match spec.sm {
        SmSlot::Toggles {
            solo_id,
            mute_id,
            solo_tip,
            mute_tip,
            solo,
            mute,
        } => {
            let mut btn = |id: &str, g: &str, tip: &str, on: bool, tone: Tone| {
                let mut lv = LatchVal {
                    id,
                    name: tip,
                    on,
                    hit: false,
                };
                let el = toggle(ui, &t_hair, &mut lv)
                    .label(g)
                    .compact()
                    .style(ToggleStyle::latch(tone))
                    .w(Len::Pct(100.))
                    .el()
                    .h(MIXER_SM_H)
                    .grow(1)
                    .min_w(0)
                    .tip(tip);
                (el, lv.hit)
            };
            let (s_el, s_hit) = btn(&solo_id, "S", solo_tip, solo, Tone::Accent);
            let (m_el, m_hit) = btn(&mute_id, "M", mute_tip, mute, Tone::Danger);
            ev.solo_hit = s_hit;
            ev.mute_hit = m_hit;
            cells(&t_notch, [s_el, m_el])
                .w(Len::Pct(100.))
                .h(MIXER_SM_H)
                .shrink(0)
        }
        SmSlot::ReadOnly { id, reason } => tipped(
            spec.style
                .ctrl_chip("Fixed", MIXER_SM_H, false, false)
                .w(Len::Pct(100.))
                .shrink(0),
            id,
            reason,
        ),
        SmSlot::MasterBadge => {
            let badge = label(&t_hair, "MASTER")
                .ty(Type::Micro)
                .tone(Tone::Ink)
                .weight(WEIGHT_SEMIBOLD)
                .el()
                .lines(1);
            spec.style
                .wrap_ctrl(centered_row(badge, MIXER_SM_H), false)
                .w(Len::Pct(100.))
                .h(MIXER_SM_H)
                .shrink(0)
        }
    };

    let route_row = match spec.mode {
        Some(m) => {
            let hov = m.editable && ui.hovered(&m.id);
            if m.editable && activated(ui, &m.id) {
                ev.mode_hit = true;
            }
            let dots = mode_dots(if ev.mode_hit { !m.mono } else { m.mono }, hov).centered();
            let btn = spec
                .style
                .wrap_ctrl(stack![dots].w(MIXER_MODE_BTN_W).h(MIXER_ROUTE_H), hov)
                .w(MIXER_MODE_BTN_W)
                .h(MIXER_ROUTE_H)
                .when(m.editable, |e| {
                    e.control(a11y_button(if m.mono {
                        "Switch to stereo"
                    } else {
                        "Switch to mono"
                    }))
                    .tip(if m.mono { m.mono_tip } else { m.stereo_tip })
                })
                .shrink(0)
                .id(m.id);
            cells(&t_notch, [btn, spec.route_el])
                .w(Len::Pct(100.))
                .h(MIXER_ROUTE_H)
                .shrink(0)
        }
        None => row![spec.route_el]
            .align(Align::Center)
            .w(Len::Pct(100.))
            .h(MIXER_ROUTE_H)
            .shrink(0),
    };

    let mut rows = Vec::with_capacity(6);
    if let Some(h) = spec.header {
        rows.push(h);
    }
    rows.extend([spec.fx_bay, pan_el, meter_row, sm_row, route_row]);
    let card = spec
        .style
        .wrap_strip(col_notch(rows), spec.width, spec.strip_id);
    let el = if spec.step_down {
        col![block(spec.width, MIXER_CHILD_STEP + NOTCH).shrink(0), card]
            .align(Align::Stretch)
            .shrink(0)
    } else {
        card
    };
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
    menu: &mut Option<String>,
    ctx_id: &str,
    hit_ids: &[&str],
    items: impl FnOnce() -> Vec<MenuItem<StripOp>>,
    overlays: &mut Vec<El>,
) -> Option<StripOp> {
    let (m_el, pick) = run_action_menu(ui, menu, ctx_id, secondary_hit(ui, hit_ids), items);
    if let Some(m) = m_el {
        overlays.push(m);
    }
    pick
}

/// Pinned Master channel strip with calibrated `-60..=+12 dB` tick rail and Master FX bay.
pub(super) fn master_channel(
    ui: &mut Ui,
    app: &mut App,
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let style = StripStyle::neutral();
    let (fx_h, fader_h) = lay.fx_and_fader();
    let fx_bay = fx_bay::console_effects(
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
    let levels = if app.master_level[0] > 0.0 || app.master_level[1] > 0.0 {
        [app.master_level[0] as f32, app.master_level[1] as f32]
    } else {
        [app.level as f32; 2]
    };
    let header = strip_nowrap(
        &mixer_tokens(NOTCH),
        [mode_dots(false, false), micro_label("OUT", false, false)],
    )
    .justify(Justify::Center)
    .w(Len::Pct(100.))
    .h(MIXER_HEADER_H)
    .shrink(0);

    let (el, ev) = render_channel_strip(
        ui,
        StripSpec {
            strip_id: "mix-master".to_owned(),
            title_id: "mix-master-title".to_owned(),
            vol_id: "mix-master-volume".to_owned(),
            name: "Master".to_owned(),
            width: lay.master_w,
            meter_w: lay.strip_meter_w,
            fader_h,
            style,
            step_down: false,
            editable: true,
            mono: false,
            show_db_scale: true,
            volume_db: app.master,
            levels,
            header: Some(header),
            fx_bay,
            pan: PanSlot::Static("L  ·  R"),
            sm: SmSlot::MasterBadge,
            mode: None,
            route_el: style.ctrl_chip("1–2", MIXER_ROUTE_H, false, true).grow(1),
        },
        overlays,
    );
    if let Some(v) = ev.volume {
        app.master = v;
        out.push(Action::Master(v));
    }
    match run_strip_ctx(
        ui,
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
pub(super) fn part_channel(
    ui: &mut Ui,
    app: &mut App,
    n: usize,
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let id = |w: &str| format!("mix-{n}-{w}");
    let style = StripStyle::patch_parent(n);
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
        style
            .ctrl_chip(out_lbl, MIXER_ROUTE_H, ui.hovered(&out_id), true)
            .grow(1)
            .min_w(0)
            .control(a11y_button("Output")),
        out_id.clone(),
        out_tip,
    );

    let Some(p) = app.parts.get_mut(n) else {
        return spacer();
    };
    let (strip_count, has_stems, expanded) = (p.mixer.len(), p.mixer.stems > 1, p.mixer_expanded);
    let header = if strip_count > 0 {
        if activated(ui, &expand_id) {
            p.mixer_expanded = !p.mixer_expanded;
        }
        let lit = expanded || ui.hovered(&expand_id);
        let arrow = kit::glyph(
            if expanded { Icon::Down } else { Icon::Right },
            MICRO,
            if lit { ink() } else { secondary() },
            false,
        );
        let inner = strip_nowrap(
            &mixer_tokens(HAIR),
            [arrow, micro_label(strip_count.to_string(), lit, true)],
        )
        .justify(Justify::Center)
        .h(MIXER_HEADER_H)
        .w(Len::Pct(100.));
        style
            .wrap_slot(inner, lit)
            .h(MIXER_HEADER_H)
            .w(Len::Pct(100.))
            .control(a11y_button("Expand patch mixer"))
            .tip(format!(
                "{} patch mixer ({strip_count} strips)",
                if expanded { "Collapse" } else { "Expand" }
            ))
            .shrink(0)
            .id(expand_id.clone())
    } else {
        block(Len::Pct(100.), MIXER_HEADER_H).shrink(0)
    };

    let (fx_h, fader_h) = lay.fx_and_fader();
    let [l, r] = p.level.first().copied().unwrap_or_default();
    let (el, ev) = render_channel_strip(
        ui,
        StripSpec {
            strip_id: strip_id.clone(),
            title_id: title_id.clone(),
            vol_id: vol_id.clone(),
            name: p.name.clone(),
            width: lay.parent_w,
            meter_w: lay.strip_meter_w,
            fader_h,
            style,
            step_down: false,
            editable: true,
            mono: false,
            show_db_scale: false,
            volume_db: p.volume,
            levels: [l as f32, r as f32],
            header: Some(header),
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
            },
            mode: None,
            route_el,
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

/// Stepped inline child strips belonging to part `n` (multi-mic stems, buses, auxes, racks).
pub(super) fn patch_tray(
    ui: &mut Ui,
    app: &mut App,
    n: usize,
    lay: Layout,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> Option<El> {
    let (menu, open_fx) = (&mut app.view.menu, &mut app.view.open_fx);
    let p = app.parts.get_mut(n)?;
    if !p.mixer_expanded || p.mixer.is_empty() {
        return None;
    }
    let (level, part_output, mixer) = (p.level.clone(), p.output.max(1), &mut p.mixer);
    let mut inner: Vec<El> = Vec::with_capacity(mixer.strips.len() * 2);
    let mut prev_kind: Option<StripKind> = None;
    let mut exclusive_idx: Option<usize> = None;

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
        let (el, excl) = bus_channel(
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
        );
        if excl {
            exclusive_idx = Some(idx);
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
        ui, menu, open_fx, part, &prefix, strip, kinds, style, fx_h, overlays, out,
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
    let route_face = style
        .ctrl_chip(
            route_lbl,
            MIXER_ROUTE_H,
            routable && ui.hovered(&out_id),
            true,
        )
        .grow(1)
        .min_w(0);
    let route_el = if routable
        && reachable > 1
        && let Some(bus) = bus_id
    {
        let (m_el, picked) = run_action_menu(ui, menu, &out_id, activated(ui, &out_id), || {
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
            route_face.control(a11y_button(format!("Output of {}", strip.name))),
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
    let sm = match &strip.read_only_reason {
        Some(reason) => SmSlot::ReadOnly {
            id: ro_id.clone(),
            reason: reason.clone(),
        },
        None => SmSlot::Toggles {
            solo_id: solo_id.clone(),
            mute_id: mute_id.clone(),
            solo_tip: "Solo bus",
            mute_tip: "Mute bus",
            solo: strip.solo,
            mute: strip.mute,
        },
    };
    let (el, ev) = render_channel_strip(
        ui,
        StripSpec {
            strip_id: strip_id.clone(),
            title_id: title_id.clone(),
            vol_id: vol_id.clone(),
            name: strip.name.clone(),
            width: lay.child_w,
            meter_w: lay.child_meter_w,
            fader_h,
            style,
            step_down: true,
            editable,
            mono: is_mono,
            show_db_scale: false,
            volume_db: f64::from(strip.volume_db),
            levels: [l as f32, r as f32],
            header: None,
            fx_bay,
            pan: PanSlot::Editable {
                id: pan_id.clone(),
                value: f64::from(strip.pan),
            },
            sm,
            mode: Some(ModeSlot {
                id: mode_id.clone(),
                mono: is_mono,
                editable,
                mono_tip: "Mono (0.5·(L+R) pre-rack). Click for Stereo.",
                stereo_tip: "Stereo. Click for Mono.",
            }),
            route_el,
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
pub(super) fn console_channel(
    ui: &mut Ui,
    app: &mut App,
    idx: usize,
    lay: Layout,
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
    let style = StripStyle::neutral();
    let [l, r] = app.channel_levels.get(idx).copied().unwrap_or_default();
    let Some(ch) = app.console.channels.get_mut(idx) else {
        return spacer();
    };
    let is_mono = ch.mode == ChannelMode::Mono;

    let header = if idx > 0 {
        let hov = ui.hovered(&rm_id);
        if activated(ui, &rm_id) {
            ch.visible = false;
            close_console_fx(&mut app.view.open_fx, target);
            out.push(Action::ConsoleRemoveChannel(ch_u8));
        }
        let cross = label(&mixer_tokens(HAIR), "\u{d7}")
            .ty(Type::Caption)
            .tone(if hov { Tone::Ink } else { Tone::Dim })
            .el()
            .centered();
        let bx = stack![cross].w(MIXER_HEADER_H).h(MIXER_HEADER_H);
        let rm = if hov { style.wrap_slot(bx, true) } else { bx }
            .w(MIXER_HEADER_H)
            .h(MIXER_HEADER_H)
            .control(a11y_button(format!("Remove {}", ch.name)))
            .tip("Remove mixer channel")
            .shrink(0)
            .id(rm_id);
        row![
            block(NOTCH, HAIR).shrink(0),
            micro_label(format!("{}", idx + 1), false, true),
            spacer(),
            rm
        ]
        .align(Align::Center)
        .w(Len::Pct(100.))
        .h(MIXER_HEADER_H)
        .shrink(0)
    } else {
        centered_row(micro_label("1", false, true), MIXER_HEADER_H).shrink(0)
    };

    let (fx_h, fader_h) = lay.fx_and_fader();
    let fx_bay = fx_bay::console_effects(
        ui,
        &mut app.view.menu,
        &mut app.view.open_fx,
        target,
        &prefix,
        ch,
        &app.console.kinds,
        style,
        fx_h,
        overlays,
        out,
    );

    let route_lbl = if idx == 0 || ch.route == ChannelRoute::Master {
        "Mstr".to_owned()
    } else {
        format!("st.{}", idx + 1)
    };
    let route_el = if idx == 0 {
        tipped(
            style
                .ctrl_chip(route_lbl, MIXER_ROUTE_H, false, true)
                .grow(1)
                .min_w(0),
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
        style
            .ctrl_chip(route_lbl, MIXER_ROUTE_H, hov, true)
            .grow(1)
            .min_w(0)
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

    let (el, ev) = render_channel_strip(
        ui,
        StripSpec {
            strip_id: strip_id.clone(),
            title_id: title_id.clone(),
            vol_id: vol_id.clone(),
            name: ch.name.clone(),
            width: lay.console_w,
            meter_w: lay.strip_meter_w,
            fader_h,
            style,
            step_down: false,
            editable: true,
            mono: is_mono,
            show_db_scale: false,
            volume_db: f64::from(ch.volume_db),
            levels: [l as f32, r as f32],
            header: Some(header),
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
            },
            mode: Some(ModeSlot {
                id: mode_id.clone(),
                mono: is_mono,
                editable: true,
                mono_tip: "Mono (0.5·(L+R) pre-FX). Click for Stereo.",
                stereo_tip: "Stereo. Click for Mono.",
            }),
            route_el,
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
