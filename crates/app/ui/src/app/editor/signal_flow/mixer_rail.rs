//! Inspect another channel without rerouting the group or moving its editor.
use kontra_protocol::edit::EditorBus;
use kontra_protocol::mixer::ChannelMode;
use morf_kit_controls::power_toggle_btn;

use super::super::fx_chain::{OUT_LABELS, level};
use super::super::fx_stack::{MAX_SLOTS, is_loaded};
use super::*;
use crate::app::mixer::strip::StripEvents;

const WIDTH: f32 = CONTROL * 6.0;

#[derive(Default)]
struct Rail {
    source: Option<(usize, u64, usize, usize)>,
    channel: Option<usize>,
    requested: Option<Option<usize>>,
    all: bool,
    widths: [Option<f32>; 2],
    menu: bool,
    picker: Option<(EditorRack, u8, ui::PickerState)>,
}

pub(super) fn focus(ui: &mut Ui, part: usize, channel: Option<usize>) {
    *ui.local::<bool>(format!("ed-{part}-sf-hidden")) = false;
    *ui.local::<bool>(format!("ed-{part}-sf-max")) = false;
    let rail = ui.local::<Rail>(format!("ed-{part}-sf-out"));
    rail.requested = Some(channel);
    rail.picker = None;
    rail.menu = false;
    ui.request_frame();
}

