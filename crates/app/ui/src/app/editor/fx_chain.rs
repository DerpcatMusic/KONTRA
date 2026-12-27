//! Edit → FX: the way of the signal along the top, the effects of the stage picked there, and every
//! bus as a channel strip on the shelf below.
//!
//! The strips are the mixer's own ([`render_channel_strip`]). Where the mixer dock shows this part's
//! buses already, the shelf stays away: a bus has one fader on the screen.

use kontra_design::icons::Icon;
use kontra_design::ui::{self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, TIGHT, a11y_button};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorEffectSlot, EditorGroup, EditorRack, EditorSelection,
    EditorSnapshot,
};
use kontra_protocol::mixer::MixerStrip;
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Face, ScalarValue, Tokens, Tone, Type, activated, label};
use morf_kit_controls::power_toggle_btn;

use super::super::mixer::strip::{PanSlot, SmSlot, StripSpec, fx_summary, render_channel_strip};
use super::super::{Action, Part, View};
use super::beside_thumb;
use super::fx_stack::{self, count_active, is_loaded};
use super::modulation::typed;
use super::widgets::{WorkbenchUiState, bus_color, drag_tx_id, emit_edit, selected_group};

pub(super) const OUT_LABELS: [&str; 16] = [
    "st.1", "st.2", "st.3", "st.4", "st.5", "st.6", "st.7", "st.8", "st.9", "st.10", "st.11",
    "st.12", "st.13", "st.14", "st.15", "st.16",
];

/// The share of the page the strips take, and the most they grow to.
const SHELF_SHARE: f32 = 0.42;
const SHELF_MOST: f32 = CONTROL * 11.0;
/// The least the effects keep over the shelf.
const STACK_LEAST: f32 = CONTROL * 7.0;

/// The `Edit → FX` page.
#[allow(clippy::too_many_arguments)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    p: &Part,
    v: &mut View,
    part: usize,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let selection = &mut v.editor_selection;
    let bar = stage_bar(ui, t, snap, part, selection, out);
    let pane = ui
        .rect(format!("ed-{part}-main-scroll"))
        .map_or(CONTROL * 22.0, |r| r.h);

    let mut overlays = Vec::new();
    // The dock shows the same buses while this part is unfolded in it.
    let docked = v.mixer_open && p.mixer_expanded && !p.mixer.is_empty();
    let shelf = (!docked && !snap.buses.is_empty())
        .then(|| bus_shelf(ui, t, snap, part, p, selection, pane, &mut overlays, out));

    let rack = selection.active_rack;
    let scope = EditScope::Rack {
        part: u8::try_from(part).unwrap_or(0),
        rack,
    };
    let (effects, picker) = fx_stack::render_rack_stack(
        ui,
        t,
        snap,
        part,
        rack,
        scope,
        &format!("ed-{part}-fxc-rack"),
        &mut selection.rack_fx_slot,
        selection.edit_all_groups,
        state,
        out,
    );
    let mut body = vec![effects];
    if let EditorRack::Bus(b) = rack
        && let Some(bus) = snap.buses.iter().find(|x| x.index == b)
        && !bus.sends.is_empty()
    {
        let sends = bus_sends(ui, t, part, bus, out);
        body.push(ui::section(
            t,
            "Sends",
            row([]),
            ui::fields(t, CONTROL * 6.0, sends),
        ));
    }
    let (shelf, shelf_h) = shelf.map_or((None, 0.0), |(el, h)| (Some(el), h));
    let body_h = (pane - CONTROL - shelf_h - t.stroke.hairline * 2.0).max(STACK_LEAST);
    let body = ui::region(
        t,
        Plane::Stage,
        beside_thumb(col(body).align(Align::Stretch)),
    )
    .h(body_h)
    .shrink(0)
    .scroll_y()
    .id(format!("ed-{part}-fxc-scroll"));

    let page = ui::down(t, [bar, body].into_iter().chain(shelf))
        .w(Len::Fill)
        .min_h(pane);
    stack(
        std::iter::once(page)
            .chain(overlays)
            .chain(std::iter::once(picker)),
    )
    .w(Len::Fill)
}

