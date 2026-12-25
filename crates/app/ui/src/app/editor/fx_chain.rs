//! Effects and buses: a strip per group and bus over the rack of the picked one.
//!
//! - Channels: the one channel strip, for each group and each bus.
//! - Rack: flush slot tabs to pick, fill and reorder, then each loaded effect: its numbers beside a
//!   response computed from them.
//! - Inspector: the bus behind the selection, its insert slots and send levels.

use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use kontra_design::icons::Icon;
use kontra_design::ui::{
    self, ParamKind, Plane, PressTone, STRIP_CHROME, StripView, SwitchKind, TextSize, TextTone,
};
use kontra_design::{CONTROL, MARK, SPACE, TEXT, TIGHT, a11y_button};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorEffectSlot, EditorGroup, EditorParam, EditorRack,
    EditorSelection, EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::behavior::{Cx, Edit, Reorder, Target};
use morf_kit::container::strip_nowrap;
use morf_kit::{Ink, ModReach, ScalarValue, Tokens, Tone, activated, insertion_bar};
use morf_kit_controls::{fader_meter, pan_bar, power_toggle_btn};
use morf_kit_data::{BipolarMeter, bars, curve_filled, ruler};
use morf_kit_mod::{
    ModBadgeAction, ModDepthBadge, ModPolarity, format_depth_percent, mod_depth_badge,
};
use morf_kit_overlay::{MenuItem, MenuPlace, action_menu_at, heading, item, separator};

use super::super::Action;
use super::mapping_wave::{beside_thumb, columns, pairs};
use super::modulation::{CURVE_WASH, choice, framed_menu, plot, typed};
use super::widgets::{
    WorkbenchUiState, bus_color, drag_tx_id, emit_edit, format_pan, is_q, mod_ring_for_target,
    selected_group, source_slot, strongest_mod_route,
};
use crate::meter;

const DEFAULT_EFFECTS: [&str; 16] = [
    "LP Filter",
    "HP Filter",
    "BP Filter",
    "Ladder Filter",
    "Solid EQ",
    "Compressor",
    "Limiter",
    "Transient Master",
    "Tape Saturator",
    "Tube Amp",
    "Chorus",
    "Flanger",
    "Phaser",
    "Delay",
    "Convolution Reverb",
    "Stereo Modeler",
];

const OUT_LABELS: [&str; 16] = [
    "st.1", "st.2", "st.3", "st.4", "st.5", "st.6", "st.7", "st.8", "st.9", "st.10", "st.11",
    "st.12", "st.13", "st.14", "st.15", "st.16",
];

const CURVE_SAMPLES: usize = 240;
const METER_TICKS: [f64; 4] = [-48.0, -24.0, -12.0, -6.0];

/// The widths of a strip: every strip fits, or the name does. It has a line of effects and the
/// shortest fader.
const STRIP_W: [f32; 2] = [CONTROL * 3.0, CONTROL * 4.5];
const STRIP_H: f32 = STRIP_CHROME + CONTROL * 4.0 + READOUT;
/// The line of a fader's level.
const READOUT: f32 = TEXT + TIGHT;
/// The least width of a slot's tab: eight stand side by side in the smallest window.
const TAB_W: f32 = CONTROL * 2.5;
/// The rail of an effect's numbers, and how many it takes before they stand in a table instead.
const RAIL_W: f32 = CONTROL * 7.0;
const RAIL_ROWS: usize = 8;
/// The least height of a plot.
const PLOT_H: f32 = CONTROL * 4.0;
/// How much of a bypassed effect is left.
const BYPASSED: f32 = 0.62;

#[derive(Debug, Clone)]
enum FxMenuChoice {
    Insert(String),
    Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FxVisualKind {
    FilterEq,
    Dynamics,
    Waveshaper,
    Reverb,
    Delay,
    StereoImager,
    Modulation,
}

/// The FX & Buses tab.
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let channels = channels(ui, t, snap, part, selection, out);
    let scope = scope_row(ui, t, snap, part, selection, out);
    let rack = Rack {
        snap,
        part,
        prefix: format!("ed-{part}-fxc-rack"),
        rack: selection.active_rack,
        scope: EditScope::Rack {
            part: u8::try_from(part).unwrap_or(0),
            rack: selection.active_rack,
        },
        whole_page: true,
    };
    let rack = rack.show(ui, t, &mut selection.rack_fx_slot, state, out);

    let pane = ui
        .rect(format!("ed-{part}-main-scroll"))
        .map_or(CONTROL * 22.0, |r| r.h);
    let page = ui::down(t, [channels, scope, rack.grow(1.0)])
        .min_h(pane)
        .shrink(0);
    let page = ui::region(t, Plane::Stage, beside_thumb(t, page))
        .max_h(pane)
        .scroll_y()
        .id(format!("ed-{part}-fxc-scroll"))
        .flex(1.0)
        .min_w(0);

    let bus = match selection.active_rack {
        EditorRack::Bus(b) => Some(b),
        EditorRack::Group(g) => snap.groups.iter().find(|x| x.index == g).map(|x| x.bus),
        _ => None,
    };
    let bus = bus.or_else(|| snap.buses.first().map(|b| b.index));
    let inspector = bus.map(|bus| {
        bus_right_inspector(ui, t, snap, part, bus, selection, state, out)
            .w(CONTROL * 9.0)
            .shrink(0)
    });
    ui::across(t, [page].into_iter().chain(inspector))
}

/// The rack on show: its scope, whose it is, and the button that adds a bus.
fn scope_row(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    const SCOPES: [&str; 4] = ["Group", "Instrument", "Sends", "Main"];
    let mut at = match selection.active_rack {
        EditorRack::Group(_) => 0,
        EditorRack::Inserts => 1,
        EditorRack::Sends => 2,
        EditorRack::Main => 3,
        EditorRack::Bus(_) => SCOPES.len(),
    };
    let (scope, changed) = choice(ui, t, &format!("ed-{part}-fxc-scope"), &mut at, &SCOPES);
    if changed {
        let group = || selected_group(selection).or_else(|| snap.groups.first().map(|g| g.index));
        selection.active_rack = match at {
            0 => group().map_or(selection.active_rack, EditorRack::Group),
            1 => EditorRack::Inserts,
            2 => EditorRack::Sends,
            _ => EditorRack::Main,
        };
    }
    let name = match selection.active_rack {
        EditorRack::Group(g) => snap.groups.iter().find(|x| x.index == g).map(|x| &x.name),
        EditorRack::Bus(b) => snap.buses.iter().find(|x| x.index == b).map(|x| &x.name),
        EditorRack::Inserts | EditorRack::Sends | EditorRack::Main => None,
    };
    let id = format!("ed-{part}-fxc-bus-add");
    let add = ui::press(ui, t, id, None, "+ Bus", PressTone::Quiet);
    if add.changed {
        let name = format!("Bus {}", snap.buses.len() + 1);
        emit_edit(out, part, 0, EditOp::AddBus { name });
    }
    let name = name.map(|n| ui::text(t, n, TextSize::Body, TextTone::Primary).tip(n.clone()));
    let start = strip_nowrap(t, [scope.shrink(0)].into_iter().chain(name));
    ui::head(t, Plane::Panel, start, add.el)
}

/// The insert effects of one group, inside another view.
#[allow(clippy::too_many_arguments)]
pub(super) fn group_fx_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    grp: usize,
    selected_slot: &mut u8,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let rack = Rack {
        snap,
        part,
        prefix: format!("ed-{part}-sf-grpfx-{grp}"),
        rack: EditorRack::Group(grp),
        scope: EditScope::Group {
            part: u8::try_from(part).unwrap_or(0),
            group: grp,
        },
        whole_page: false,
    };
    rack.show(ui, t, selected_slot, state, out)
}

// --- Channels ---

/// What a strip shows of a group or a bus.
#[derive(Clone, Copy)]
enum Channel<'a> {
    Group(&'a EditorGroup),
    Bus(&'a EditorBus),
}

impl Channel<'_> {
    const fn rack(self) -> EditorRack {
        match self {
            Self::Group(g) => EditorRack::Group(g.index),
            Self::Bus(b) => EditorRack::Bus(b.index),
        }
    }

    fn scope(self, part: usize) -> EditScope {
        let part = u8::try_from(part).unwrap_or(0);
        match self {
            Self::Group(g) => EditScope::Group {
                part,
                group: g.index,
            },
            Self::Bus(b) => EditScope::Bus { part, bus: b.index },
        }
    }

    const fn mix(self, volume_db: f32, pan: f32) -> EditOp {
        match self {
            Self::Group(g) => EditOp::SetGroupGainPanTune {
                group: g.index,
                volume_db,
                pan,
                tune_semitones: g.tune_semitones,
            },
            Self::Bus(b) => EditOp::SetBusMix {
                bus: b.index,
                volume_db,
                pan,
            },
        }
    }

    const fn solo(self, solo: bool) -> EditOp {
        match self {
            Self::Group(g) => EditOp::SetGroupSolo {
                group: g.index,
                solo,
            },
            Self::Bus(b) => EditOp::SetBusSolo { bus: b.index, solo },
        }
    }

    const fn mute(self, muted: bool) -> EditOp {
        match self {
            Self::Group(g) => EditOp::SetGroupMute {
                group: g.index,
                muted,
            },
            Self::Bus(b) => EditOp::SetBusMute {
                bus: b.index,
                muted,
            },
        }
    }

    /// The level its meter shows: from the voices that play into it, there is no tap per channel.
    fn level(self, snap: &EditorSnapshot) -> f32 {
        let (voices, volume_db) = match self {
            Self::Group(g) if g.muted || g.purged => return 0.0,
            Self::Group(g) => (g.active_voices, g.volume_db),
            Self::Bus(b) if b.muted => return 0.0,
            Self::Bus(b) => {
                let feeds = |g: &&EditorGroup| g.bus == b.index && !g.muted;
                let voices = snap.groups.iter().filter(feeds);
                (voices.map(|g| g.active_voices).sum(), b.volume_db)
            }
        };
        if voices == 0 {
            return 0.0;
        }
        let share = (0.1_f32.mul_add(f32::from(voices.min(5)), 0.4)).min(0.94);
        share * meter::db_to_norm(f64::from(volume_db)) as f32
    }
}