#[allow(clippy::too_many_arguments)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    part_u8: u8,
    g: &EditorGroup,
    selection: &mut EditorSelection,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
    p: &Part,
    height: f32,
) -> El {
    let id = format!("ed-{part}-sf-out");
    let mut rail = std::mem::take(ui.local::<Rail>(&id));
    let requested = rail.requested.take();
    let source = Some((p.slot, p.generation, g.index, g.bus));
    if rail.source != source
        || rail
            .channel
            .is_some_and(|i| !snap.buses.iter().any(|b| b.index == i))
    {
        rail = Rail {
            widths: rail.widths,
            source,
            channel: snap
                .buses
                .iter()
                .find(|b| b.index == g.bus)
                .map(|b| b.index),
            all: rail.all && !snap.buses.is_empty(),
            ..Rail::default()
        };
    }
    let mut rows = Vec::new();
    if let Some(channel) = requested {
        rail.channel = channel;
    }
    let room = ui
        .rect(format!("ed-{part}-sf-pane"))
        .map_or(CONTROL * 32., |r| r.w);
    let available = room - BANK_MIN_WIDTH - 3. * SPACE;
    let width = (available * 0.5).clamp(CONTROL * 4.0, CONTROL * 4.75);
    let count = snap.buses.len() + 1;
    let page = ((available / width).floor() as usize)
        .clamp(if available < CONTROL * 7.5 { 1 } else { 2 }, 4)
        .min(count);
    if !snap.buses.is_empty() {
        rows.push(navigator(
            ui,
            t,
            &id,
            &snap.buses,
            &mut rail,
            page,
            overlays,
        ));
    }
    let strip_h = if rows.is_empty() {
        height
    } else {
        height - CONTROL
    };
    let all = rail.all;
    let (width, visible) = if all { (width, page) } else { (WIDTH, 1) };
    use morf_kit_overlay::{Edge, splitter};
    let key = format!("{id}-edge");
    let min = CONTROL * 4.;
    let max = (available / visible as f32).clamp(min, CONTROL * 12.);
    let default = width.clamp(min, max);
    let [single, grid] = &mut rail.widths;
    let custom = if all { grid } else { single };
    let before = custom.unwrap_or(default).clamp(min, max) * visible as f32;
    let mut total = before;
    let edge = splitter(
        &key,
        &mut total,
        Edge::Right,
        min * visible as f32..=max * visible as f32,
    )
    .default_size(default * visible as f32)
    .el(ui, t)
    .tip("Drag to size channels, double-click to reset");
    let width = total / visible as f32;
    if ui.double_click(&key) {
        *custom = None;
    } else if (total - before).abs() > 0.01 {
        *custom = Some(width);
    }
    let selected = rail.position(&snap.buses);
    let start = (selected / visible * visible).min(count - visible);
    // Only show insert rows used by a visible bus. Keep actual slot numbers for edits.
    let mut slots = 0u8;
    if all {
        for fx in &snap.effects {
            if let EditorRack::Bus(index) = fx.rack
                && fx.slot < MAX_SLOTS
                && is_loaded(fx)
                && snap
                    .buses
                    .iter()
                    .skip(start)
                    .take(visible)
                    .any(|b| b.index == index)
            {
                slots |= 1 << fx.slot;
            }
        }
    }
    let mut specs = Vec::with_capacity(visible);
    for pos in start..start + visible {
        let bus = snap.buses.get(pos);
        let chosen = pos == selected;
        let prefix = bus.map_or_else(
            || format!("{id}-main"),
            |bus| format!("{id}-bus-{}", bus.index),
        );
        let mut spec = if let Some(bus) = bus {
            let kind = if bus.index == g.bus {
                "Group out"
            } else {
                "Compare"
            };
            let mut spec = StripSpec::channel(&prefix, &bus.name, kind, strip_h);
            spec.color = Some(bus_color(bus.index));
            spec.selected = Some(false);
            spec.volume_db = f64::from(bus.volume_db);
            let live = p
                .mixer
                .strips
                .iter()
                .find(|s| s.bus.map(usize::from) == Some(bus.index));
            spec.mono = live.is_some_and(|s| s.mode == ChannelMode::Mono);
            spec.levels = live
                .and_then(|s| s.meter_bus)
                .and_then(|meter| p.level.get(1 + usize::from(meter)))
                .map(|pair| pair.map(|v| v as f32));
            spec.pan = PanSlot::Editable {
                id: format!("{prefix}-pan"),
                value: f64::from(bus.pan),
            };
            spec.sm = SmSlot::Toggles {
                solo_id: format!("{prefix}-solo"),
                mute_id: format!("{prefix}-mute"),
                solo_tip: "Solo bus",
                mute_tip: "Mute bus",
                solo: bus.solo,
                mute: bus.muted,
                enabled: true,
            };
            spec.route_el = output(ui, t, &format!("{prefix}-output"), part, p, bus, out);
            spec
        } else {
            let mut spec = StripSpec::channel(&prefix, "Main", "Instrument", strip_h);
            spec.volume_db = f64::from(snap.instrument_volume_db);
            spec.levels = p.level.first().map(|pair| pair.map(|v| v as f32));
            spec.pan = PanSlot::Editable {
                id: format!("{prefix}-pan"),
                value: f64::from(snap.instrument_pan),
            };
            let SmSlot::Toggles { solo, mute, .. } = &mut spec.sm;
            *solo = p.solo;
            *mute = p.mute;
            spec.selected = Some(false);
            spec.route_el = output_label(t, &format!("st.{}", p.output.max(1)));
            spec
        };
        let (bay, bay_h) = devices(
            ui,
            t,
            snap,
            part,
            part_u8,
            bus,
            &prefix,
            selection,
            slots,
            &mut rail.picker,
            overlays,
            out,
        );
        spec.fx_bay = bay;
        let limit = (strip_h - ui::STRIP_CHROME - CONTROL * 4.).max(CONTROL);
        spec.fx_h = bay_h.min(if all {
            limit.min(CONTROL * 12.)
        } else {
            limit.min(strip_h * 0.4)
        });
        spec.width = width;
        spec.trailing_seam = pos + 1 < start + visible;
        if all {
            spec.selected = Some(chosen);
        }
        specs.push((bus, spec));
    }
    // Keep unity at the same height on every channel in the comparison.
    let bay_h = specs
        .iter()
        .map(|(_, spec)| spec.fx_h)
        .fold(0.0_f32, f32::max);
    let mut strips = Vec::with_capacity(specs.len());
    for (bus, mut spec) in specs {
        spec.fx_h = bay_h;
        spec.meter_w = CONTROL * 2.5;
        spec.show_db_scale = strips.is_empty();
        spec.fader_h = (strip_h - ui::STRIP_CHROME - spec.fx_h).max(CONTROL * 3.0);
        spec.full_h = spec.fader_h + ui::STRIP_CHROME + spec.fx_h;
        let db = crate::app::db(spec.volume_db);
        spec.badge = Some(if all {
            ui::num(t, db.trim_end_matches(" dB"), "-60.0").tip(db)
        } else {
            ui::num(t, db, "-60.0 dB").pad((TIGHT, 0.0))
        });
        let (strip, ev) = render_channel_strip(ui, t, spec, overlays);
        strips.push(strip);
        if ev.head_hit {
            if all {
                rail.channel = bus.map(|b| b.index);
                rail.all = false;
            } else if bus.is_some() {
                rail.menu = true;
            } else {
                selection.scope = EditScope::Rack {
                    part: part_u8,
                    rack: EditorRack::Main,
                };
                selection.active_rack = EditorRack::Main;
                selection.rack_fx_slot = snap
                    .effects
                    .iter()
                    .find(|e| e.rack == EditorRack::Main && is_loaded(e))
                    .map_or(0, |e| e.slot);
                selection.pillar = EditorPillar::Processing;
            }
            ui.request_frame();
        }
        apply_events(part, bus, p, snap, out, ev);
    }
    *ui.local::<Rail>(&id) = rail;
    rows.push(row(strips).min_h(0).flex(1.0));
    let channels = col(rows)
        .align(Align::Stretch)
        .align_self(Align::Stretch)
        .w(width * visible as f32)
        .min_h(0)
        .shrink(0)
        .id(id);
    row([edge, channels])
        .align(Align::Stretch)
        .min_h(0)
        .shrink(0)
}