/// A bus by its name, or by its number where it has none.
fn bus_name(bus: &EditorBus) -> String {
    if bus.name.is_empty() {
        format!("Bus {}", bus.index + 1)
    } else {
        bus.name.clone()
    }
}

/// `Group → Bus → Output`, then the racks beside that way, each with the count of its effects. At the
/// right, where a picked group plays.
fn stage_bar(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let group = resolve_active_group(snap, selection);
    let bus = resolve_active_bus(snap, selection, group);

    let mut stage = |id: &str, name: String, rack: EditorRack, scope: EditScope| {
        let n = count_active(snap, rack);
        let name = if n > 0 {
            format!("{name} \u{b7} {n}")
        } else {
            name
        };
        let mut on = selection.active_rack == rack;
        let r = ui::switch(
            ui,
            t,
            format!("ed-{part}-fxc-crumb-{id}"),
            SwitchKind::Plain,
            &name,
            &mut on,
            true,
        );
        if r.changed {
            selection.active_rack = rack;
            selection.scope = scope;
        }
        r.el
    };
    let of = |rack| EditScope::Rack {
        part: part_u8,
        rack,
    };
    let mut way = Vec::with_capacity(5);
    if let Some(g) = group {
        let scope = EditScope::Group {
            part: part_u8,
            group: g.index,
        };
        let name = if g.name.is_empty() {
            format!("Group {}", g.index + 1)
        } else {
            g.name.clone()
        };
        way.push(
            stage("group", name, EditorRack::Group(g.index), scope).tip("Effects of the group"),
        );
        way.push(arrow(t));
    }
    if let Some(b) = bus {
        let scope = EditScope::Bus {
            part: part_u8,
            bus: b.index,
        };
        way.push(
            stage("bus", bus_name(b), EditorRack::Bus(b.index), scope).tip("Effects of the bus"),
        );
        way.push(arrow(t));
    }
    way.push(stage(
        "main",
        "Output".to_owned(),
        EditorRack::Main,
        of(EditorRack::Main),
    ));
    let beside = [
        stage(
            "inserts",
            "Inserts".to_owned(),
            EditorRack::Inserts,
            of(EditorRack::Inserts),
        ),
        stage(
            "sends",
            "Sends".to_owned(),
            EditorRack::Sends,
            of(EditorRack::Sends),
        ),
    ];
    let start = ui::across(
        t,
        [
            row(way).align(Align::Center).shrink(0),
            row(beside).align(Align::Center).shrink(0),
        ],
    )
    .scroll_x()
    .no_scrollbar()
    .id(format!("ed-{part}-fxc-scope"));

    let end = match (selection.active_rack, group) {
        (EditorRack::Group(_), Some(g)) if snap.buses.len() > 1 => {
            group_route(ui, t, snap, part, g, out)
        }
        _ => row([]),
    };
    ui::head(t, Plane::Panel, start, end)
}

fn arrow(t: &Tokens) -> El {
    let arrow = label(t, "\u{2192}")
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .shrink(0);
    row([arrow]).center().pad((TIGHT, 0.0)).h(CONTROL).shrink(0)
}

/// The bus a group plays into.
fn group_route(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    g: &EditorGroup,
    out: &mut Vec<Action>,
) -> El {
    let names: Vec<String> = snap.buses.iter().map(bus_name).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut at = snap
        .buses
        .iter()
        .position(|b| b.index == g.bus)
        .unwrap_or(0);
    let id = format!("ed-{part}-fxc-route");
    let pick = ui::pick(ui, t, &id, "Bus of the group", &mut at, &names);
    if pick.changed
        && let Some(bus) = snap.buses.get(at)
    {
        let op = EditOp::SetGroupSource {
            group: g.index,
            keytrack: g.keytrack,
            speed: g.speed,
            bus: bus.index,
        };
        emit_edit(out, part, 0, op);
    }
    strip_nowrap(t, [fact(t, "Plays into"), pick.el])
}