/// The groups, then the buses they play into; each bank scrolls on its own.
fn channels(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let groups: Vec<_> = snap.groups.iter().map(Channel::Group).collect();
    let buses: Vec<_> = snap.buses.iter().map(Channel::Bus).collect();
    let count = (groups.len() + buses.len()).max(1) as f32;
    let room = ui
        .rect(format!("ed-{part}-fxc-scroll"))
        .map_or(0.0, |r| r.w - MARK);
    let [least, most] = STRIP_W;
    let strip_w = (room / count).floor().clamp(least, most);
    let mut banks = Vec::with_capacity(3);
    for (key, channels) in [("sig", groups), ("bus", buses)] {
        let mut strips = Vec::with_capacity(channels.len());
        for channel in channels {
            strips.push(channel_strip(ui, t, snap, part, channel, selection, out).w(strip_w));
        }
        if strips.is_empty() {
            continue;
        }
        if !banks.is_empty() {
            banks.push(row![].w(MARK).shrink(0));
        }
        // Each bank is as wide as its strips; where both do not fit, both give way alike.
        let wide = strip_w * strips.len() as f32;
        banks.push(
            row(strips)
                .align(Align::Stretch)
                .w(wide)
                .shrink(1.0)
                .min_w(least)
                .scroll_x()
                .id(format!("ed-{part}-fxc-{key}-bar")),
        );
    }
    row(banks).align(Align::Stretch).h(STRIP_H).shrink(0)
}

fn channel_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    channel: Channel,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let (key, kind, index, name, bus) = match channel {
        Channel::Group(g) => ("sig", "Group", g.index, g.name.as_str(), g.bus),
        Channel::Bus(b) => ("bus", "Bus", b.index, b.name.as_str(), b.index),
    };
    let (volume_db, pan, mut solo, mut muted, tx) = match channel {
        Channel::Group(g) => (g.volume_db, g.pan, g.solo, g.muted, 23),
        Channel::Bus(b) => (b.volume_db, b.pan, b.solo, b.muted, 24),
    };
    let id = |what: &str| format!("ed-{part}-fxc-{key}-{index}-{what}");
    let head_id = match channel {
        Channel::Group(_) => id("hdr"),
        Channel::Bus(_) => format!("ed-{part}-fxc-scope-bus-{index}"),
    };

    let effects: Vec<&EditorEffectSlot> = snap
        .effects
        .iter()
        .filter(|e| e.rack == channel.rack() && is_loaded(e))
        .collect();
    let shown = match effects.as_slice() {
        [] => "+".to_owned(),
        [one] => one.kind.clone(),
        [first, rest @ ..] => format!("{} +{}", first.kind, rest.len()),
    };
    let fx = ui::press(ui, t, id("fx"), None, &shown, PressTone::Quiet);
    let playing = effects.iter().filter(|e| !e.bypassed).count();
    let fx_tip = format!("{name}: {playing} of {} effects on", effects.len());
    if activated(ui, &head_id) || fx.changed {
        selection.active_rack = channel.rack();
        selection.scope = channel.scope(part);
    }

    let mut at = f64::from(pan);
    let mut v = ScalarValue::new(id("pan"), &mut at, -1.0..=1.0)
        .label(format!("{name} pan"))
        .default(0.0)
        .bipolar(true)
        .format(format_pan);
    let pan_el = pan_bar(ui, t, &mut v)
        .el()
        .tip(format!("Pan {}", format_pan(f64::from(pan))));
    drop(v);
    if at != f64::from(pan) {
        let op = channel.mix(volume_db, at as f32);
        emit_edit(out, part, drag_tx_id(part, tx, index, 1), op);
    }

    let (floor, ceil) = (meter::MIXER_METER_FLOOR_DB, meter::MIXER_METER_CEIL_DB);
    let mut level = f64::from(volume_db);
    let mut v = ScalarValue::new(id("vol"), &mut level, floor..=ceil)
        .label(format!("{name} level"))
        .default(0.0)
        .format(|v| format!("{v:+.1}"));
    let shown_level = channel.level(snap);
    let ticks = METER_TICKS.map(|d| meter::db_to_norm(d) as f32);
    let fader = fader_meter(ui, t, &mut v, [shown_level; 2])
        .zero_at(meter::db_to_norm(0.0) as f32)
        .ticks(&ticks)
        .cap_flush(true)
        .border(false)
        .el()
        .w(CONTROL)
        .h(Len::Fill);
    drop(v);
    if level != f64::from(volume_db) {
        let op = channel.mix(level as f32, pan);
        emit_edit(out, part, drag_tx_id(part, tx, index, 0), op);
    }
    let readout = row![ui::num(t, format!("{volume_db:+.1}"), "-60.0")]
        .center()
        .h(READOUT)
        .shrink(0);
    let fader = col![readout, row![fader].flex(1.0).min_h(0)].align(Align::Center);

    let s = ui::switch(ui, t, id("s"), SwitchKind::Solo, "Solo", &mut solo, true);
    if s.changed {
        emit_edit(out, part, 0, channel.solo(solo));
    }
    let m = ui::switch(ui, t, id("m"), SwitchKind::Mute, "Mute", &mut muted, true);
    if m.changed {
        emit_edit(out, part, 0, channel.mute(muted));
    }

    let route = match channel {
        Channel::Group(g) => bus_cycle(ui, t, snap, part, id("bus"), g, out),
        Channel::Bus(b) => {
            let out = format!("st.{}", u16::from(b.output) + 1);
            row![ui::text(t, out, TextSize::Caption, TextTone::Secondary)].center()
        }
    };
    ui::strip(
        t,
        StripView {
            id: &id("strip"),
            head_id: &head_id,
            name,
            kind,
            badge: None,
            color: Some(bus_color(bus)),
            selected: Some(selection.active_rack == channel.rack()),
            effects: (fx.el.tip(fx_tip), CONTROL),
            pan: pan_el,
            fader,
            solo: s.el,
            mute: m.el,
            route,
        },
    )
    .h(STRIP_H)
}

/// The bus a group plays into; a press moves it on to the next one.
fn bus_cycle(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    id: String,
    g: &EditorGroup,
    out: &mut Vec<Action>,
) -> El {
    let at = snap.buses.iter().position(|b| b.index == g.bus);
    let name = at
        .and_then(|i| snap.buses.get(i))
        .map_or("Main", |b| b.name.as_str());
    let press = ui::press(ui, t, id, None, name, PressTone::Quiet);
    if press.changed
        && let Some(next) = snap
            .buses
            .get((at.unwrap_or(0) + 1) % snap.buses.len().max(1))
    {
        let op = EditOp::SetGroupSource {
            group: g.index,
            keytrack: g.keytrack,
            speed: g.speed,
            bus: next.index,
        };
        emit_edit(out, part, 0, op);
    }
    press
        .el
        .h(Len::Fill)
        .tip(format!("Routed to {name}. Click for the next bus"))
}

// --- The rack: slot tabs, then the loaded effects ---

const fn is_loaded(e: &EditorEffectSlot) -> bool {
    !e.empty && !e.kind.is_empty()
}

struct Rack<'a> {
    snap: &'a EditorSnapshot,
    part: usize,
    prefix: String,
    rack: EditorRack,
    scope: EditScope,
    /// The rack has a page to fill: every effect shows, the picked one first and as high as it can.
    whole_page: bool,
}

