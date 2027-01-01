//! Mix & FX Stack Inspector: signal-path stage bar (`Group → Bus → Output | Inserts | Sends`) and
//! the active rack's serial FX stack + bus sends.
//!
//! Active rack is ALWAYS derived from the selected scope via [`derive_active_rack`] — zero stale
//! cross-part/group/bus drift and zero duplicate bus-fader shelf (the Mix console owns faders).

use kontra_design::icons::Icon;
use kontra_design::ui::{self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{CONTROL, TIGHT, a11y_button};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorEffectSlot, EditorGroup, EditorRack, EditorSelection,
    EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{Face, ScalarValue, Tokens, Tone, Type, activated, label};
use morf_kit_controls::power_toggle_btn;

use super::super::{Action, Part, View};
use super::beside_thumb;
use super::fx_stack::{self, count_active, is_loaded};
use super::modulation::typed;
use super::widgets::{WorkbenchUiState, derive_active_rack, drag_tx_id, emit_edit, resolve_group};

pub(super) const OUT_LABELS: [&str; 16] = [
    "st.1", "st.2", "st.3", "st.4", "st.5", "st.6", "st.7", "st.8", "st.9", "st.10", "st.11",
    "st.12", "st.13", "st.14", "st.15", "st.16",
];

/// The least vertical height kept for the FX stack body.
const STACK_LEAST: f32 = CONTROL * 7.0;

/// Reusable FX rack inspector (stage bar + serial FX stack + bus sends) shared by the Mix
/// workspace and direct `EditorPillar::Processing` entry.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn rack_inspector(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    pane_h: f32,
    out: &mut Vec<Action>,
) -> (El, El) {
    // Always derive the active rack cleanly from the current scope so switching parts, groups, or
    // buses can never edit a stale rack.
    if let Some(derived) = derive_active_rack(snap, selection) {
        selection.active_rack = derived;
    }

    let bar = stage_bar(ui, t, snap, part, selection, state, out);
    // Stage bar click may update `selection.scope` and `selection.active_rack`; re-derive cleanly.
    let Some(rack) = derive_active_rack(snap, selection) else {
        let empty = ui::region(
            t,
            Plane::Stage,
            row![fact(t, "Select a group, bus, or rack to inspect effects")]
                .center()
                .h(CONTROL * 3.0),
        );
        let page = ui::down(t, [bar, empty]).w(Len::Fill).min_h(pane_h);
        return (page, row([]).overlay());
    };
    selection.active_rack = rack;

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
    let body_h = (pane_h - CONTROL - t.stroke.hairline * 2.0).max(STACK_LEAST);
    let body = ui::region(
        t,
        Plane::Stage,
        beside_thumb(col(body).align(Align::Stretch)),
    )
    .h(body_h)
    .shrink(0)
    .scroll_y()
    .id(format!("ed-{part}-fxc-scroll"));

    let page = ui::down(t, [bar, body]).w(Len::Fill).min_h(pane_h);
    (page, picker)
}

/// Direct `EditorPillar::Processing` entry mounted by `editor::view`.
#[allow(clippy::too_many_arguments)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    _p: &Part,
    v: &mut View,
    part: usize,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let pane = ui
        .rect(format!("ed-{part}-main-scroll"))
        .map_or(CONTROL * 22.0, |r| r.h);
    let (page, picker) =
        rack_inspector(ui, t, snap, part, &mut v.editor_selection, state, pane, out);
    stack([page, picker]).w(Len::Fill)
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
/// right, where a picked group plays and a quiet `+ Bus` trigger.
fn stage_bar(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    selection: &mut EditorSelection,
    state: &WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let group = resolve_active_group(snap, selection, state);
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

    let mut end_items: Vec<El> = Vec::new();
    if let (EditorRack::Group(_), Some(g)) = (selection.active_rack, group)
        && snap.buses.len() > 1
    {
        end_items.push(group_route(ui, t, snap, part, g, out));
    }
    let add_bus = ui::press(
        ui,
        t,
        format!("ed-{part}-fxc-bus-add"),
        None,
        "+ Bus",
        PressTone::Quiet,
    );
    if add_bus.changed {
        let name = format!("Bus {}", snap.buses.len() + 1);
        emit_edit(out, part, 0, EditOp::AddBus { name });
    }
    end_items.push(add_bus.el.tip("Add an instrument bus"));
    let end = strip_nowrap(t, end_items).align(Align::Center);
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
    state: &WorkbenchUiState,
) -> Option<&'a EditorGroup> {
    if let EditorRack::Group(g) = selection.active_rack
        && let Some(found) = snap.groups.iter().find(|x| x.index == g)
    {
        return Some(found);
    }
    if let Some(g) = resolve_group(snap, selection, state)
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

/// What a bus sends to the instrument's send effects, one level each.
fn bus_sends(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    bus: &EditorBus,
    out: &mut Vec<Action>,
) -> Vec<El> {
    let mut rows = Vec::with_capacity(bus.sends.len());
    for &(send, _, ref name, level_db) in &bus.sends {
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