fn resolve_active_group<'a>(
    snap: &'a EditorSnapshot,
    selection: &EditorSelection,
) -> Option<&'a EditorGroup> {
    if let EditorRack::Group(g) = selection.active_rack
        && let Some(found) = snap.groups.iter().find(|x| x.index == g)
    {
        return Some(found);
    }
    if let Some(g) = selected_group(selection)
        && let Some(found) = snap.groups.iter().find(|x| x.index == g)
    {
        return Some(found);
    }
    if let EditorRack::Bus(b) = selection.active_rack
        && let Some(found) = snap.groups.iter().find(|x| x.bus == b)
    {
        return Some(found);
    }
    snap.groups.first()
}

fn resolve_active_bus<'a>(
    snap: &'a EditorSnapshot,
    selection: &EditorSelection,
    active_group: Option<&EditorGroup>,
) -> Option<&'a EditorBus> {
    if let EditorRack::Bus(b) = selection.active_rack
        && let Some(found) = snap.buses.iter().find(|x| x.index == b)
    {
        return Some(found);
    }
    if let Some(g) = active_group
        && let Some(found) = snap.buses.iter().find(|x| x.index == g.bus)
    {
        return Some(found);
    }
    snap.buses.first()
}

/// Which of `count` strips, each `w` wide, are in view, with one more at either side.
fn shown_strips(count: usize, w: f32, scrolled: f32, room: f32) -> std::ops::Range<usize> {
    let first = (scrolled / w).floor().max(1.0) as usize - 1;
    let last = ((scrolled + room) / w).ceil().max(0.0) as usize + 1;
    first.min(count)..last.min(count)
}