impl Rack<'_> {
    fn edit(&self, op: EditOp, out: &mut Vec<Action>) {
        emit_edit(out, self.part, 0, op);
    }

    fn show(
        &self,
        ui: &mut Ui,
        t: &Tokens,
        picked: &mut u8,
        state: &mut WorkbenchUiState,
        out: &mut Vec<Action>,
    ) -> El {
        let mut effects: Vec<&EditorEffectSlot> = self
            .snap
            .effects
            .iter()
            .filter(|e| e.rack == self.rack)
            .collect();
        let slots = effects
            .iter()
            .map(|e| usize::from(e.slot) + 1)
            .fold(8, usize::max);
        effects.retain(|e| is_loaded(e));
        effects.sort_by_key(|e| e.slot);

        let tabs = self.tabs(ui, t, &effects, slots, picked, state, out);
        let now = *picked;
        let mut blocks = vec![tabs];
        if let Some(fx) = effects.iter().find(|e| e.slot == now) {
            blocks.push(self.module(ui, t, fx, slots, picked, out).grow(1.0));
        } else if self.whole_page {
            let hint = format!("Slot {} is empty: + adds an effect", now + 1);
            let hint = ui::text(t, hint, TextSize::Caption, TextTone::Secondary);
            let hint = row![hint].center().min_h(PLOT_H).grow(1.0);
            blocks.push(ui::region(t, Plane::Well, hint).grow(1.0));
        }
        if self.whole_page {
            let mut others = Vec::with_capacity(effects.len());
            for fx in effects.iter().filter(|e| e.slot != now) {
                others.push(self.module(ui, t, fx, slots, picked, out));
            }
            if !others.is_empty() {
                blocks.push(pairs(t, others).shrink(0));
            }
        }
        ui::down(t, blocks)
    }

    /// A tab per slot: a click picks it, a drag moves its effect, its button opens the list.
    #[allow(clippy::too_many_arguments)]
    fn tabs(
        &self,
        ui: &mut Ui,
        t: &Tokens,
        effects: &[&EditorEffectSlot],
        slots: usize,
        picked: &mut u8,
        state: &mut WorkbenchUiState,
        out: &mut Vec<Action>,
    ) -> El {
        let prefix = &self.prefix;
        let slot_ids: Vec<Id> = (0..slots)
            .map(|i| Id::from(format!("{prefix}-slot-{i}")))
            .collect();
        let reorder_id = Id::from(format!("{prefix}-reorder"));
        let mut cx = Cx::new(ui);
        let slot_rects = cx.rects(&slot_ids);
        let target = Target::new(reorder_id).handles(&slot_ids);
        let drag = cx.run(target, &Reorder::horizontal(&slot_rects), &mut ());
        for edit in drag.out {
            match edit {
                Edit::Begin { before } => state.fx_reorder_from = Some((self.scope, before)),
                Edit::Commit { before, after } => {
                    if before != after {
                        self.move_effect(before, after, picked, out);
                    }
                    state.fx_reorder_from = None;
                }
                Edit::Cancel { .. } => state.fx_reorder_from = None,
                Edit::Preview { .. } => {}
            }
        }
        let insertion = cx.state::<Reorder<'_>>(reorder_id).insertion();

        let mut tabs = Vec::with_capacity(slots);
        for (idx, slot_id) in slot_ids.iter().enumerate() {
            let slot = u8::try_from(idx).unwrap_or(u8::MAX);
            let fx = effects.iter().copied().find(|e| e.slot == slot);
            if activated(ui, *slot_id) {
                *picked = slot;
            }
            tabs.push(self.tab(ui, t, *slot_id, slot, fx, picked, state, out));
        }

        let scroll_id = format!("{prefix}-scroll");
        let bar = ui.rect(&scroll_id);
        let tabs = columns(ui, t, scroll_id, TAB_W, tabs);
        let tabs = ui::region(t, Plane::Panel, tabs).shrink(0);
        match (insertion, bar) {
            (Some(at), Some(bar)) => {
                let marker = insertion_bar(
                    t,
                    morf::prelude::Axis::X,
                    Ink::Tone(Tone::Accent),
                    bar,
                    &slot_rects,
                    at,
                    t.stroke.hairline,
                    0.16,
                    0.85,
                );
                stack![tabs, marker]
            }
            _ => tabs,
        }
    }

    fn move_effect(&self, from: usize, to: usize, picked: &mut u8, out: &mut Vec<Action>) {
        let (Ok(from), Ok(to)) = (u8::try_from(from), u8::try_from(to)) else {
            return;
        };
        let scope = self.scope;
        self.edit(EditOp::MoveEffect { scope, from, to }, out);
        *picked = to;
    }

    #[allow(clippy::too_many_arguments)]
    fn tab(
        &self,
        ui: &mut Ui,
        t: &Tokens,
        id: Id,
        slot: u8,
        fx: Option<&EditorEffectSlot>,
        picked: &mut u8,
        state: &mut WorkbenchUiState,
        out: &mut Vec<Action>,
    ) -> El {
        let scope = self.scope;
        let pick_id = format!("{}-pick-{slot}", self.prefix);
        let (icon, says) = if fx.is_some() {
            (Some(Icon::Down), "Change effect")
        } else {
            (None, "+")
        };
        let pick = ui::press(ui, t, &pick_id, icon, says, PressTone::Quiet);
        if pick.changed {
            *picked = slot;
            let same = state.fx_picker_target == Some((scope, slot));
            state.fx_picker_target = Some((scope, slot));
            state.fx_picker_open = !(same && state.fx_picker_open);
        }
        let menu = (state.fx_picker_target == Some((scope, slot))).then(|| {
            let mut open = state.fx_picker_open;
            let items = build_fx_menu_items(&self.snap.available_effects, fx.is_some());
            let place = MenuPlace::default().columns(3);
            let (menu, choice) =
                action_menu_at(ui, &ui::menu(t), &pick_id, place, &mut open, items);
            state.fx_picker_open = open;
            match choice {
                Some(FxMenuChoice::Insert(effect_kind)) => self.edit(
                    EditOp::InsertEffect {
                        scope,
                        slot,
                        effect_kind,
                    },
                    out,
                ),
                Some(FxMenuChoice::Clear) => self.edit(EditOp::RemoveEffect { scope, slot }, out),
                None => {}
            }
            framed_menu(t, menu, &pick_id)
        });

        let number = fact(t, &slot_name(self.rack, slot));
        let number = row![row![].w(TIGHT).shrink(0), number].flex(1.0).min_w(0);
        let first = row![number, pick.el].align(Align::Center).h(CONTROL);
        let (name, tone) = match fx {
            Some(fx) if !fx.bypassed => (fx.kind.as_str(), TextTone::Primary),
            Some(fx) => (fx.kind.as_str(), TextTone::Secondary),
            None => ("Empty", TextTone::Secondary),
        };
        let second = row![ui::text(t, name, TextSize::Body, tone)]
            .align(Align::Center)
            .pad((TIGHT, 0.0))
            .h(CONTROL - TIGHT);
        let plane = if *picked == slot {
            Plane::Control
        } else {
            Plane::Panel
        };
        let face = col![first, second].align(Align::Stretch);
        let tab = ui::region(t, plane, face)
            .w(Len::Fill)
            .id(id)
            .cursor(Cursor::Pointer)
            .control(a11y_button(format!("FX slot {}", slot + 1)))
            .when(fx.is_some(), |e| e.tip(name));
        match menu {
            Some(menu) => stack![tab, menu],
            None => tab,
        }
    }

    /// One effect: its name and actions, its numbers, and what they do.
    fn module(
        &self,
        ui: &mut Ui,
        t: &Tokens,
        fx: &EditorEffectSlot,
        slots: usize,
        picked: &mut u8,
        out: &mut Vec<Action>,
    ) -> El {
        let (prefix, scope, slot) = (&self.prefix, self.scope, fx.slot);
        let (byp, byp_hit) = power_toggle_btn(
            ui,
            t,
            format!("{prefix}-byp-{slot}"),
            format!(
                "{} {}",
                if fx.bypassed { "Enable" } else { "Bypass" },
                fx.kind
            ),
            !fx.bypassed,
        );
        if byp_hit {
            let op = EditOp::SetEffectBypass {
                scope,
                slot,
                bypassed: !fx.bypassed,
            };
            self.edit(op, out);
        }
        let mut action = |what: &str, icon: Icon, name: &str, tone: PressTone| {
            let id = format!("{prefix}-{what}-{slot}");
            ui::press(ui, t, id, Some(icon), name, tone)
        };
        let left = action("mv-l", Icon::Left, "Move left", PressTone::Quiet);
        let right = action("mv-r", Icon::Right, "Move right", PressTone::Quiet);
        let rem = action("rem", Icon::Close, "Remove effect", PressTone::Danger);
        let at = usize::from(slot);
        if left.changed && at > 0 {
            self.move_effect(at, at - 1, picked, out);
        }
        if right.changed && at + 1 < slots {
            self.move_effect(at, at + 1, picked, out);
        }
        if rem.changed {
            self.edit(EditOp::RemoveEffect { scope, slot }, out);
        }
        let tone = if fx.bypassed {
            TextTone::Secondary
        } else {
            TextTone::Primary
        };
        let name = ui::text(t, &fx.kind, TextSize::Body, tone);
        let number = fact(t, &slot_name(fx.rack, slot)).shrink(0);
        let head = ui::head(
            t,
            Plane::Panel,
            strip_nowrap(t, [number, name]),
            row![byp, left.el, right.el, rem.el].align(Align::Center),
        );

        let canvas = render_effect_visual(t, fx)
            .grow(1.0)
            .min_h(PLOT_H)
            .id(format!("{prefix}-plot-{slot}"));
        let params: Vec<El> = fx
            .params
            .iter()
            .map(|pm| self.param(ui, t, fx, pm, out))
            .collect();
        let params_id = format!("{prefix}-params-{slot}");
        let body = if params.is_empty() {
            ui::region(t, Plane::Well, canvas)
        } else if params.len() <= RAIL_ROWS {
            ui::rail(t, RAIL_W, ui::down(t, params).id(params_id), canvas).min_h(PLOT_H)
        } else {
            // An equaliser reads as a table: a band to a row, its frequency, gain and Q.
            let mut rows = Vec::new();
            let mut cells = params.into_iter().peekable();
            while cells.peek().is_some() {
                let line = cells.by_ref().take(3).map(|el| el.flex(1.0).min_w(0));
                rows.push(ui::across(t, line).shrink(0));
            }
            let table = ui::region(t, Plane::Panel, ui::down(t, rows)).shrink(0);
            let canvas = ui::region(t, Plane::Well, canvas).grow(1.0);
            ui::down(t, [canvas, table.id(params_id)])
        };
        let body = if fx.bypassed {
            body.opacity(BYPASSED)
        } else {
            body
        };
        ui::down(t, [head, body.grow(1.0)])
    }

    /// A box for a time, a frequency, a pitch or a ratio, and a bar for a level or an amount.
    fn param(
        &self,
        ui: &mut Ui,
        t: &Tokens,
        fx: &EditorEffectSlot,
        pm: &EditorParam,
        out: &mut Vec<Action>,
    ) -> El {
        let group = match fx.rack {
            EditorRack::Group(group) => Some(group),
            // Routes land on groups: a bus or instrument effect has none.
            _ => None,
        };
        let id = format!("{}-s-{}-p-{}", self.prefix, fx.slot, pm.id);
        let at = pm.norm;
        let readout = if pm.display.is_empty() {
            format!("{:.0}%", at * 100.0)
        } else {
            pm.display.clone()
        };
        let reach = group
            .and_then(|g| mod_ring_for_target(t, self.snap, g, &pm.name))
            .map(|(depth, color)| {
                let to = (at + depth).clamp(0.0, 1.0);
                ModReach::new(at.min(to), at.max(to)).with_color(color)
            });
        let kind = if is_spoken(&pm.name, &readout) {
            ParamKind::Box
        } else {
            ParamKind::Bar
        };
        // Only a percentage says where it is in its range, so only that can be typed.
        let percent = typed(&readout, 100.0)
            .is_some_and(|n| readout.ends_with('%') && (n - f64::from(at)).abs() < 0.01);
        let mut value = f64::from(at);
        let mut v = ScalarValue::new(&id, &mut value, 0.0..=1.0)
            .label(pm.name.clone())
            .default(f64::from(pm.default_norm))
            .format_with(move |_| readout.clone());
        v = if percent {
            v.parse(|s| typed(s, 100.0))
        } else {
            v.no_parse()
        };
        let cell = ui::param(ui, t, kind, &mut v, reach);
        drop(v);
        if cell.changed {
            let op = EditOp::SetEffectParam {
                scope: self.scope,
                slot: fx.slot,
                param: pm.id,
                value: value as f32,
            };
            let tx = drag_tx_id(self.part, 20, usize::from(fx.slot), usize::from(pm.id));
            emit_edit(out, self.part, tx, op);
        }
        let badge = group.and_then(|g| self.badge(ui, t, g, &format!("{id}-modbadge"), pm, out));
        match badge {
            Some(badge) => row![cell.el.flex(1.0), badge.shrink(0)].align(Align::Center),
            None => cell.el,
        }
    }

    /// The depth of the strongest route to `pm`, to drag; a right click removes the route.
    fn badge(
        &self,
        ui: &mut Ui,
        t: &Tokens,
        group: usize,
        id: &str,
        pm: &EditorParam,
        out: &mut Vec<Action>,
    ) -> Option<El> {
        let r = strongest_mod_route(self.snap, group, &pm.name)?;
        let route = r.index;
        let tip = format!(
            "{} to {}: {} (drag depth, right-click remove)",
            r.source,
            r.target,
            format_depth_percent(r.depth, ModPolarity::Bipolar)
        );
        let spec = ModDepthBadge::new(id, r.depth)
            .polarity(ModPolarity::Bipolar)
            .tone_slot(source_slot(&r.source))
            .tooltip(Some(&tip))
            .a11y_label(&r.source);
        let (badge, action) = mod_depth_badge(ui, t, &spec);
        match action {
            ModBadgeAction::SetDepth(depth) | ModBadgeAction::CommitDepth(depth) => {
                let op = EditOp::SetModRouteDepth {
                    group,
                    route,
                    depth,
                };
                emit_edit(out, self.part, drag_tx_id(self.part, 31, group, route), op);
            }
            ModBadgeAction::Remove => self.edit(EditOp::RemoveModRoute { group, route }, out),
            ModBadgeAction::None | ModBadgeAction::Inspect => {}
        }
        Some(badge)
    }
}