fn apply_events(
    part: usize,
    bus: Option<&EditorBus>,
    p: &Part,
    snap: &EditorSnapshot,
    out: &mut Vec<Action>,
    ev: StripEvents,
) {
    if let Some(bus) = bus {
        let index = bus.index;
        if ev.volume.is_some() || ev.pan.is_some() {
            let tx = drag_tx_id(part, 21, index, usize::from(ev.pan.is_some()));
            emit_edit(
                out,
                part,
                tx,
                EditOp::SetBusMix {
                    bus: index,
                    volume_db: ev.volume.map_or(bus.volume_db, |v| v as f32),
                    pan: ev.pan.map_or(bus.pan, |v| v as f32),
                },
            );
        }
        if ev.solo_hit {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetBusSolo {
                    bus: index,
                    solo: !bus.solo,
                },
            );
        }
        if ev.mute_hit {
            emit_edit(
                out,
                part,
                0,
                EditOp::SetBusMute {
                    bus: index,
                    muted: !bus.muted,
                },
            );
        }
    } else {
        if ev.solo_hit {
            out.push(Action::Solo(part, !p.solo));
        }
        if ev.mute_hit {
            out.push(Action::Mute(part, !p.mute));
        }
        if ev.volume.is_some() || ev.pan.is_some() {
            emit_edit(
                out,
                part,
                drag_tx_id(part, 1, 0, usize::from(ev.pan.is_some())),
                EditOp::SetInstrumentMix {
                    volume_db: ev.volume.map_or(snap.instrument_volume_db, |v| v as f32),
                    pan: ev.pan.map_or(snap.instrument_pan, |v| v as f32),
                    tune_semitones: snap.instrument_tune_semitones,
                },
            );
        }
    }
}

impl Rail {
    fn position(&self, buses: &[EditorBus]) -> usize {
        buses
            .iter()
            .position(|b| Some(b.index) == self.channel)
            .unwrap_or(buses.len())
    }
}