/// Every bus as a channel strip, side by side. Returns the shelf and its height.
#[allow(clippy::too_many_arguments)]
fn bus_shelf(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    p: &Part,
    selection: &mut EditorSelection,
    pane: f32,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> (El, f32) {
    let folded_id = format!("ed-{part}-fxc-shelf-folded");
    let folded = *ui.local::<bool>(folded_id.as_str());
    let add = ui::press(
        ui,
        t,
        format!("ed-{part}-fxc-bus-add"),
        None,
        "+ Bus",
        PressTone::Quiet,
    );
    if add.changed {
        let name = format!("Bus {}", snap.buses.len() + 1);
        emit_edit(out, part, 0, EditOp::AddBus { name });
    }
    let fold = ui::press(
        ui,
        t,
        format!("ed-{part}-fxc-shelf-fold"),
        Some(if folded { Icon::Up } else { Icon::Down }),
        if folded {
            "Show the buses"
        } else {
            "Hide the buses"
        },
        PressTone::Quiet,
    );
    if fold.changed {
        *ui.local::<bool>(folded_id.as_str()) = !folded;
    }
    let count = ui::num(t, snap.buses.len().to_string(), "00");
    let head = ui::head(
        t,
        Plane::Panel,
        strip_nowrap(t, [fact(t, "Buses"), count]),
        ui::across(t, [add.el, fold.el]),
    );
    let id = format!("ed-{part}-fxc-shelf");
    if folded {
        return (ui::region(t, Plane::Panel, head).id(id), CONTROL);
    }

    let strip_h = (pane * SHELF_SHARE).min(SHELF_MOST) - CONTROL;
    let measure = StripSpec::channel("", "", "", strip_h);
    let (w, full_h) = (measure.width, measure.full_h);
    let scroll_id = format!("{id}-scroll");
    let room = ui.rect(scroll_id.as_str()).map_or(CONTROL * 40.0, |r| r.w);
    // A bus picked elsewhere comes into view.
    let followed_id = format!("{id}-followed");
    let followed = ui.local::<Option<EditorRack>>(followed_id.as_str());
    if followed.replace(selection.active_rack) != Some(selection.active_rack)
        && let EditorRack::Bus(b) = selection.active_rack
        && let Some(at) = snap.buses.iter().position(|x| x.index == b)
    {
        let (left, scrolled) = (at as f32 * w, ui.scroll_x(scroll_id.as_str()));
        if left < scrolled {
            ui.set_scroll_x(scroll_id.as_str(), left);
        } else if left + w > scrolled + room {
            ui.set_scroll_x(scroll_id.as_str(), left + w - room);
        }
    }
    let shown = shown_strips(snap.buses.len(), w, ui.scroll_x(scroll_id.as_str()), room);
    let blank = |n: usize| block(w * n as f32, full_h).shrink(0);
    let mut strips = vec![blank(shown.start)];
    for bus in snap.buses.get(shown.clone()).unwrap_or_default() {
        strips.push(bus_strip(
            ui, t, snap, part, p, bus, strip_h, selection, overlays, out,
        ));
    }
    strips.push(blank(snap.buses.len() - shown.end));
    let strips = row(strips)
        .align(Align::Start)
        .h(full_h)
        .w(Len::Fill)
        .scroll_x()
        .no_scrollbar()
        .id(scroll_id);
    let el = ui::region(t, Plane::Sidebar, ui::down(t, [head, strips]))
        .shrink(0)
        .id(id);
    (el, CONTROL + t.stroke.hairline + full_h)
}

#[allow(clippy::too_many_arguments)]
fn bus_strip(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    p: &Part,
    b: &EditorBus,
    height: f32,
    selection: &mut EditorSelection,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let prefix = format!("ed-{part}-fxc-ch-{}", b.index);
    let rack = EditorRack::Bus(b.index);
    let effects: Vec<(&str, bool)> = snap
        .effects
        .iter()
        .filter(|e| e.rack == rack && is_loaded(e))
        .map(|e| (e.kind.as_str(), e.bypassed))
        .collect();
    let mut output = usize::from(b.output.min(15));
    let route_id = format!("{prefix}-route");
    let route = ui::pick(ui, t, &route_id, "Output", &mut output, &OUT_LABELS);
    if route.changed {
        let op = EditOp::SetBusOutput {
            bus: b.index,
            output: u8::try_from(output).unwrap_or(0),
        };
        emit_edit(out, part, 0, op);
    }
    let mut spec = StripSpec::channel(&prefix, bus_name(b), "Bus", height);
    spec.color = Some(bus_color(b.index));
    spec.selected = Some(selection.active_rack == rack);
    spec.volume_db = f64::from(b.volume_db);
    // The part's own meter stands first, then one per bus.
    let mixed = |s: &&MixerStrip| s.bus.is_some_and(|x| usize::from(x) == b.index);
    let meter = p
        .mixer
        .strips
        .iter()
        .find(mixed)
        .map_or(Some(b.index), |s| s.meter_bus.map(usize::from));
    spec.levels = meter
        .and_then(|m| p.level.get(1 + m))
        .map(|&[l, r]| [l as f32, r as f32]);
    spec.fx_bay = fx_summary(t, &effects);
    spec.pan = PanSlot::Editable {
        id: format!("{prefix}-pan"),
        value: f64::from(b.pan),
    };
    spec.sm = SmSlot::Toggles {
        solo_id: format!("{prefix}-solo"),
        mute_id: format!("{prefix}-mute"),
        solo_tip: "Solo bus",
        mute_tip: "Mute bus",
        solo: b.solo,
        mute: b.muted,
        enabled: true,
    };
    spec.route_el = route.el.grow(1.0).min_w(0);
    let (el, ev) = render_channel_strip(ui, t, spec, overlays);
    if ev.head_hit {
        selection.active_rack = rack;
        selection.scope = EditScope::Bus {
            part: u8::try_from(part).unwrap_or(0),
            bus: b.index,
        };
    }
    if ev.volume.is_some() || ev.pan.is_some() {
        let op = EditOp::SetBusMix {
            bus: b.index,
            volume_db: ev.volume.map_or(b.volume_db, |v| v as f32),
            pan: ev.pan.map_or(b.pan, |v| v as f32),
        };
        let tx = drag_tx_id(part, 24, b.index, usize::from(ev.pan.is_some()));
        emit_edit(out, part, tx, op);
    }
    if ev.solo_hit {
        let op = EditOp::SetBusSolo {
            bus: b.index,
            solo: !b.solo,
        };
        emit_edit(out, part, 0, op);
    }
    if ev.mute_hit {
        let op = EditOp::SetBusMute {
            bus: b.index,
            muted: !b.muted,
        };
        emit_edit(out, part, 0, op);
    }
    el.shrink(0)
}

/// What a bus sends to the instrument's send effects, one level each.
fn bus_sends(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    bus: &EditorBus,
    out: &mut Vec<Action>,
) -> Vec<El> {
    let mut rows = Vec::with_capacity(bus.sends.len());
    for &(send, ref name, level_db) in &bus.sends {
        let mut now = f64::from(level_db);
        let id = format!("ed-{part}-bus-{}-send-{send}", bus.index);
        let mut v = level(id, &mut now, 6.0, -60.0).label(name.clone());
        let bar = ui::param(ui, t, ParamKind::Level, &mut v, None);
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
        rows.push(bar.el);
    }
    rows
}

/// The insert effects of one group, embedded inside `Edit → Setup` (`signal_flow.rs`).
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
    let scope = EditScope::Group {
        part: u8::try_from(part).unwrap_or(0),
        group: grp,
    };
    let (body, picker) = fx_stack::render_rack_stack(
        ui,
        t,
        snap,
        part,
        EditorRack::Group(grp),
        scope,
        &format!("ed-{part}-sf-grpfx-{grp}"),
        selected_slot,
        false,
        state,
        out,
    );
    stack([body, picker])
}