/// Whether a reading is a number one would say, a time, a frequency, a pitch or a ratio.
fn is_spoken(name: &str, readout: &str) -> bool {
    let unit = readout.trim_start_matches(|c: char| !c.is_alphabetic() && c != '\u{b0}');
    is_q(name)
        || matches!(
            unit,
            "ms" | "s" | "Hz" | "kHz" | "st" | "ct" | "x" | "\u{b0}"
        )
}

fn fact(t: &Tokens, s: &str) -> El {
    ui::text(t, s, TextSize::Caption, TextTone::Secondary)
}

// --- What an effect does, drawn from its live parameters ---

const QUARTERS: [f64; 3] = [0.25, 0.5, 0.75];

/// `plot` as high as it is let, over the axis that names its places.
fn over_axis<S: Into<String>>(
    t: &Tokens,
    plot: El,
    marks: impl IntoIterator<Item = (f64, S)>,
) -> El {
    let marks = marks
        .into_iter()
        .map(|(x, name)| (x as f32, name.into()))
        .collect();
    col![plot.flex(1.0).min_h(0), ruler(t, marks).shrink(0)].align(Align::Stretch)
}

fn hz_marks<const N: usize>(marks: [(f64, &str); N]) -> [(f64, &str); N] {
    marks.map(|(hz, name)| (freq_to_x(hz), name))
}

fn render_effect_visual(t: &Tokens, fx: &EditorEffectSlot) -> El {
    let ink = t.tone(if fx.bypassed { Tone::Dim } else { Tone::Accent });
    let quiet = t.tone(Tone::Dim);
    let hz_grid = || {
        [50.0, 100.0, 200.0, 500.0, 1e3, 2e3, 5e3, 1e4]
            .map(freq_to_x)
            .to_vec()
    };
    let (kind, params) = (&fx.kind, &fx.params);

    match classify_effect(kind) {
        FxVisualKind::FilterEq => {
            let response = plot(t, ink)
                .curve(compute_filter_eq_curve(kind, params, CURVE_SAMPLES))
                .grid([1.0, 2.0, 4.0, 5.0].map(|n| n / 6.0).to_vec(), hz_grid())
                .zero(0.5);
            let marks = [
                (20.0, "20"),
                (100.0, "100"),
                (500.0, "500"),
                (1e3, "1k"),
                (5e3, "5k"),
                (1e4, "10k"),
            ];
            over_axis(t, response.el(), hz_marks(marks))
        }
        FxVisualKind::Dynamics => {
            let data = compute_dynamics_curve(kind, params, CURVE_SAMPLES);
            let grid = [0.2, 0.4, 0.6, 0.8].to_vec();
            let transfer = plot(t, ink)
                .curve(data.transfer)
                .own(data.reference, quiet)
                .reduction(vec![data.reduction])
                .edge_color(quiet)
                .grid(grid.clone(), grid)
                .zero(0.5);
            let marks = [
                (0.0, "-60 dB"),
                (1.0 / 3.0, "-40"),
                (2.0 / 3.0, "-20"),
                (1.0, "0 dB"),
            ];
            let gr = BipolarMeter::from_tokens(t, -data.gr_preview)
                .colors(ink, ink)
                .el()
                .flex(1.0)
                .h(SPACE);
            let gr = strip_nowrap(t, [fact(t, "GR").shrink(0), gr])
                .pad((SPACE, 0.0))
                .h(CONTROL)
                .shrink(0);
            let screen = over_axis(t, transfer.el(), marks).flex(1.0).min_h(0);
            ui::down(t, [screen, gr])
        }
        FxVisualKind::Waveshaper => {
            let ws = compute_waveshaper_curve(kind, params, CURVE_SAMPLES);
            let grid = vec![0.25, 0.75];
            let transfer = plot(t, ink)
                .curve(ws.transfer)
                .own(ws.reference, quiet)
                .grid(grid.clone(), grid)
                .zero(0.5);
            // The fundamental, then what the shaper adds.
            let harmonics: Vec<(f32, Color)> = ws
                .harmonics
                .iter()
                .enumerate()
                .map(|(i, &level)| {
                    (
                        level,
                        if i == 0 {
                            t.tone(Tone::Hairline)
                        } else {
                            quiet
                        },
                    )
                })
                .collect();
            let harmonics = col![
                bars(t, &harmonics, Tone::Well).flex(1.0).min_h(0),
                row![fact(t, "Harmonics")].center().shrink(0)
            ]
            .align(Align::Stretch)
            .flex(1.0)
            .min_w(0);
            ui::across(t, [transfer.el().flex(3.0).min_w(0), harmonics])
        }
        FxVisualKind::Reverb => {
            let rev = compute_reverb_decay(params, CURVE_SAMPLES);
            let decay = plot(t, ink)
                .curve(rev.lf_decay)
                .own(rev.hf_decay, quiet)
                .grid(QUARTERS.to_vec(), [0.2, 0.4, 0.6, 0.8].to_vec())
                .zero(0.96);
            let marks = [
                (0.0, "0 ms".to_owned()),
                (0.25, rev.tick_25),
                (0.5, rev.tick_50),
                (1.0, rev.tick_100),
            ];
            over_axis(t, decay.el(), marks)
        }
        FxVisualKind::Delay => {
            let dly = compute_delay_taps(kind, params);
            // The taps stand back from the envelope, the right ones further than the left.
            let (near, far) = (t.tone(Tone::Hairline), Plane::Control.color(t));
            let taps: Vec<(f32, Color)> = dly
                .taps
                .iter()
                .map(|&(level, right)| (level, if right { far } else { near }))
                .collect();
            let envelope: Arc<[(f32, f32)]> = Arc::from(dly.envelope);
            let tone = if fx.bypassed { Tone::Dim } else { Tone::Accent };
            let echoes = stack![
                bars(t, &taps, Tone::Well).full(),
                curve_filled(t, envelope, tone, t.stroke.regular, CURVE_WASH).full()
            ];
            let marks = [
                (0.0, "Dry".to_owned()),
                (0.33, dly.tick_a),
                (0.66, dly.tick_b),
                (1.0, dly.tick_c),
            ];
            over_axis(t, echoes, marks)
        }
        FxVisualKind::StereoImager => {
            let st = compute_stereo_imager(params, CURVE_SAMPLES);
            // The field with its balance, then the width over frequency, 0 to 200%.
            let field = plot(t, ink)
                .curve(st.field_lobe)
                .own(st.field_axis, quiet)
                .grid(QUARTERS.to_vec(), QUARTERS.to_vec())
                .zero(0.95);
            let balance = BipolarMeter::from_tokens(t, st.balance)
                .colors(ink, ink)
                .el()
                .w(Len::Fill)
                .h(SPACE)
                .shrink(0);
            let field = col![field.el().flex(1.0).min_h(0), balance]
                .align(Align::Stretch)
                .flex(2.0)
                .min_w(0);
            let width = plot(t, ink)
                .curve(st.width_curve)
                .grid(QUARTERS.to_vec(), hz_grid())
                .zero(0.5);
            let marks = [(50.0, "50"), (500.0, "500"), (5e3, "5k")];
            let width = over_axis(t, width.el(), hz_marks(marks));
            ui::across(t, [field, width.flex(3.0).min_w(0)])
        }
        FxVisualKind::Modulation => {
            let data = compute_modulation_curve(kind, params, CURVE_SAMPLES);
            let sweep = plot(t, ink)
                .curve(data.primary)
                .own(data.secondary, quiet)
                .grid(QUARTERS.to_vec(), QUARTERS.to_vec())
                .zero(0.5);
            let marks = [(0.0, data.x0), (0.5, data.x50), (1.0, data.x100)];
            over_axis(t, sweep.el(), marks)
        }
    }
}

// --- The bus behind the selection ---

#[allow(clippy::too_many_arguments)]
pub(super) fn bus_right_inspector(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    bus_idx: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let Some(bus) = snap
        .buses
        .iter()
        .find(|b| b.index == bus_idx)
        .or_else(|| snap.buses.first())
    else {
        return row![];
    };
    let id = |what: &str| format!("ed-{part}-bus-{}-{what}", bus.index);

    let rem = (bus.index > 0 && snap.buses.len() > 1)
        .then(|| ui::press(ui, t, id("rem"), None, "Remove", PressTone::Danger));
    if rem.as_ref().is_some_and(|r| r.changed) {
        emit_edit(out, part, 0, EditOp::RemoveBus { bus: bus.index });
        if selection.active_rack == EditorRack::Bus(bus.index) {
            selection.active_rack = EditorRack::Bus(0);
        }
    }
    let title = ui::item(
        t,
        &id("title"),
        false,
        Some(bus_color(bus.index)),
        ui::text(t, &bus.name, TextSize::Body, TextTone::Primary),
        rem.map_or_else(|| row![], |r| r.el),
    )
    .cursor(Cursor::Default);

    let mut volume = f64::from(bus.volume_db);
    let mut v = level(id("vol"), &mut volume, 12.0, 0.0).label("Volume");
    let vol = ui::param(ui, t, ParamKind::Bar, &mut v, None);
    drop(v);
    let mut pan = f64::from(bus.pan);
    let mut v = ScalarValue::new(id("pan"), &mut pan, -1.0..=1.0)
        .label("Pan")
        .default(0.0)
        .bipolar(true)
        .format(format_pan)
        .no_parse();
    let pan_bar = ui::param(ui, t, ParamKind::Bar, &mut v, None);
    drop(v);
    if vol.changed || pan_bar.changed {
        let op = EditOp::SetBusMix {
            bus: bus.index,
            volume_db: volume as f32,
            pan: pan as f32,
        };
        let tx = drag_tx_id(part, 21, bus.index, usize::from(pan_bar.changed));
        emit_edit(out, part, tx, op);
    }
    let mut output = usize::from(bus.output.min(15));
    let picker = ui::pick(ui, t, &id("out-sel"), "Output", &mut output, &OUT_LABELS);
    if picker.changed {
        let op = EditOp::SetBusOutput {
            bus: bus.index,
            output: u8::try_from(output).unwrap_or(0),
        };
        emit_edit(out, part, 0, op);
    }
    let output = ui::head(t, Plane::Sidebar, fact(t, "Output"), picker.el);

    let mut blocks = vec![title, vol.el, pan_bar.el, output];
    blocks.extend(inserts(ui, t, snap, part, bus, selection, state, out));
    if !bus.sends.is_empty() {
        blocks.push(ui::head(t, Plane::Sidebar, fact(t, "Sends"), row![]));
    }
    for &(send, ref name, level_db) in &bus.sends {
        let mut now = f64::from(level_db);
        let mut v = level(id(&format!("send-{send}")), &mut now, 6.0, -60.0).label(name.clone());
        let bar = ui::param(ui, t, ParamKind::Bar, &mut v, None);
        drop(v);
        if bar.changed {
            let op = EditOp::SetBusSend {
                bus: bus.index,
                send,
                level_db: now as f32,
            };
            let tx = drag_tx_id(part, 22, bus.index, usize::from(send));
            emit_edit(out, part, tx, op);
        }
        blocks.push(bar.el);
    }
    ui::region(t, Plane::Sidebar, ui::down(t, blocks)).id(format!("ed-{part}-fxc-inspector"))
}