fn navigator(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    buses: &[EditorBus],
    rail: &mut Rail,
    page: usize,
    overlays: &mut Vec<El>,
) -> El {
    let n = buses.len() + 1;
    let position = rail.position(buses);
    let compare = ui::press(
        ui,
        t,
        format!("{id}-all"),
        Some(if rail.all { Icon::Cards } else { Icon::Mixer }),
        if rail.all {
            "Show one channel"
        } else {
            "Compare mixer channels"
        },
        PressTone::Quiet,
    );
    let changed = compare.changed;
    if changed {
        rail.all = !rail.all;
    }
    let all = compare.el;
    let start = position / page * page;
    let prev = ui::press(
        ui,
        t,
        format!("{id}-prev"),
        Some(Icon::Left),
        if rail.all {
            "Previous channels"
        } else {
            "Previous channel"
        },
        PressTone::Quiet,
    );
    let next = ui::press(
        ui,
        t,
        format!("{id}-next"),
        Some(Icon::Right),
        if rail.all {
            "Next channels"
        } else {
            "Next channel"
        },
        PressTone::Quiet,
    );
    let anchor = format!("{id}-choose");
    let label = if rail.all {
        let first = start.min(n - page);
        format!("{}–{} / {n}", first + 1, first + page)
    } else {
        format!("{} / {n}", position + 1)
    };
    let choose = ui::press(ui, t, &anchor, None, &label, PressTone::Quiet);
    if choose.changed {
        rail.menu = !rail.menu;
    }
    let mut target = if prev.changed {
        Some((if rail.all { start } else { position } + n - 1) % n)
    } else if next.changed {
        Some(if rail.all {
            if start + page >= n { 0 } else { start + page }
        } else {
            (position + 1) % n
        })
    } else {
        None
    };
    if rail.menu {
        let names: Vec<_> = buses
            .iter()
            .map(|b| b.name.as_str())
            .chain(["Instrument"])
            .collect();
        let menu = kontra_design::menu(ui, &mut rail.menu, &anchor, &names, Some(position));
        if menu.changed.is_some() {
            rail.all = false;
        }
        target = menu.changed.or(target);
        overlays.push(menu.el);
    }
    if let Some(pos) = target {
        rail.channel = buses.get(pos).map(|b| b.index);
    }
    if changed || target.is_some() {
        rail.picker = None;
        ui.request_frame();
    }
    ui::region(
        t,
        Plane::Sidebar,
        row![
            prev.el,
            choose.el.flex(1.0).min_w(0).tip("Choose channel"),
            next.el,
            all
        ],
    )
    .h(CONTROL)
    .shrink(0)
}

pub(in crate::app::editor) fn output_choices(p: &Part, bus: &EditorBus) -> Vec<&'static str> {
    let base = p.output.max(1);
    let pairs = p
        .mixer
        .stems
        .min((OUT_LABELS.len() as u8 + 1).saturating_sub(base));
    if pairs <= 1 || bus.output >= pairs {
        return Vec::new();
    }
    (0..pairs)
        .map(|offset| graph::format_bus_output(offset, base))
        .collect()
}

pub(in crate::app::editor) fn output(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    part: usize,
    p: &Part,
    bus: &EditorBus,
    out: &mut Vec<Action>,
) -> El {
    let options = output_choices(p, bus);
    if options.is_empty() {
        return output_label(t, graph::format_bus_output(bus.output, p.output.max(1))).id(id);
    }
    let mut route = usize::from(bus.output);
    let selector = ui::pick(ui, t, id, "Bus output", &mut route, &options);
    if selector.changed {
        emit_edit(
            out,
            part,
            0,
            EditOp::SetBusOutput {
                bus: bus.index,
                output: route as u8,
            },
        );
    }
    selector.el.min_w(0).grow(1)
}