/// A level from -60 dB up to `max`.
pub(super) fn level(id: String, db: &mut f64, max: f64, default: f64) -> ScalarValue<'_> {
    ScalarValue::new(id, db, -60.0..=max)
        .default(default)
        .format(|v| format!("{v:+.1} dB"))
        .parse(|s| typed(s, 1.0))
        .widest_text("-60.0 dB")
}

#[allow(clippy::too_many_arguments)]
pub(super) fn bus_inserts(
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
            emit_edit(
                out,
                part,
                0,
                EditOp::SetEffectBypass {
                    scope,
                    slot: fx.slot,
                    bypassed: off,
                },
            );
        }
    }
    let mut rows = vec![ui::head(t, Plane::Sidebar, fact(t, "Inserts"), all.el)];
    for fx in &effects {
        let slot = fx.slot;
        let row_id = id(&format!("fx-{slot}"));
        if activated(ui, &row_id) {
            selection.active_rack = rack;
            selection.rack_fx_slot = slot;
            state.selected_fx_slot = Some(usize::from(slot));
        }
        let number = ui::num(t, (slot + 1).to_string(), "8");
        let hint = if fx.bypassed {
            "Enable FX"
        } else {
            "Bypass FX"
        };
        let (byp, byp_hit) =
            power_toggle_btn(ui, t, id(&format!("fx-byp-{slot}")), hint, !fx.bypassed);
        if byp_hit {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetEffectBypass {
                    scope,
                    slot,
                    bypassed: !fx.bypassed,
                },
            );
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
        let lead = strip_nowrap(t, [number, ui::text(t, &fx.kind, TextSize::Body, tone)]);
        let picked = selection.active_rack == rack && selection.rack_fx_slot == slot;
        rows.push(
            ui::item(
                t,
                &row_id,
                picked,
                None,
                lead,
                row![byp, rem.el].align(Align::Center),
            )
            .control(a11y_button(format!("Edit {}", fx.kind))),
        );
    }
    rows
}

fn fact(t: &Tokens, s: &str) -> El {
    ui::text(t, s, TextSize::Caption, TextTone::Secondary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shelf_builds_only_the_strips_in_view() {
        let (w, room) = (72.0, 700.0);
        let most = (room / w) as usize + 4;
        for at in [0.0, 10.0, 72.0, 5000.0] {
            let shown = shown_strips(200, w, at, room);
            assert!(shown.len() <= most, "{shown:?}");
            assert!(shown.start as f32 * w <= at);
            assert!(shown.end as f32 * w >= at + room);
        }
        assert_eq!(shown_strips(3, w, 0.0, room), 0..3);
    }
}