/// A level from -60 dB up to `max`.
fn level(id: String, db: &mut f64, max: f64, default: f64) -> ScalarValue<'_> {
    ScalarValue::new(id, db, -60.0..=max)
        .default(default)
        .format(|v| format!("{v:+.1} dB"))
        .parse(|s| typed(s, 1.0))
        .widest_text("-60.0 dB")
}

/// The bus's insert slots, and the switch that bypasses them all.
#[allow(clippy::too_many_arguments)]
fn inserts(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    bus: &EditorBus,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> Vec<El> {
    let rack = EditorRack::Bus(bus.index);
    let scope = EditScope::Rack {
        part: u8::try_from(part).unwrap_or(0),
        rack,
    };
    let effects: Vec<&EditorEffectSlot> = snap
        .effects
        .iter()
        .filter(|e| e.rack == rack && is_loaded(e))
        .collect();
    let id = |what: &str| format!("ed-{part}-fxc-insp-{what}");
    let mut off = !effects.is_empty() && effects.iter().all(|e| e.bypassed);
    let all = ui::switch(
        ui,
        t,
        id("bypass-all"),
        SwitchKind::Plain,
        "Bypass all",
        &mut off,
        !effects.is_empty(),
    );
    if all.changed {
        for fx in &effects {
            let op = EditOp::SetEffectBypass {
                scope,
                slot: fx.slot,
                bypassed: off,
            };
            emit_edit(out, part, 0, op);
        }
    }
    let mut rows = vec![ui::head(t, Plane::Sidebar, fact(t, "Inserts"), all.el)];
    for slot in 0u8..8 {
        let row_id = id(&format!("fx-{slot}"));
        let fx = effects.iter().find(|e| e.slot == slot);
        if activated(ui, &row_id) {
            selection.active_rack = rack;
            selection.rack_fx_slot = slot;
            if fx.is_none() {
                state.fx_picker_target = Some((scope, slot));
                state.fx_picker_open = true;
            }
        }
        let number = ui::num(t, (slot + 1).to_string(), "8");
        let (name, says, tone, end) = if let Some(fx) = fx {
            let hint = if fx.bypassed {
                "Enable FX"
            } else {
                "Bypass FX"
            };
            let byp_id = id(&format!("fx-byp-{slot}"));
            let (byp, byp_hit) = power_toggle_btn(ui, t, byp_id, hint, !fx.bypassed);
            if byp_hit {
                let op = EditOp::SetEffectBypass {
                    scope,
                    slot,
                    bypassed: !fx.bypassed,
                };
                emit_edit(out, part, 0, op);
            }
            let rem = ui::press(
                ui,
                t,
                id(&format!("fx-rem-{slot}")),
                Some(Icon::Close),
                "Remove effect",
                PressTone::Danger,
            );
            if rem.changed {
                emit_edit(out, part, 0, EditOp::RemoveEffect { scope, slot });
            }
            let tone = if fx.bypassed {
                TextTone::Secondary
            } else {
                TextTone::Primary
            };
            let end = row![byp, rem.el].align(Align::Center);
            (fx.kind.as_str(), format!("Edit {}", fx.kind), tone, end)
        } else {
            let says = format!("Add an effect in slot {}", slot + 1);
            ("Empty", says, TextTone::Secondary, fact(t, "+"))
        };
        let lead = strip_nowrap(t, [number, ui::text(t, name, TextSize::Body, tone)]);
        let picked = selection.active_rack == rack && selection.rack_fx_slot == slot;
        rows.push(ui::item(t, &row_id, picked, None, lead, end).control(a11y_button(says)));
    }
    rows
}

// --- Categorized Multi-Column FX Menu (Preserves row `:1` == "LP Filter") ---

fn build_fx_menu_items(available: &[String], has_existing: bool) -> Vec<MenuItem<FxMenuChoice>> {
    let source: Vec<String> = if available.is_empty() {
        DEFAULT_EFFECTS.iter().map(|&s| s.to_owned()).collect()
    } else {
        available.to_vec()
    };

    let mut eq_filter = Vec::new();
    let mut dynamics = Vec::new();
    let mut drive = Vec::new();
    let mut space_mod = Vec::new();

    for fx in source {
        match classify_effect(&fx) {
            FxVisualKind::FilterEq => eq_filter.push(fx),
            FxVisualKind::Dynamics => dynamics.push(fx),
            FxVisualKind::Waveshaper => drive.push(fx),
            FxVisualKind::Reverb
            | FxVisualKind::Delay
            | FxVisualKind::StereoImager
            | FxVisualKind::Modulation => space_mod.push(fx),
        }
    }

    let mut rows: Vec<MenuItem<FxMenuChoice>> = Vec::new();
    for (title, group_items) in [
        ("EQ & Filters", eq_filter),
        ("Dynamics", dynamics),
        ("Drive & Amp", drive),
        ("Space & Mod", space_mod),
    ] {
        if group_items.is_empty() {
            continue;
        }
        rows.push(heading(title));
        for fx in group_items {
            rows.push(item(fx.clone(), FxMenuChoice::Insert(fx)));
        }
    }

    if has_existing {
        rows.push(separator());
        rows.push(item("Remove Effect", FxMenuChoice::Clear));
    }
    rows
}

// --- Pure Mathematical DSP Curve Evaluators (Unit-Tested) ---

fn classify_effect(kind: &str) -> FxVisualKind {
    let k = kind.to_ascii_lowercase();
    if k.contains("eq")
        || k.contains("filter")
        || k.contains("formant")
        || k.contains("ladder")
        || k.contains("svf")
        || k.contains("wah")
        || k.contains("cabinet")
        || k.contains("spectral")
    {
        FxVisualKind::FilterEq
    } else if k.contains("comp")
        || k.contains("limit")
        || k.contains("gate")
        || k.contains("transient")
        || k.contains("maxim")
        || k.contains("strip")
    {
        FxVisualKind::Dynamics
    } else if k.contains("drive")
        || k.contains("sat")
        || k.contains("tape")
        || k.contains("dist")
        || k.contains("bite")
        || k.contains("clip")
        || k.contains("shaper")
        || k.contains("tube")
        || k.contains("amp")
        || k.contains("fuzz")
        || k.contains("preamp")
        || k.contains("chainsaw")
        || k.contains("lo-fi")
        || k.contains("crush")
        || k.contains("ring")
    {
        FxVisualKind::Waveshaper
    } else if k.contains("reverb") || k.contains("convol") {
        FxVisualKind::Reverb
    } else if k.contains("delay") || k.contains("grain") {
        FxVisualKind::Delay
    } else if k.contains("stereo") || k.contains("imager") || k.contains("surround") {
        FxVisualKind::StereoImager
    } else {
        FxVisualKind::Modulation
    }
}

fn find_param_norm(params: &[EditorParam], needles: &[&str]) -> Option<f64> {
    for &needle in needles {
        if let Some(p) = params
            .iter()
            .find(|p| p.name.to_ascii_lowercase().contains(needle))
        {
            return Some(f64::from(p.norm).clamp(0.0, 1.0));
        }
    }
    None
}

fn log_map(norm: f64, lo: f64, hi: f64) -> f64 {
    lo * (hi / lo).powf(norm.clamp(0.0, 1.0))
}

fn freq_to_x(hz: f64) -> f64 {
    (hz.clamp(20.0, 20_000.0) / 20.0).ln() / (20_000.0_f64 / 20.0).ln()
}

fn x_to_freq(x: f64) -> f64 {
    20.0 * (20_000.0_f64 / 20.0).powf(x.clamp(0.0, 1.0))
}

fn db_to_plot_y(db: f64, span_db: f64) -> f64 {
    (0.5 - db / (2.0 * span_db)).clamp(0.03, 0.97)
}

/// A slot's number and, in a group, whether it runs before or after the amplifier.
fn slot_name(rack: EditorRack, slot: u8) -> String {
    let stage = match rack {
        EditorRack::Group(_) if slot < 4 => " pre",
        EditorRack::Group(_) => " post",
        _ => "",
    };
    format!("{}{stage}", slot + 1)
}

/// Peaking bell magnitude response in dB at frequency `f` (Hz).
fn bell_db(f: f64, f0: f64, gain_db: f64, q: f64) -> f64 {
    if gain_db.abs() < 1e-4 {
        return 0.0;
    }
    let r = (f / f0.max(10.0)).max(1e-6);
    let a = 10.0_f64.powf(gain_db / 40.0);
    let u = (r - 1.0 / r) * q.max(0.2);
    let mag_sq = (u * u + a * a) / (u * u + 1.0 / (a * a));
    10.0 * mag_sq.max(1e-9).log10()
}

/// Evaluates real log-frequency magnitude response (`20 Hz - 20 kHz`, `±18 dB`) for filters, EQs,
/// and formant processors from live `EditorParam`s.
fn compute_filter_eq_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> Vec<(f64, f64)> {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let is_eq = k.contains("eq");
    let is_formant = k.contains("formant") || k.contains("wah");

    let mut pts = Vec::with_capacity(n);
    if is_eq {
        struct EqBandDef {
            freq_keys: &'static [&'static str],
            gain_keys: &'static [&'static str],
            q_keys: &'static [&'static str],
            default_hz: f64,
        }
        const BAND_DEFS: [EqBandDef; 4] = [
            EqBandDef {
                freq_keys: &["low freq", "b1 freq"],
                gain_keys: &["low gain", "b1 gain"],
                q_keys: &["low q"],
                default_hz: 100.0,
            },
            EqBandDef {
                freq_keys: &["lomid freq", "b2 freq"],
                gain_keys: &["lomid gain", "b2 gain"],
                q_keys: &["lomid q"],
                default_hz: 450.0,
            },
            EqBandDef {
                freq_keys: &["himid freq", "b3 freq"],
                gain_keys: &["himid gain", "b3 gain"],
                q_keys: &["himid q"],
                default_hz: 2_200.0,
            },
            EqBandDef {
                freq_keys: &["high freq", "b4 freq"],
                gain_keys: &["high gain", "b4 gain"],
                q_keys: &["high q"],
                default_hz: 8_500.0,
            },
        ];
        let bands: Vec<(f64, f64, f64)> = BAND_DEFS
            .iter()
            .map(|def| {
                let f0 = find_param_norm(params, def.freq_keys)
                    .map_or(def.default_hz, |v| log_map(v, 20.0, 20_000.0));
                let g = find_param_norm(params, def.gain_keys).map_or(0.0, |v| (v - 0.5) * 48.0);
                let q = find_param_norm(params, def.q_keys).map_or(1.2, |v| log_map(v, 0.3, 12.0));
                (f0, g, q)
            })
            .collect();
        let hp_hz = find_param_norm(params, &["hp freq"])
            .filter(|&v| v > 0.01)
            .map(|v| log_map(v, 20.0, 2_000.0));
        let lp_hz = find_param_norm(params, &["lp freq"])
            .filter(|&v| v < 0.99)
            .map(|v| log_map(v, 1_000.0, 20_000.0));

        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let f = x_to_freq(x);
            let mut db = 0.0;
            for &(f0, g, q) in &bands {
                db += bell_db(f, f0, g, q);
            }
            if let Some(hp) = hp_hz {
                db -= 10.0 * (1.0 + (hp / f).powi(4)).log10();
            }
            if let Some(lp) = lp_hz {
                db -= 10.0 * (1.0 + (f / lp).powi(4)).log10();
            }
            pts.push((x, db_to_plot_y(db, 18.0)));
        }
        return pts;
    }

    if is_formant {
        let talk = find_param_norm(params, &["talk", "cutoff", "freq"]).unwrap_or(0.5);
        let sharp = find_param_norm(params, &["sharp", "res", "q"]).unwrap_or(0.5);
        let size = find_param_norm(params, &["size"]).unwrap_or(0.5);
        let scale = 0.65 + 0.7 * size;
        let f1 = (280.0 + 520.0 * (talk * PI).sin()) * scale;
        let f2 = (850.0 + 1_450.0 * talk) * scale;
        let f3 = (2_200.0 + 900.0 * (1.0 - talk)) * scale;
        let q = 2.0 + 7.5 * sharp;
        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let f = x_to_freq(x);
            let db = bell_db(f, f1, 11.0, q)
                + bell_db(f, f2, 9.5, q * 1.1)
                + bell_db(f, f3, 6.5, q * 1.2)
                - 4.0;
            pts.push((x, db_to_plot_y(db, 18.0)));
        }
        return pts;
    }

    // Resonant LP / HP / BP / Ladder / SVF / Cascade filter
    let cutoff = find_param_norm(params, &["cutoff", "freq", "tone"])
        .map_or(2_400.0, |v| log_map(v, 20.0, 20_000.0));
    let q = find_param_norm(params, &["res", "q"]).map_or(0.85, |v| log_map(v, 0.5, 14.0));
    let gain_db = find_param_norm(params, &["gain"]).map_or(0.0, |v| (v - 0.5) * 24.0);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(1.0);
    let is_hp = k.contains("hp") || k.contains("high");
    let is_bp = k.contains("bp") || k.contains("band");
    let steep = k.contains("ladder") || k.contains("cascade") || k.contains("4p");

    let d = 1.0 / q.max(0.35);
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let f = x_to_freq(x);
        let r = f / cutoff.max(20.0);
        let denom = ((1.0 - r * r).powi(2) + (r * d).powi(2)).sqrt().max(1e-6);
        let mut mag = if is_hp {
            (r * r) / denom
        } else if is_bp {
            (r * d) / denom
        } else {
            1.0 / denom
        };
        if steep {
            mag *= 1.0 / (1.0 + r.powi(4)).sqrt();
        }
        let blended = (1.0 - mix) + mix * mag;
        let db = 20.0 * blended.max(1e-3).log10() + gain_db * 0.25;
        pts.push((x, db_to_plot_y(db, 18.0)));
    }
    pts
}

