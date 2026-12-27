//! Every bus of the instrument as one compact row, in `Setup` while a bus is selected:
//! name, output, level, pan, effect count, `S M`, remove. The selected bus shows its inserts and
//! sends right under its row.

use kontra_design::ui::{self, ParamKind, PressTone, TextSize, TextTone};
use kontra_design::{CONTROL, Icon, activated};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorRack, EditorSelection, EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{ScalarValue, Tokens, Tone};

use super::super::Action;
use super::fx_chain::{OUT_LABELS, bus_inserts, level};
use super::fx_stack::is_loaded;
use super::tree::bus_switches;
use super::widgets::{WorkbenchUiState, bus_color, drag_tx_id, emit_edit, format_pan};

/// The least a bus's name keeps.
const NAME_W: f32 = CONTROL * 3.0;
/// The columns, the same in every row, so that the eye runs down one value.
const OUTPUT_W: f32 = CONTROL * 3.0;
const LEVEL_W: f32 = CONTROL * 5.0;
const PAN_W: f32 = CONTROL * 4.0;

/// The `Buses` section of `Setup`. `picked` is the bus that stands open.
#[allow(clippy::too_many_arguments)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    picked: usize,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    out: &mut Vec<Action>,
) -> El {
    let id = format!("ed-{part}-bus-add");
    let add = ui::press(ui, t, id, Some(Icon::Plus), "Add bus", PressTone::Quiet);
    if add.changed {
        let name = format!("Bus {}", snap.buses.len() + 1);
        emit_edit(out, part, 0, EditOp::AddBus { name });
    }
    let mut rows = Vec::with_capacity(snap.buses.len());
    for bus in &snap.buses {
        let open = bus.index == picked;
        rows.push(bus_row(ui, t, snap, part, bus, open, selection, out));
        if open {
            rows.extend(bus_inserts(ui, t, snap, part, bus, selection, state, out));
            rows.extend(sends(ui, t, part, bus, out));
        }
    }
    ui::section(t, "Buses", add.el, ui::down(t, rows)).id(format!("ed-{part}-bus-rows"))
}

#[allow(clippy::too_many_arguments)]
fn bus_row(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    part: usize,
    bus: &EditorBus,
    open: bool,
    selection: &mut EditorSelection,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    let row_id = format!("ed-{part}-bus-{}", bus.index);
    let id = |what: &str| format!("{row_id}-{what}");
    let index = bus.index;
    let mut select = |bus: usize| {
        selection.scope = EditScope::Bus { part: part_u8, bus };
        selection.active_rack = EditorRack::Bus(bus);
    };
    if activated(ui, &row_id) {
        select(index);
    }

    let mut output = usize::from(bus.output).min(OUT_LABELS.len() - 1);
    let pick = ui::pick(ui, t, &id("out-sel"), "Output", &mut output, &OUT_LABELS);
    if pick.changed {
        let output = u8::try_from(output).unwrap_or(0);
        emit_edit(out, part, 0, EditOp::SetBusOutput { bus: index, output });
    }

    // The column says what a value is: a word in each row would say it once per bus.
    let mut volume = f64::from(bus.volume_db);
    let mut v = level(id("vol"), &mut volume, 12.0, 0.0)
        .label("")
        .description("Volume");
    let vol = ui::param(ui, t, ParamKind::Level, &mut v, None);
    drop(v);
    let mut pan = f64::from(bus.pan);
    let mut v = ScalarValue::new(id("pan"), &mut pan, -1.0..=1.0)
        .label("")
        .description("Pan")
        .default(0.0)
        .bipolar(true)
        .format(format_pan)
        .no_parse()
        .widest_text("L100");
    let pan_bar = ui::param(ui, t, ParamKind::Bar, &mut v, None);
    drop(v);
    if vol.changed || pan_bar.changed {
        // The value that was not dragged goes back as it came, unrounded.
        let op = EditOp::SetBusMix {
            bus: index,
            volume_db: if vol.changed {
                volume as f32
            } else {
                bus.volume_db
            },
            pan: if pan_bar.changed { pan as f32 } else { bus.pan },
        };
        let tx = drag_tx_id(part, 21, index, usize::from(pan_bar.changed));
        emit_edit(out, part, tx, op);
    }

    let mut end = Vec::from(bus_switches(ui, t, part, &row_id, bus, out));
    // The main bus stays; its row keeps the room, so the switches stand in one column.
    end.push(if index > 0 && snap.buses.len() > 1 {
        let icon = Some(Icon::Close);
        let rem = ui::press(ui, t, id("rem"), icon, "Remove bus", PressTone::Danger);
        if rem.changed {
            emit_edit(out, part, 0, EditOp::RemoveBus { bus: index });
            if open {
                select(0);
            }
        }
        rem.el
    } else {
        row([])
    });

    let (mark, tone) = if bus.muted {
        (t.tone(Tone::Dim), TextTone::Secondary)
    } else {
        (bus_color(index), TextTone::Primary)
    };
    let name = row([ui::text(t, &bus.name, TextSize::Body, tone)])
        .align(Align::Center)
        .min_w(NAME_W)
        .flex(1.0)
        .tip(bus.name.clone());
    let rack = EditorRack::Bus(index);
    let loaded = snap
        .effects
        .iter()
        .filter(|e| e.rack == rack && is_loaded(e))
        .count();
    let effects = ui::num(t, format!("{loaded} FX"), "00 FX").id(id("fx-count"));
    let output = pick.el.w(OUTPUT_W).shrink(0);
    let vol = vol.el.w(LEVEL_W).shrink(0);
    let pan = pan_bar.el.w(PAN_W).shrink(0);
    // Short of room the count leaves, then the output: the right-click menu has it too.
    let line = |cells: Vec<El>| strip_nowrap(t, cells).w(Len::Pct(100.0));
    let lead = fits![
        line(vec![
            name.clone(),
            output.clone(),
            vol.clone(),
            pan.clone(),
            effects
        ]),
        line(vec![name.clone(), output, vol.clone(), pan.clone()]),
        line(vec![name, vol, pan]),
    ]
    .flex(1.0)
    .min_w(0);
    ui::item(t, &row_id, open, Some(mark), lead, ui::tight(end))
        .control(A11y::new(format!("Select bus {}", bus.name), "button"))
}

/// The send levels of `bus`, one bar each.
fn sends(ui: &mut Ui, t: &Tokens, part: usize, bus: &EditorBus, out: &mut Vec<Action>) -> Vec<El> {
    if bus.sends.is_empty() {
        return Vec::new();
    }
    let title = ui::text(t, "Sends", TextSize::Caption, TextTone::Secondary);
    let mut rows = vec![ui::head(t, ui::Plane::Sidebar, title, row([]))];
    for &(send, ref name, level_db) in &bus.sends {
        let id = format!("ed-{part}-bus-{}-send-{send}", bus.index);
        let mut now = f64::from(level_db);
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