#[allow(clippy::too_many_arguments)]
fn devices(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    part_u8: u8,
    bus: Option<&EditorBus>,
    prefix: &str,
    selection: &mut EditorSelection,
    slots: u8,
    picker: &mut Option<(EditorRack, u8, ui::PickerState)>,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> (El, f32) {
    let mut rows = Vec::new();
    let title = |name: &str| ui::text(t, name, TextSize::Caption, TextTone::Secondary);
    let mut rack_rows = |rack: EditorRack, prefix: &str, section: &'static str| {
        let scope = EditScope::Rack {
            part: part_u8,
            rack,
        };
        let mut effects: Vec<_> = snap
            .effects
            .iter()
            .filter(|e| e.rack == rack && is_loaded(e))
            .collect();
        effects.sort_by_key(|e| e.slot);
        let cells = slots > 0 && matches!(rack, EditorRack::Bus(_));
        // A missing cell already has a picker for that position. Prefer appending.
        let last = effects.last().map_or(0, |fx| fx.slot.saturating_add(1));
        let free = (last..MAX_SLOTS)
            .chain(0..last.min(MAX_SLOTS))
            .find(|&slot| {
                if cells {
                    slots & (1 << slot) == 0
                } else {
                    !effects.iter().any(|e| e.slot == slot)
                }
            });
        let mut add_at = |ui: &mut Ui, out: &mut Vec<Action>, slot: u8, anchor: String| {
            let button = ui::press(
                ui,
                t,
                &anchor,
                Some(Icon::Plus),
                &format!("Add effect to {section}"),
                PressTone::Quiet,
            );
            if button.changed {
                let mut state = ui::PickerState::default();
                state.show();
                *picker = Some((rack, slot, state));
            }
            if let Some((index, target, state)) = picker
                && *index == rack
                && *target == slot
                && state.open
            {
                let kinds = effect_catalog(Some(snap));
                let (popup, choice) = ui::effect_picker(ui, t, &anchor, state, &kinds);
                overlays.push(popup);
                if let Some(kind) = choice.and_then(|i| kinds.get(i)) {
                    emit_edit(
                        out,
                        part,
                        0,
                        EditOp::InsertEffect {
                            scope,
                            slot,
                            effect_kind: kind.name.to_owned(),
                        },
                    );
                }
            }
            button.el
        };
        let add = if let Some(slot) = free {
            add_at(ui, out, slot, format!("{prefix}-add"))
        } else if effects.len() >= usize::from(MAX_SLOTS) {
            title("Full")
        } else {
            row([])
        };
        rows.push(ui::head(t, Plane::Sidebar, title(section), add));
        for slot in 0..MAX_SLOTS {
            let Some(fx) = effects.iter().find(|fx| fx.slot == slot) else {
                if cells && slots & (1 << slot) != 0 {
                    let id = format!("{prefix}-empty-{slot}");
                    let add = add_at(ui, out, slot, format!("{id}-add"));
                    rows.push(
                        ui::head(t, Plane::Sidebar, mono(t, &format!("{:02}", slot + 1)), add)
                            .h(CONTROL)
                            .shrink(0)
                            .id(id),
                    );
                }
                continue;
            };
            let id = format!("{prefix}-fx-{slot}");
            let tip = if fx.bypassed {
                "Enable effect"
            } else {
                "Bypass effect"
            };
            let (power, hit) = power_toggle_btn(ui, t, format!("{id}-bypass"), tip, !fx.bypassed);
            if hit {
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
            } else if activated(ui, &id) {
                selection.scope = scope;
                selection.active_rack = rack;
                selection.rack_fx_slot = slot;
                selection.pillar = EditorPillar::Processing;
            }
            let tone = if fx.bypassed {
                TextTone::Secondary
            } else {
                TextTone::Primary
            };
            let name = ui::text(t, &fx.kind, TextSize::Body, tone);
            rows.push(
                ui::item_focused(ui, t, &id, false, None, name, power)
                    .h(CONTROL)
                    .shrink(0)
                    .tip(fx.kind.clone())
                    .control(A11y::new(format!("Edit {}", fx.kind), "button")),
            );
        }
    };
    if let Some(bus) = bus {
        rack_rows(EditorRack::Bus(bus.index), prefix, "Inserts");
        if !bus.sends.is_empty() {
            rows.push(ui::head(t, Plane::Sidebar, title("Sends"), row([])));
        }
        for &(send, _, ref name, db) in &bus.sends {
            let mut now = f64::from(db);
            let mut value =
                level(format!("{prefix}-send-{send}"), &mut now, 6.0, -60.0).label(name.clone());
            let bar = ui::param(ui, t, ParamKind::Level, &mut value, None);
            drop(value);
            if bar.changed {
                let tx = drag_tx_id(part, 22, bus.index, usize::from(send));
                emit_edit(
                    out,
                    part,
                    tx,
                    EditOp::SetBusSend {
                        bus: bus.index,
                        send,
                        level_db: now as f32,
                    },
                );
            }
            rows.push(bar.el.h(CONTROL).shrink(0).tip(name.clone()));
        }
    } else {
        rack_rows(EditorRack::Inserts, &format!("{prefix}-ins"), "Inserts");
        rack_rows(EditorRack::Sends, &format!("{prefix}-snd"), "Parallel");
        rack_rows(EditorRack::Main, &format!("{prefix}-mst"), "Main");
    }
    let h = rows.len() as f32 * CONTROL;
    (
        col(rows)
            .align(Align::Stretch)
            .scroll_y()
            .scroll_key(format!("{prefix}-devices"))
            .min_h(0)
            .flex(1.0),
        h,
    )
}