struct DynamicsCurveData {
    transfer: Vec<(f64, f64)>,
    reference: Vec<(f64, f64)>,
    reduction: Vec<(f64, f64)>,
    gr_preview: f32,
}

/// Evaluates real soft-knee compressor, brickwall limiter, gate, or transient shaper curve.
fn compute_dynamics_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> DynamicsCurveData {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let mut transfer = Vec::with_capacity(n);
    let mut reference = Vec::with_capacity(n);
    let mut reduction = Vec::with_capacity(n);

    if k.contains("transient") {
        let atk = find_param_norm(params, &["attack"]).map_or(0.0, |v| (v - 0.5) * 2.0);
        let sus = find_param_norm(params, &["sustain"]).map_or(0.0, |v| (v - 0.5) * 2.0);
        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let base = if x < 0.08 {
                (x / 0.08) * 0.78
            } else {
                0.78 * (-3.8 * (x - 0.08)).exp()
            };
            let atk_env = (-((x - 0.08) / 0.06).powi(2)).exp();
            let sus_env = if x > 0.14 {
                ((x - 0.14) / 0.2).min(1.0)
            } else {
                0.0
            };
            let shaped =
                (base * (1.0 + 0.48 * atk * atk_env + 0.45 * sus * sus_env)).clamp(0.0, 0.96);
            reference.push((x, (0.94 - base * 0.88).clamp(0.04, 0.96)));
            transfer.push((x, (0.94 - shaped * 0.88).clamp(0.04, 0.96)));
            reduction.push((x, 0.94));
        }
        return DynamicsCurveData {
            transfer,
            reference,
            reduction,
            gr_preview: (atk.abs().max(sus.abs()) * 0.7) as f32,
        };
    }

    let is_limiter = k.contains("limit") || k.contains("maxim");
    let is_gate = k.contains("gate");

    let thresh_db = if is_limiter {
        find_param_norm(params, &["ceiling", "thresh"]).map_or(-6.0, |v| -24.0 + 24.0 * v)
    } else {
        find_param_norm(params, &["thresh"]).map_or(-18.0, |v| -60.0 + 60.0 * v)
    };
    let ratio = if is_limiter {
        100.0
    } else {
        find_param_norm(params, &["ratio"]).map_or(4.0, |v| log_map(v, 1.0, 20.0))
    };
    let knee_db = if is_limiter {
        2.0
    } else {
        find_param_norm(params, &["knee"]).map_or(6.0, |v| 24.0 * v)
    };
    let input_boost = if is_limiter {
        find_param_norm(params, &["input", "drive"]).map_or(6.0, |v| 24.0 * v)
    } else {
        0.0
    };
    let makeup_db = find_param_norm(params, &["makeup", "gain"])
        .map_or(0.0, |v| -12.0 + 36.0 * v)
        .clamp(-12.0, 18.0);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(1.0);

    let mut max_gr_db = 0.0_f64;
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let in_db = -60.0 + 60.0 * x;
        let driven_db = (in_db + input_boost).min(12.0);
        let out_wet = if is_gate {
            if in_db >= thresh_db {
                in_db
            } else {
                let below = thresh_db - in_db;
                (thresh_db - below * ratio.min(12.0)).max(-60.0)
            }
        } else {
            let diff = driven_db - thresh_db;
            if knee_db > 0.01 && 2.0 * diff.abs() <= knee_db {
                let d = diff + knee_db * 0.5;
                driven_db + ((1.0 / ratio) - 1.0) * d * d / (2.0 * knee_db)
            } else if diff > 0.0 {
                thresh_db + diff / ratio
            } else {
                driven_db
            }
        };
        let out_db = (in_db + mix * (out_wet - in_db) + makeup_db * 0.35).clamp(-60.0, 0.0);
        let gr = (driven_db.min(0.0) - out_wet).max(0.0);
        max_gr_db = max_gr_db.max(gr);

        let ref_y = (1.0 - x).clamp(0.03, 0.97);
        let out_y = (1.0 - (out_db + 60.0) / 60.0).clamp(0.03, 0.97);
        let gr_y = (0.5 + (gr / 30.0) * 0.45).clamp(0.5, 0.95);

        reference.push((x, ref_y));
        transfer.push((x, out_y));
        reduction.push((x, gr_y));
    }

    DynamicsCurveData {
        transfer,
        reference,
        reduction,
        gr_preview: (max_gr_db / 24.0).clamp(0.0, 1.0) as f32,
    }
}

struct WaveshaperData {
    transfer: Vec<(f64, f64)>,
    reference: Vec<(f64, f64)>,
    harmonics: [f32; 6],
}

/// Evaluates real nonlinear waveshaper transfer function (`-1..+1`) + exact DFT harmonic energy.
fn compute_waveshaper_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> WaveshaperData {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let drive_norm = find_param_norm(
        params,
        &["drive", "gain", "sustain", "sat", "amount", "bits"],
    )
    .unwrap_or(0.55);
    let asym = find_param_norm(params, &["asym", "bias"]).map_or(0.0, |v| (v - 0.5) * 0.9);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(1.0);
    let is_lofi = k.contains("lo-fi") || k.contains("crush");
    let is_clip = k.contains("clip") || k.contains("fuzz") || k.contains("bite");

    let eval_shaper = |x: f64| -> f64 {
        let wet = if is_lofi {
            let steps = (2.0 + 10.0 * (1.0 - drive_norm)).round().max(2.0);
            (x * steps).round() / steps
        } else if is_clip {
            let g = 1.0 + 11.0 * drive_norm;
            let s = g * (x + asym * x * x);
            (s / (1.0 + s.abs().powf(2.5)).powf(1.0 / 2.5)).clamp(-1.0, 1.0)
        } else {
            let g = 1.0 + 7.5 * drive_norm;
            let norm_denom = g.tanh().max(1e-4);
            ((g * (x + asym * x * x)).tanh() - (g * asym * 0.0).tanh()) / norm_denom
        };
        ((1.0 - mix) * x + mix * wet).clamp(-1.0, 1.0)
    };

    let mut transfer = Vec::with_capacity(n);
    let mut reference = Vec::with_capacity(n);
    for i in 0..n {
        let u = i as f64 / (n - 1) as f64;
        let x = u * 2.0 - 1.0;
        let y = eval_shaper(x);
        reference.push((u, (0.5 - 0.44 * x).clamp(0.04, 0.96)));
        transfer.push((u, (0.5 - 0.44 * y).clamp(0.04, 0.96)));
    }

    // Exact 6-harmonic DFT of f(sin(theta)) over 64 phases
    let mut harmonics = [0.0_f32; 6];
    let dft_n = 64;
    let mut h1 = 1e-6_f64;
    for (idx, slot) in harmonics.iter_mut().enumerate() {
        let h = (idx + 1) as f64;
        let (mut re, mut im) = (0.0, 0.0);
        for s in 0..dft_n {
            let theta = TAU * (s as f64) / (dft_n as f64);
            let y = eval_shaper(theta.sin());
            re += y * (h * theta).cos();
            im += y * (h * theta).sin();
        }
        let mag = (re * re + im * im).sqrt() / (dft_n as f64);
        if idx == 0 {
            h1 = mag.max(1e-4);
            *slot = 0.88;
        } else {
            *slot = ((mag / h1).powf(0.45) * 0.95).clamp(0.04, 0.95) as f32;
        }
    }

    WaveshaperData {
        transfer,
        reference,
        harmonics,
    }
}

struct ReverbDecayData {
    lf_decay: Vec<(f64, f64)>,
    hf_decay: Vec<(f64, f64)>,
    tick_25: String,
    tick_50: String,
    tick_100: String,
}

fn compute_reverb_decay(params: &[EditorParam], n_pts: usize) -> ReverbDecayData {
    let n = n_pts.max(8);
    let decay_s =
        find_param_norm(params, &["decay", "time", "size"]).map_or(2.2, |v| log_map(v, 0.15, 12.0));
    let predelay_ms = find_param_norm(params, &["pre"]).map_or(18.0, |v| 250.0 * v);
    let damping = find_param_norm(params, &["damp"]).unwrap_or(0.45);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(0.45);

    let total_s = (decay_s + predelay_ms / 1000.0).max(0.25);
    let pre_frac = ((predelay_ms / 1000.0) / total_s).clamp(0.0, 0.35);

    let mut lf_decay = Vec::with_capacity(n);
    let mut hf_decay = Vec::with_capacity(n);
    let hf_tau = (decay_s * (1.0 - 0.72 * damping)).max(0.05);

    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let t_s = x * total_s;
        let (lf, hf) = if x < pre_frac {
            let er = if i == 0 { 0.85 } else { 0.08 * mix };
            (er, er * 0.9)
        } else {
            let dt = (t_s - predelay_ms / 1000.0).max(0.0);
            let scale = 0.35 + 0.62 * mix;
            let a_lf = scale * (-2.6 * dt / decay_s).exp();
            let a_hf = scale * (-2.6 * dt / hf_tau).exp();
            (a_lf, a_hf)
        };
        lf_decay.push((x, (0.94 - 0.86 * lf).clamp(0.05, 0.95)));
        hf_decay.push((x, (0.94 - 0.86 * hf).clamp(0.05, 0.95)));
    }

    let fmt_s = |s: f64| {
        if s < 1.0 {
            format!("{:.0} ms", s * 1000.0)
        } else {
            format!("{s:.1} s")
        }
    };
    ReverbDecayData {
        lf_decay,
        hf_decay,
        tick_25: fmt_s(total_s * 0.25),
        tick_50: fmt_s(total_s * 0.5),
        tick_100: fmt_s(total_s),
    }
}

struct DelayTapsData {
    taps: Vec<(f32, bool)>,
    envelope: Vec<(f32, f32)>,
    tick_a: String,
    tick_b: String,
    tick_c: String,
}

fn compute_delay_taps(kind: &str, params: &[EditorParam]) -> DelayTapsData {
    let k = kind.to_ascii_lowercase();
    let is_dual = k.contains("dual");
    let time_ms =
        find_param_norm(params, &["time l", "time"]).map_or(280.0, |v| log_map(v, 10.0, 1500.0));
    let fb_l = find_param_norm(params, &["fb l", "feedback"]).map_or(0.45, |v| v * 0.92);
    let fb_r = find_param_norm(params, &["fb r", "cross"]).map_or(fb_l * 0.88, |v| v * 0.92);
    let mix = find_param_norm(params, &["mix"]).unwrap_or(0.4);

    let tap_count = 12usize;
    let mut taps = Vec::with_capacity(tap_count);
    let mut envelope = Vec::with_capacity(tap_count);
    for i in 0..tap_count {
        let is_right = is_dual && i % 2 == 1;
        let lvl = if i == 0 {
            0.92
        } else {
            let fb = if is_right { fb_r } else { fb_l };
            let exp_i = if is_dual { i.div_ceil(2) } else { i };
            ((0.35 + 0.65 * mix) * fb.powi(exp_i as i32)).clamp(0.03, 0.92)
        };
        taps.push((lvl as f32, is_right));
        envelope.push((
            i as f32 / (tap_count - 1) as f32,
            (0.95 - lvl * 0.88).clamp(0.05, 0.95) as f32,
        ));
    }

    let fmt_ms = |ms: f64| {
        if ms >= 1000.0 {
            format!("{:.2} s", ms / 1000.0)
        } else {
            format!("{ms:.0} ms")
        }
    };
    DelayTapsData {
        taps,
        envelope,
        tick_a: fmt_ms(time_ms),
        tick_b: fmt_ms(time_ms * 3.0),
        tick_c: fmt_ms(time_ms * 6.0),
    }
}

struct StereoImagerData {
    field_lobe: Vec<(f64, f64)>,
    field_axis: Vec<(f64, f64)>,
    width_curve: Vec<(f64, f64)>,
    balance: f32,
}

/// Evaluates the stereo imager's two graphs: M/S stereo lobe + mono-bass width response.
fn compute_stereo_imager(params: &[EditorParam], n_pts: usize) -> StereoImagerData {
    let n = n_pts.max(8);
    let width = find_param_norm(params, &["width", "stereo", "spread"]).unwrap_or(0.5) * 2.0;
    let balance = find_param_norm(params, &["pan", "bal", "rotate"]).map_or(0.0, |v| v * 2.0 - 1.0);
    let mono_hz =
        find_param_norm(params, &["mono", "low", "freq"]).map_or(80.0, |v| log_map(v, 20.0, 600.0));

    // Left: stereo field lobe anchored at bottom center (0.5, 0.92), fanning out by width & rotate
    let spread_rad = (0.12 + 0.58 * width.clamp(0.0, 2.0)).min(1.25);
    let rot_rad = balance * 0.45;
    let r = 0.72;
    let left_a = rot_rad - spread_rad;
    let right_a = rot_rad + spread_rad;
    let tip_l = (
        (0.5 + r * left_a.sin()).clamp(0.06, 0.94),
        (0.92 - r * left_a.cos()).clamp(0.08, 0.92),
    );
    let tip_r = (
        (0.5 + r * right_a.sin()).clamp(0.06, 0.94),
        (0.92 - r * right_a.cos()).clamp(0.08, 0.92),
    );
    let tip_mid = (
        (0.5 + r * 0.85 * rot_rad.sin()).clamp(0.06, 0.94),
        (0.92 - r * 0.85 * rot_rad.cos()).clamp(0.08, 0.92),
    );
    let field_lobe = vec![(0.5, 0.92), tip_l, tip_mid, tip_r, (0.5, 0.92)];
    let field_axis = vec![(0.5, 0.92), tip_mid];

    // Right: stereo width (0..200%) vs frequency (20 Hz..20 kHz) with mono-bass crossover slope
    let mut width_curve = Vec::with_capacity(n);
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let f = x_to_freq(x);
        let ratio_sq = (f / mono_hz.max(20.0)).powi(2);
        let w_at_f = width * (ratio_sq / (1.0 + ratio_sq));
        // 0% at y=0.95, 100% at y=0.50, 200% at y=0.05
        let y = (0.95 - (w_at_f / 2.0) * 0.90).clamp(0.05, 0.95);
        width_curve.push((x, y));
    }

    StereoImagerData {
        field_lobe,
        field_axis,
        width_curve,
        balance: balance as f32,
    }
}

struct ModCurveData {
    primary: Vec<(f64, f64)>,
    secondary: Vec<(f64, f64)>,
    x0: String,
    x50: String,
    x100: String,
}

fn compute_modulation_curve(kind: &str, params: &[EditorParam], n_pts: usize) -> ModCurveData {
    let n = n_pts.max(8);
    let k = kind.to_ascii_lowercase();
    let rate_norm = find_param_norm(params, &["rate", "speed"]).unwrap_or(0.35);
    let depth = find_param_norm(params, &["depth", "spread", "mix"]).unwrap_or(0.55);
    let feedback = find_param_norm(params, &["feedback", "res"]).unwrap_or(0.4);

    let mut primary = Vec::with_capacity(n);
    let mut secondary = Vec::with_capacity(n);

    if k.contains("phaser") || k.contains("flanger") || k.contains("comb") {
        let center = find_param_norm(params, &["center", "freq"]).unwrap_or(0.5);
        let notches = if k.contains("flanger") || k.contains("comb") {
            6.0 + 6.0 * center
        } else {
            2.5 + 3.5 * center
        };
        let phase_shift = rate_norm * PI;
        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let comb1 = (x * notches * TAU + phase_shift).cos();
            let comb2 = (x * notches * TAU + phase_shift + 0.9).cos();
            let mag1 = 0.5 - 0.36 * depth * (0.4 + 0.6 * feedback) * comb1;
            let mag2 = 0.5 - 0.24 * depth * comb2;
            primary.push((x, mag1.clamp(0.06, 0.94)));
            secondary.push((x, mag2.clamp(0.06, 0.94)));
        }
        return ModCurveData {
            primary,
            secondary,
            x0: "20 Hz".into(),
            x50: "1 kHz".into(),
            x100: "20 kHz".into(),
        };
    }

    // Chorus / Vibrato / Tremolo / Rotary / Detune / Gater: LFO waveform modulation contour
    let cycles = 1.0 + 4.0 * rate_norm;
    let is_gater = k.contains("gater");
    for i in 0..n {
        let x = i as f64 / (n - 1) as f64;
        let p = x * cycles * TAU;
        let w1 = if is_gater {
            if p.sin() >= 0.0 { 1.0 } else { -1.0 }
        } else {
            p.sin()
        };
        let w2 = (p + 1.25).sin();
        primary.push((x, (0.5 - 0.40 * depth * w1).clamp(0.06, 0.94)));
        secondary.push((x, (0.5 - 0.28 * depth * w2).clamp(0.06, 0.94)));
    }
    let hz = log_map(rate_norm, 0.05, 12.0);
    ModCurveData {
        primary,
        secondary,
        x0: "0°".into(),
        x50: format!("{hz:.2} Hz"),
        x100: "360°".into(),
    }
}

// The forwarding shims in `mapping_wave` have no user left. They go in the close-out that owns that
// file, and this with them.
const _: () = {
    use super::mapping_wave as shim;
    type Els = [El; 1];
    type Drag =
        fn(&mut Ui, &Tokens, Id, &str, f64, (f64, f64, f64, usize), &str) -> (El, f64, bool);
    let _: Drag = shim::compact_drag;
    let _: fn(Els) -> El = shim::panes;
    let _: fn(&Tokens, Els) -> El = shim::stacked;
    let _: fn(&Tokens) -> f32 = shim::head_h;
    let _: fn(&Tokens, Els, Els) -> El = shim::head;
    let _: fn(&Tokens, Els) -> El = shim::flush_well;
    let _: fn(&Tokens, String, Tone) -> El = shim::caption;
    let _: fn(&Tokens, String, Tone) -> El = shim::mono;
    let _: fn(&mut Ui, &Tokens, Id, &str, &str) -> (El, bool) = shim::icon_btn;
};

// --- Unit Tests: Mathematical DSP Curves and the view's wiring ---

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::app::{self, App, Part, PartTab};
    use kontra_protocol::edit::EditorPillar;
    use morf_kit::testing::{Bench, centre};

    fn make_param(id: u16, name: &str, norm: f32) -> EditorParam {
        EditorParam {
            id,
            name: name.into(),
            norm,
            default_norm: 0.5,
            display: String::new(),
            pinned: false,
        }
    }

    #[test]
    fn a_group_slot_says_which_side_of_the_amplifier_it_is_on() {
        assert_eq!(slot_name(EditorRack::Group(1), 3), "4 pre");
        assert_eq!(slot_name(EditorRack::Group(1), 4), "5 post");
        assert_eq!(slot_name(EditorRack::Bus(0), 3), "4");
    }

    #[test]
    fn filter_eq_curve_responds_to_cutoff_and_eq_boost() {
        // Lowpass filter at low cutoff attenuates high frequencies much more than low frequencies.
        let lp_low = compute_filter_eq_curve(
            "LP Filter",
            &[
                make_param(0, "Cutoff", 0.25),
                make_param(1, "Resonance", 0.2),
            ],
            64,
        );
        let lp_hi = compute_filter_eq_curve(
            "LP Filter",
            &[
                make_param(0, "Cutoff", 0.85),
                make_param(1, "Resonance", 0.2),
            ],
            64,
        );
        // Smaller y is higher dB (0.0 = +18 dB, 1.0 = -18 dB).
        assert!(
            lp_low[63].1 > lp_low[0].1 + 0.25,
            "LP filter must attenuate highs relative to lows: low={:?} high={:?}",
            lp_low[0],
            lp_low[63]
        );
        assert!(
            lp_low[48].1 > lp_hi[48].1 + 0.15,
            "raising cutoff must lift high-frequency response"
        );

        // Parametric EQ boost on Low Gain lifts low-end y toward 0.0 (higher dB).
        let eq_flat = compute_filter_eq_curve(
            "Solid EQ",
            &[
                make_param(0, "Low Freq", 0.25),
                make_param(1, "Low Gain", 0.5),
            ],
            64,
        );
        let eq_boost = compute_filter_eq_curve(
            "Solid EQ",
            &[
                make_param(0, "Low Freq", 0.25),
                make_param(1, "Low Gain", 0.85),
            ],
            64,
        );
        assert!(
            eq_boost[16].1 < eq_flat[16].1 - 0.15,
            "EQ boost must lift response curve above 0 dB"
        );
    }

    #[test]
    fn dynamics_curve_shows_compression_below_unity_above_threshold() {
        let comp = compute_dynamics_curve(
            "Compressor",
            &[
                make_param(0, "Threshold", 0.5),
                make_param(1, "Ratio", 0.8),
                make_param(4, "Knee", 0.2),
            ],
            64,
        );
        // At 0 dB input (last sample), compressed output y must be lower (larger y) than unity ref.
        assert!(
            comp.transfer[63].1 > comp.reference[63].1 + 0.15,
            "compressor must attenuate peaks above threshold"
        );
        assert!(comp.gr_preview > 0.2, "GR preview must reflect compression");
    }

    #[test]
    fn waveshaper_curve_is_nonlinear_and_generates_harmonics() {
        let low_drive = compute_waveshaper_curve(
            "Tape Saturator",
            &[
                make_param(0, "Drive", 0.05),
                make_param(1, "Asymmetry", 0.5),
            ],
            64,
        );
        let high_drive = compute_waveshaper_curve(
            "Tape Saturator",
            &[
                make_param(0, "Drive", 0.9),
                make_param(1, "Asymmetry", 0.75),
            ],
            64,
        );
        assert!(
            high_drive.harmonics[1] > low_drive.harmonics[1] + 0.05
                || high_drive.harmonics[2] > low_drive.harmonics[2] + 0.05,
            "higher drive/asymmetry must increase harmonic overtone energy"
        );
    }

    #[test]
    fn reverb_delay_and_stereo_imager_respond_to_live_params() {
        let rev_damped = compute_reverb_decay(
            &[make_param(0, "Decay", 0.6), make_param(3, "Damping", 0.9)],
            64,
        );
        // High frequencies decay faster than low frequencies when damped (larger y = quieter).
        assert!(
            rev_damped.hf_decay[32].1 > rev_damped.lf_decay[32].1 + 0.05,
            "HF curve must decay faster than LF curve under damping"
        );

        let dly = compute_delay_taps(
            "Dual Delay",
            &[make_param(0, "Time L", 0.5), make_param(2, "FB L", 0.7)],
        );
        assert_eq!(dly.taps.len(), 12);
        assert!(dly.taps[0].0 > dly.taps[11].0);

        let wide = compute_stereo_imager(
            &[make_param(0, "Width", 0.9), make_param(1, "Mono", 0.3)],
            64,
        );
        // Mono bass at 20 Hz must be narrower (larger y) than full width at 10 kHz (smaller y).
        assert!(
            wide.width_curve[0].1 > wide.width_curve[60].1 + 0.25,
            "mono bass crossover must narrow lows relative to highs"
        );
    }

    #[test]
    fn the_routing_view_wires_bus_crud_bypass_all_and_signal_routing() {
        let mut app = App::default();
        app.view.browser_hidden = true;
        app.view.editor_selection.pillar = EditorPillar::Processing;
        app.view.editor_selection.active_rack = EditorRack::Bus(0);
        app.view.editor_selection.rack_fx_slot = 0;

        let snap = EditorSnapshot {
            part: 0,
            library_name: "Javelin Strings".into(),
            format_tag: "Kontakt".into(),
            buses: vec![
                EditorBus {
                    index: 0,
                    name: "Main".into(),
                    volume_db: 0.0,
                    pan: 0.0,
                    muted: false,
                    solo: false,
                    output: 0,
                    sends: vec![(0, "Hall".into(), -12.0)],
                },
                EditorBus {
                    index: 1,
                    name: "Close".into(),
                    volume_db: -2.0,
                    pan: 0.0,
                    muted: false,
                    solo: false,
                    output: 1,
                    sends: Vec::new(),
                },
            ],
            groups: vec![EditorGroup {
                index: 0,
                name: "Strings".into(),
                zone_count: 1,
                active_voices: 2,
                bus: 0,
                keytrack: 1.0,
                speed: 1.0,
                ..EditorGroup::default()
            }],
            effects: vec![
                EditorEffectSlot {
                    rack: EditorRack::Bus(0),
                    slot: 0,
                    kind: "Stereo Modeler".into(),
                    empty: false,
                    bypassed: false,
                    params: vec![make_param(0, "Width", 0.45), make_param(1, "Pan", 0.5)],
                },
                EditorEffectSlot {
                    rack: EditorRack::Bus(0),
                    slot: 1,
                    kind: "Tape Saturator".into(),
                    empty: false,
                    bypassed: false,
                    params: vec![make_param(0, "Drive", 0.65)],
                },
            ],
            available_effects: vec![
                "LP Filter".into(),
                "Compressor".into(),
                "Tape Saturator".into(),
                "Stereo Modeler".into(),
            ],
            ..EditorSnapshot::default()
        };

        let mut part = Part {
            name: "Javelin Strings".into(),
            open: true,
            tab: PartTab::Editor,
            editor: Some(snap),
            ..Part::default()
        };
        part.groups = vec!["Strings".into()];
        app.parts.push(part);

        let mut bench = Bench::new((1280.0, 860.0));
        let settle = |b: &mut Bench, a: &mut App| {
            for _ in 0..3 {
                b.frame(Input::default(), &mut |ui| app::view(ui, a).el);
            }
        };
        let click_id = |b: &mut Bench, a: &mut App, id: &str| -> Vec<Action> {
            let p = centre(b.rect(id));
            let mut acts = Vec::new();
            b.hover(p, &mut |ui| {
                let r = app::view(ui, a);
                acts.extend(r.changed);
                r.el
            });
            b.press(p, &mut |ui| {
                let r = app::view(ui, a);
                acts.extend(r.changed);
                r.el
            });
            b.release(p, &mut |ui| {
                let r = app::view(ui, a);
                acts.extend(r.changed);
                r.el
            });
            acts
        };

        settle(&mut bench, &mut app);
        let wide_pix = bench.render(1.0);
        assert!(wide_pix.width() > 0 && wide_pix.height() > 0);

        // + Bus emits AddBus
        let acts = click_id(&mut bench, &mut app, "ed-0-fxc-bus-add");
        assert!(acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::AddBus { .. },
                ..
            }
        )));

        // Signal target Bus badge cycles group 0 -> bus 1 via SetGroupSource
        let acts = click_id(&mut bench, &mut app, "ed-0-fxc-sig-0-bus");
        assert!(acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::SetGroupSource {
                    group: 0,
                    bus: 1,
                    ..
                },
                ..
            }
        )));

        // Right Inspector Bypass All emits SetEffectBypass for both populated slots on Bus 0
        let acts = click_id(&mut bench, &mut app, "ed-0-fxc-insp-bypass-all");
        let bypassed_slots: Vec<u8> = acts
            .iter()
            .filter_map(|a| match a {
                Action::Edit {
                    part: 0,
                    op:
                        EditOp::SetEffectBypass {
                            slot,
                            bypassed: true,
                            ..
                        },
                    ..
                } => Some(*slot),
                _ => None,
            })
            .collect();
        assert_eq!(bypassed_slots, vec![0, 1]);

        // Select Bus 1 in the bus routing strip -> Remove Bus button appears and emits RemoveBus(1)
        let _ = click_id(&mut bench, &mut app, "ed-0-fxc-scope-bus-1");
        settle(&mut bench, &mut app);
        assert_eq!(app.view.editor_selection.active_rack, EditorRack::Bus(1));
        let acts = click_id(&mut bench, &mut app, "ed-0-bus-1-rem");
        assert!(acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::RemoveBus { bus: 1 },
                ..
            }
        )));
    }
}
