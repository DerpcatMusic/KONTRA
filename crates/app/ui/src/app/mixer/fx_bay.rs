//! ONE unified MORF 2 FX bay (4-slot + `+N` overflow popover + Pre/Post send rows)
//! and ONE anchored Small FX UI knob popup, shared across Master, Console, and Patch strips.

use kontra_design::ui::{self, EffectKind, PickerState, Plane, PressTone, TextSize, TextTone};
use kontra_design::{
    Icon, ScalarVal, WEIGHT_SEMIBOLD, a11y_button, activated, glyph, hhair, htight, toggle_popup,
    vtight,
};
use kontra_protocol::edit::{EditorEffectSlot, EditorParam, EditorRack, EditorShape, EditorTaper};
use kontra_protocol::mixer::{
    ConsoleChannel, ConsoleTarget, FxParam, InsertSlot, MixerRack, MixerSend, MixerStrip,
    SendTarget, SlotChoice, SlotEdit,
};
use morf::prelude::*;
use morf_kit::{Face, Tokens, Tone, Type, label};
use morf_kit_controls::send_bar;
use morf_kit_overlay::item;

use super::super::editor::fx_visual::{self, EFFECT_FAMILIES, FxFace, effect_family};
use super::super::{Action, App, OpenFx, db};
use super::{FX_MAX_ROWS, LED_BOX_W, ROW_H, centered_row, run_action_menu, tipped};
use crate::meter;
use crate::theme::{CONTROL, HAIR, MICRO, NOTCH, SPACE, TEXT, TIGHT, ink, secondary};

const SEND_FLOOR_DB: f64 = meter::MIXER_METER_FLOOR_DB;
const FX_PANEL_W: f32 = TEXT * 26.0;
const OVERFLOW_BTN_W: f32 = TEXT * 1.5;
const OVERFLOW_POPUP_W: f32 = TEXT * 15.0;
const FX_POPUP_MAX_H: f32 = CONTROL * 12.0;
const MIXER_FX_PICKER_ID: &str = "mixer-fx-picker";

/// Transient state for the Console Mixer's shared searchable `ui::effect_picker`.
#[derive(Default)]
struct MixerFxPicker {
    anchor: Option<String>,
    state: PickerState,
}

/// Clears any open Console Mixer effect picker (called when the mixer dock closes).
pub(super) fn clear_picker(ui: &mut Ui) {
    let picker = ui.local::<MixerFxPicker>(MIXER_FX_PICKER_ID);
    picker.anchor = None;
    picker.state.close();
}

fn slot_surface(t: &Tokens, inner: El, lit: bool) -> El {
    ui::region(t, if lit { Plane::Control } else { Plane::Well }, inner)
}

fn slot_chip(t: &Tokens, text_str: impl Into<String>, lit: bool, mono: bool) -> El {
    let txt = label(t, text_str)
        .ty(Type::Micro)
        .face(if mono { Face::Mono } else { Face::Body })
        .tone(if lit { Tone::Ink } else { Tone::Dim })
        .el()
        .lines(1);
    slot_surface(t, centered_row(txt, ROW_H), lit).h(ROW_H)
}

#[derive(Clone, Copy)]
enum FxScope {
    Console(ConsoleTarget),
    Patch {
        part: usize,
        strip_rack: Option<MixerRack>,
        bus: Option<u16>,
    },
}

impl FxScope {
    fn open_fx(self, insert: &InsertSlot) -> Option<OpenFx> {
        match self {
            Self::Console(target) => Some(OpenFx::Console {
                target,
                slot: insert.slot,
            }),
            Self::Patch {
                part, strip_rack, ..
            } => insert.rack.or(strip_rack).map(|rack| OpenFx::Patch {
                part,
                rack,
                slot: insert.slot,
            }),
        }
    }

    fn emit_bypass(self, insert: &InsertSlot, bypassed: bool, out: &mut Vec<Action>) {
        match self {
            Self::Console(target) => out.push(Action::ConsoleFxBypass {
                target,
                slot: insert.slot,
                bypassed,
            }),
            Self::Patch {
                part, strip_rack, ..
            } => {
                if let Some(rack) = insert.rack.or(strip_rack) {
                    out.push(Action::SlotEdit {
                        part,
                        rack,
                        slot: insert.slot,
                        edit: SlotEdit::Bypass(bypassed),
                    });
                }
            }
        }
    }

    fn emit_swap(
        self,
        rack_override: Option<MixerRack>,
        slot: u8,
        ty: Option<u16>,
        kinds: &[SlotChoice],
        out: &mut Vec<Action>,
    ) {
        match self {
            Self::Console(target) => out.push(Action::ConsoleFxSwap { target, slot, ty }),
            Self::Patch {
                part, strip_rack, ..
            } => {
                if let Some(rack) = rack_override.or(strip_rack) {
                    let resolved = ty.or_else(|| kinds.iter().find(|k| k.empty).map(|k| k.ty));
                    out.push(Action::SlotSwap {
                        part,
                        rack,
                        slot,
                        ty: resolved,
                    });
                }
            }
        }
    }

    fn find_insert_mut(self, app: &mut App, slot: u8) -> Option<&mut InsertSlot> {
        match self {
            Self::Console(ConsoleTarget::Master) => app
                .console
                .master
                .inserts
                .iter_mut()
                .find(|i| i.slot == slot),
            Self::Console(ConsoleTarget::Channel(c)) => app
                .console
                .channels
                .get_mut(usize::from(c))
                .and_then(|ch| ch.inserts.iter_mut().find(|i| i.slot == slot)),
            Self::Patch {
                part,
                strip_rack: Some(rack),
                ..
            } => app.parts.get_mut(part).and_then(|p| {
                p.mixer.strips.iter_mut().find_map(|s| {
                    s.inserts
                        .iter_mut()
                        .find(|i| !i.empty && i.slot == slot && i.rack.or(s.rack) == Some(rack))
                })
            }),
            Self::Patch { .. } => None,
        }
    }

    fn emit_bypass_in_app(self, app: &mut App, slot: u8, bypassed: bool, out: &mut Vec<Action>) {
        if let Some(i) = self.find_insert_mut(app, slot) {
            i.bypassed = bypassed;
        }
        match self {
            Self::Console(target) => out.push(Action::ConsoleFxBypass {
                target,
                slot,
                bypassed,
            }),
            Self::Patch {
                part,
                strip_rack: Some(rack),
                ..
            } => {
                out.push(Action::SlotEdit {
                    part,
                    rack,
                    slot,
                    edit: SlotEdit::Bypass(bypassed),
                });
            }
            Self::Patch { .. } => {}
        }
    }

    fn emit_param(self, app: &mut App, slot: u8, param: u16, norm: f32, out: &mut Vec<Action>) {
        if let Some(p) = self
            .find_insert_mut(app, slot)
            .and_then(|i| i.params.iter_mut().find(|p| p.id == param))
        {
            p.norm = norm;
        }
        match self {
            Self::Console(target) => out.push(Action::ConsoleFxParam {
                target,
                slot,
                param,
                norm,
            }),
            Self::Patch {
                part,
                strip_rack: Some(rack),
                ..
            } => {
                out.push(Action::SlotEdit {
                    part,
                    rack,
                    slot,
                    edit: SlotEdit::Param { param, norm },
                });
            }
            Self::Patch { .. } => {}
        }
    }
}

pub(super) fn console_fx_rows(ch: &ConsoleChannel, kinds: &[SlotChoice]) -> usize {
    let used = ch.inserts.iter().filter(|i| !i.empty).count();
    let add = usize::from(kinds.iter().any(|k| !k.empty) && ch.inserts.iter().any(|i| i.empty));
    (used + add).clamp(1, FX_MAX_ROWS)
}

fn can_add_patch(strip: &MixerStrip, kinds: &[SlotChoice]) -> bool {
    strip.rack.is_some()
        && strip.read_only_reason.is_none()
        && kinds.iter().any(|k| !k.empty)
        && strip.inserts.iter().any(|i| i.empty && i.rack.is_none())
}

pub(super) fn patch_fx_rows(strip: &MixerStrip, kinds: &[SlotChoice]) -> usize {
    let used = strip.inserts.iter().filter(|i| !i.empty).count() + strip.sends.len();
    (used + usize::from(can_add_patch(strip, kinds))).clamp(1, FX_MAX_ROWS)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn console_effects(
    ui: &mut Ui,
    t: &Tokens,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    target: ConsoleTarget,
    prefix: &str,
    ch: &mut ConsoleChannel,
    kinds: &[SlotChoice],
    fx_h: f32,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let empty_slot = kinds
        .iter()
        .any(|k| !k.empty)
        .then(|| ch.inserts.iter().find(|i| i.empty).map(|i| i.slot))
        .flatten();
    render_fx_bay(
        ui,
        t,
        menu,
        open_fx,
        FxScope::Console(target),
        prefix,
        &mut ch.inserts,
        &mut [],
        empty_slot,
        kinds,
        fx_h,
        overlays,
        out,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn patch_effects(
    ui: &mut Ui,
    t: &Tokens,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    part: usize,
    prefix: &str,
    strip: &mut MixerStrip,
    kinds: &[SlotChoice],
    fx_h: f32,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let empty_slot = can_add_patch(strip, kinds)
        .then(|| {
            strip
                .inserts
                .iter()
                .find(|i| i.empty && i.rack.is_none())
                .map(|i| i.slot)
        })
        .flatten();
    render_fx_bay(
        ui,
        t,
        menu,
        open_fx,
        FxScope::Patch {
            part,
            strip_rack: strip.rack,
            bus: strip.bus,
        },
        prefix,
        &mut strip.inserts,
        &mut strip.sends,
        empty_slot,
        kinds,
        fx_h,
        overlays,
        out,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_fx_bay(
    ui: &mut Ui,
    t: &Tokens,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    scope: FxScope,
    prefix: &str,
    inserts: &mut [InsertSlot],
    sends: &mut [MixerSend],
    empty_slot: Option<u8>,
    kinds: &[SlotChoice],
    fx_h: f32,
    overlays: &mut Vec<El>,
    out: &mut Vec<Action>,
) -> El {
    let occ = inserts.iter().filter(|i| !i.empty).count();
    let has_overflow = occ + sends.len() + usize::from(empty_slot.is_some()) > FX_MAX_ROWS;
    let inline_limit = FX_MAX_ROWS - usize::from(has_overflow);
    let hidden = (occ + sends.len()).saturating_sub(inline_limit);

    let mut rows = Vec::with_capacity(FX_MAX_ROWS);
    let mut used = 0usize;
    for (n, ins) in inserts.iter_mut().enumerate().filter(|(_, i)| !i.empty) {
        if used >= inline_limit {
            break;
        }
        used += 1;
        let id = match (scope, ins.rack) {
            (FxScope::Patch { .. }, Some(_)) => format!("{prefix}-fx-u{n}"),
            _ => format!("{prefix}-fx-{}", ins.slot),
        };
        let (pill, m_el) = insert_row(ui, t, menu, open_fx, scope, &id, ins, kinds, true, out);
        rows.push(pill);
        if let Some(m) = m_el {
            overlays.push(m);
        }
    }
    for (n, send) in sends.iter_mut().enumerate() {
        if used >= inline_limit {
            break;
        }
        used += 1;
        rows.push(send_row(
            ui,
            t,
            format!("{prefix}-send-{n}"),
            scope,
            send,
            out,
        ));
    }

    let (add_text, add_tip) = match scope {
        FxScope::Console(_) => ("+ FX", "Insert an audio effect"),
        FxScope::Patch { .. } => ("+ FX", "Add an effect"),
    };
    if has_overflow {
        let (more_id, add_id) = (format!("{prefix}-fx-more"), format!("{prefix}-fx-add"));
        let more_tip = if sends.is_empty() {
            format!("Show all {occ} inserts")
        } else {
            format!("Show all {occ} inserts and {} sends", sends.len())
        };
        let mut foot = vec![
            slot_chip(t, format!("+{hidden}"), ui.hovered(&more_id), true)
                .grow(1)
                .min_w(0)
                .cursor(Cursor::Pointer)
                .control(a11y_button(format!("Show {hidden} more effects")))
                .tip(more_tip)
                .id(more_id.clone()),
        ];
        if let Some(slot) = empty_slot {
            foot.push(
                slot_chip(t, "+", ui.hovered(&add_id), true)
                    .w(OVERFLOW_BTN_W)
                    .cursor(Cursor::Pointer)
                    .control(a11y_button(add_tip))
                    .tip(add_tip)
                    .shrink(0)
                    .id(add_id.clone()),
            );
            if let Some(m) = add_fx_menu(ui, t, menu, open_fx, scope, slot, &add_id, kinds, out) {
                overlays.push(m);
            }
        }
        rows.push(ui::across(t, foot).w(Len::Pct(100.)).h(ROW_H).shrink(0));

        if toggle_popup(ui, menu, &more_id, activated(ui, &more_id)) {
            let mut pop_rows = Vec::new();
            for (n, ins) in inserts.iter_mut().enumerate().filter(|(_, i)| !i.empty) {
                let pid = match scope {
                    FxScope::Console(_) => format!("{prefix}-fx-ov-{}", ins.slot),
                    FxScope::Patch { .. } => format!("{prefix}-fx-ov-{n}"),
                };
                pop_rows
                    .push(insert_row(ui, t, menu, open_fx, scope, &pid, ins, kinds, false, out).0);
            }
            for (n, send) in sends.iter_mut().enumerate() {
                pop_rows.push(send_row(
                    ui,
                    t,
                    format!("{prefix}-send-ov-{n}"),
                    scope,
                    send,
                    out,
                ));
            }
            overlays.push(
                ui::region(t, Plane::Popup, ui::down(t, pop_rows).pad(TIGHT))
                    .w(OVERFLOW_POPUP_W)
                    .pin(Pin::to(&more_id).above().align_center())
                    .overlay()
                    .id(format!("{more_id}-popup")),
            );
        }
    } else if let Some(slot) = empty_slot {
        let add_id = format!("{prefix}-fx-add");
        rows.push(
            slot_chip(t, add_text, ui.hovered(&add_id), false)
                .w(Len::Pct(100.))
                .cursor(Cursor::Pointer)
                .control(a11y_button(add_text))
                .tip(add_tip)
                .id(add_id.clone()),
        );
        if let Some(m) = add_fx_menu(ui, t, menu, open_fx, scope, slot, &add_id, kinds, out) {
            overlays.push(m);
        }
    }

    col![spacer(), ui::down(t, rows)]
        .align(Align::Stretch)
        .w(Len::Pct(100.))
        .h(fx_h)
        .shrink(0)
}

#[allow(clippy::too_many_arguments)]
fn insert_row(
    ui: &mut Ui,
    t: &Tokens,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    scope: FxScope,
    id: &str,
    insert: &mut InsertSlot,
    kinds: &[SlotChoice],
    with_menu: bool,
    out: &mut Vec<Action>,
) -> (El, Option<El>) {
    let (byp_id, ui_id) = (format!("{id}-byp"), format!("{id}-ui"));
    let this_fx = scope.open_fx(insert);
    let editable = this_fx.is_some();
    let open = editable && *open_fx == this_fx;

    if editable {
        if activated(ui, &byp_id) {
            insert.bypassed = !insert.bypassed;
            scope.emit_bypass(insert, insert.bypassed, out);
        }
        if activated(ui, &ui_id) {
            *open_fx = if open { None } else { this_fx };
            *menu = None;
        }
    }

    let menu_id = (with_menu && editable).then(|| id.to_owned());
    let mut overlay = None;
    if let Some(mid) = menu_id.as_deref() {
        #[derive(Clone, Copy)]
        enum SlotOp {
            ToggleBypass,
            Remove,
            Replace(u16),
        }
        let trigger = activated(ui, mid)
            || ui.clicked_with(&ui_id, Button::Secondary)
            || ui.clicked_with(&byp_id, Button::Secondary);
        let (m_el, pick) = run_action_menu(ui, t, menu, mid, trigger, || {
            let mut items = vec![
                item(
                    if insert.bypassed { "Enable" } else { "Bypass" },
                    SlotOp::ToggleBypass,
                ),
                item("Remove", SlotOp::Remove),
            ];
            for k in kinds.iter().filter(|k| !k.empty && k.name != insert.name) {
                items.push(item(format!("Replace: {}", k.name), SlotOp::Replace(k.ty)));
            }
            items
        });
        overlay = m_el;
        match pick {
            Some(SlotOp::ToggleBypass) => {
                insert.bypassed = !insert.bypassed;
                scope.emit_bypass(insert, insert.bypassed, out);
            }
            Some(SlotOp::Remove) => {
                if *open_fx == this_fx {
                    *open_fx = None;
                }
                scope.emit_swap(insert.rack, insert.slot, None, kinds, out);
            }
            Some(SlotOp::Replace(ty)) => {
                if *open_fx == this_fx {
                    *open_fx = None;
                }
                scope.emit_swap(insert.rack, insert.slot, Some(ty), kinds, out);
            }
            None => {}
        }
    }

    let (ui_hov, byp_hov) = (
        editable && ui.hovered(&ui_id),
        editable && ui.hovered(&byp_id),
    );
    let menu_hov = menu_id
        .as_deref()
        .is_some_and(|m| editable && ui.hovered(m));
    let led_tone = if insert.bypassed {
        Tone::Dim
    } else {
        Tone::Accent
    };
    let led_box = stack![morf_kit::dot(t, led_tone).size(TIGHT, TIGHT).centered()]
        .w(LED_BOX_W)
        .h(ROW_H);
    let led = if byp_hov {
        ui::region(t, Plane::Control, led_box)
    } else {
        led_box
    }
    .w(LED_BOX_W)
    .h(ROW_H)
    .when(editable, |e| {
        e.cursor(Cursor::Pointer)
            .control(a11y_button(format!("Bypass {}", insert.name)))
            .tip(if insert.bypassed {
                "Click to enable"
            } else {
                "Click to bypass"
            })
    })
    .shrink(0)
    .id(byp_id);

    let tip = match (editable, insert.bypassed) {
        (true, true) => format!("{} (bypassed) \u{b7} click for knobs", insert.name),
        (true, false) => format!("{} \u{b7} click for knobs", insert.name),
        (false, true) => format!("{} (bypassed)", insert.name),
        (false, false) => insert.name.clone(),
    };
    let name_lbl = label(t, insert.name.clone())
        .ty(Type::Micro)
        .tone(if !insert.bypassed {
            Tone::Ink
        } else {
            Tone::Dim
        })
        .el()
        .lines(1)
        .min_w(0)
        .grow(1);
    let name_el = row![name_lbl]
        .align(Align::Center)
        .h(ROW_H)
        .grow(1)
        .min_w(0)
        .when(editable, |e| {
            e.cursor(Cursor::Pointer)
                .control(a11y_button(format!("Edit {} knobs", insert.name)))
        })
        .tip(tip)
        .id(ui_id);

    let mut chevron = None;
    if let Some(mid) = menu_id {
        let show = ui_hov || byp_hov || menu_hov || open;
        let chev_box = stack![if show {
            glyph(
                Icon::Down,
                MICRO,
                if menu_hov { ink() } else { secondary() },
                false,
            )
            .centered()
        } else {
            spacer()
        }]
        .w(SPACE)
        .h(ROW_H);
        let chev = if show {
            ui::region(t, Plane::Control, chev_box)
        } else {
            chev_box
        }
        .w(SPACE)
        .h(ROW_H)
        .cursor(Cursor::Pointer)
        .control(a11y_button(format!("{} menu", insert.name)))
        .tip(format!("{}: Bypass, Remove, or Replace", insert.name))
        .shrink(0)
        .id(mid);
        chevron = Some(row![spacer(), chev].full());
    }

    let pill = slot_surface(
        t,
        stack(std::iter::once(hhair([led, name_el]).full()).chain(chevron))
            .h(ROW_H)
            .w(Len::Pct(100.)),
        open || ui_hov,
    )
    .h(ROW_H)
    .w(Len::Pct(100.))
    .shrink(0);
    (pill, overlay)
}

#[allow(clippy::too_many_arguments)]
fn add_fx_menu(
    ui: &mut Ui,
    t: &Tokens,
    menu: &mut Option<String>,
    open_fx: &mut Option<OpenFx>,
    scope: FxScope,
    slot: u8,
    anchor: &str,
    kinds: &[SlotChoice],
    out: &mut Vec<Action>,
) -> Option<El> {
    let trigger = activated(ui, anchor);
    let mut picker = std::mem::take(ui.local::<MixerFxPicker>(MIXER_FX_PICKER_ID));
    if menu.is_some() && !trigger {
        if picker.anchor.as_deref() == Some(anchor) {
            picker.anchor = None;
            picker.state.close();
        }
        *ui.local::<MixerFxPicker>(MIXER_FX_PICKER_ID) = picker;
        return None;
    }
    if trigger {
        *menu = None;
        if picker.anchor.as_deref() == Some(anchor) && picker.state.open {
            picker.anchor = None;
            picker.state.close();
        } else {
            picker.anchor = Some(anchor.to_owned());
            picker.state.show();
        }
    }

    let mut overlay = None;
    if picker.anchor.as_deref() == Some(anchor) && picker.state.open {
        let mut ordered: Vec<&SlotChoice> = Vec::with_capacity(kinds.len());
        for &family in &EFFECT_FAMILIES {
            for k in kinds.iter().filter(|k| !k.empty) {
                if effect_family(&k.name) == family {
                    ordered.push(k);
                }
            }
        }
        let effect_kinds: Vec<EffectKind<'_>> = ordered
            .iter()
            .map(|k| EffectKind {
                name: k.name.as_str(),
                family: effect_family(&k.name),
            })
            .collect();
        let (el, picked) = ui::effect_picker(ui, t, anchor, &mut picker.state, &effect_kinds);
        if let Some(idx) = picked
            && let Some(choice) = ordered.get(idx)
        {
            scope.emit_swap(None, slot, Some(choice.ty), kinds, out);
            *open_fx = match scope {
                FxScope::Console(target) => Some(OpenFx::Console { target, slot }),
                FxScope::Patch {
                    part,
                    strip_rack: Some(rack),
                    ..
                } => Some(OpenFx::Patch { part, rack, slot }),
                FxScope::Patch { .. } => None,
            };
            picker.anchor = None;
        } else if !picker.state.open {
            picker.anchor = None;
        } else {
            overlay = Some(el);
        }
    }
    *ui.local::<MixerFxPicker>(MIXER_FX_PICKER_ID) = picker;
    overlay
}

fn send_row(
    ui: &mut Ui,
    t: &Tokens,
    id: String,
    scope: FxScope,
    send: &mut MixerSend,
    out: &mut Vec<Action>,
) -> El {
    let mut value = f64::from(send.level_db);
    let readout = if value <= SEND_FLOOR_DB {
        "Off".to_owned()
    } else {
        db(value)
    };
    let tap = if send.post_fader { "Post" } else { "Pre" };
    let mut v = ScalarVal::new(
        &id,
        &send.name,
        value,
        SEND_FLOOR_DB,
        meter::MIXER_METER_CEIL_DB,
        SEND_FLOOR_DB,
        readout.clone(),
    );
    let bar_el = send_bar(ui, t, &mut v)
        .el()
        .size(TEXT, ROW_H)
        .cursor(Cursor::EwResize)
        .tip(format!(
            "{tap}-fader send to {}: {readout} · double-click to reset",
            send.name
        ))
        .grow(1)
        .min_w(0)
        .h(ROW_H);

    if v.changed
        && let FxScope::Patch {
            part,
            strip_rack,
            bus,
        } = scope
    {
        value = v.value;
        let level = if value <= SEND_FLOOR_DB {
            0.0
        } else {
            10f64.powf(value / 20.0) as f32
        };
        let action = match send.target {
            SendTarget::BusSend { send: n, .. } => bus.map(|bus| Action::BusSend {
                part,
                bus,
                send: n,
                level,
            }),
            SendTarget::InstrumentSend {
                insert_slot,
                send_slot,
            } => strip_rack.map(|rack| Action::SlotEdit {
                part,
                rack,
                slot: insert_slot,
                edit: SlotEdit::Send {
                    send: send_slot,
                    level,
                },
            }),
        };
        if let Some(action) = action {
            send.level_db = value as f32;
            out.push(action);
        }
    }

    let name_el = tipped(
        label(t, send.name.clone())
            .ty(Type::Micro)
            .tone(if send.post_fader {
                Tone::Dim
            } else {
                Tone::Accent
            })
            .el()
            .lines(1)
            .w(CONTROL)
            .shrink(0),
        format!("{id}-name"),
        format!("Send to {}", send.name),
    );
    slot_surface(
        t,
        hhair([block(NOTCH, HAIR).shrink(0), name_el, bar_el])
            .w(Len::Pct(100.))
            .h(ROW_H),
        false,
    )
    .w(Len::Pct(100.))
    .h(ROW_H)
    .shrink(0)
}

/// The insert the popup shows.
struct ActiveSlot {
    anchor: String,
    fallback: String,
    subtitle: String,
    scope: FxScope,
    slot: u8,
    kinds: Vec<SlotChoice>,
    fx_name: String,
    bypassed: bool,
    params: Vec<FxParam>,
}

impl ActiveSlot {
    /// The effect as an editor draws it. The part's editor knows the most of it; without one the
    /// mixer's own reading does, and for the console, whose units are the plain ones of the list,
    /// so does the kind.
    fn effect(&self, app: &App) -> EditorEffectSlot {
        if let FxScope::Patch {
            part,
            strip_rack: Some(rack),
            ..
        } = self.scope
        {
            let rack = match rack {
                MixerRack::Inserts => EditorRack::Inserts,
                MixerRack::Sends => EditorRack::Sends,
                MixerRack::Main => EditorRack::Main,
                MixerRack::Bus(n) => EditorRack::Bus(usize::from(n)),
                MixerRack::Group(n) => EditorRack::Group(n as usize),
            };
            let known = app
                .parts
                .get(part)
                .and_then(|p| p.editor.as_ref())
                .and_then(|e| {
                    e.effects.iter().find(|fx| {
                        fx.rack == rack && fx.slot == self.slot && fx.kind == self.fx_name
                    })
                });
            if let Some(fx) = known {
                return fx.clone();
            }
        }
        let params = self
            .params
            .iter()
            .map(|p| {
                let taper = EditorTaper::standard(&self.fx_name, p.id);
                EditorParam {
                    id: p.id,
                    name: p.name.clone(),
                    norm: p.norm,
                    default_norm: p.default_norm,
                    display: p.display.clone(),
                    phys: taper.phys(p.norm),
                    taper,
                    ..EditorParam::default()
                }
            })
            .collect();
        EditorEffectSlot {
            slot: self.slot,
            kind: self.fx_name.clone(),
            bypassed: self.bypassed,
            params,
            shape: match self.scope {
                FxScope::Console(_) => EditorShape::standard(&self.fx_name),
                FxScope::Patch { .. } => EditorShape::Plain,
            },
            ..EditorEffectSlot::default()
        }
    }
}

/// Anchored Small FX UI popup above the active insert pill (or `+N` overflow button).
pub(in super::super) fn fx_popup(
    ui: &mut Ui,
    app: &mut App,
    just_opened: bool,
    had_menu: bool,
    out: &mut Vec<Action>,
) -> Option<(El, Option<El>)> {
    let close_all = |app: &mut App| {
        app.view.open_fx = None;
        if app.view.menu.as_deref() == Some("fx-micro-swap") {
            app.view.menu = None;
        }
    };
    if !app.view.mixer_open {
        close_all(app);
        return None;
    }
    let active = app.view.open_fx?;
    let t = app.look.kit();

    let info = match active {
        OpenFx::Console { target, slot } => {
            let (ch, anchor, fallback) = match target {
                ConsoleTarget::Channel(c) => {
                    let ch = app.console.channels.get(usize::from(c))?;
                    if !ch.visible {
                        close_all(app);
                        return None;
                    }
                    (
                        ch,
                        format!("mix-ch-{c}-fx-{slot}-ui"),
                        format!("mix-ch-{c}-fx-more"),
                    )
                }
                ConsoleTarget::Master => (
                    &app.console.master,
                    format!("mix-master-fx-{slot}-ui"),
                    "mix-master-fx-more".to_owned(),
                ),
            };
            let ins = ch.inserts.iter().find(|i| !i.empty && i.slot == slot)?;
            ActiveSlot {
                anchor,
                fallback,
                subtitle: format!("{} \u{b7} Slot {}", ch.name, usize::from(slot) + 1),
                scope: FxScope::Console(target),
                slot,
                kinds: app.console.kinds.clone(),
                fx_name: ins.name.clone(),
                bypassed: ins.bypassed,
                params: ins.params.clone(),
            }
        }
        OpenFx::Patch { part, rack, slot } => {
            let p = app.parts.get(part)?;
            if !p.mixer_expanded {
                close_all(app);
                return None;
            }
            let (idx, strip) = p.mixer.strips.iter().enumerate().find(|(_, s)| {
                s.inserts
                    .iter()
                    .any(|i| !i.empty && i.slot == slot && i.rack.or(s.rack) == Some(rack))
            })?;
            let (n, ins) =
                strip.inserts.iter().enumerate().find(|(_, i)| {
                    !i.empty && i.slot == slot && i.rack.or(strip.rack) == Some(rack)
                })?;
            ActiveSlot {
                anchor: match ins.rack {
                    None => format!("mix-{part}-bus-{idx}-fx-{slot}-ui"),
                    Some(_) => format!("mix-{part}-bus-{idx}-fx-u{n}-ui"),
                },
                fallback: format!("mix-{part}-bus-{idx}-fx-more"),
                subtitle: format!("{} \u{b7} {}", p.name, strip.name),
                scope: FxScope::Patch {
                    part,
                    strip_rack: Some(rack),
                    bus: None,
                },
                slot,
                kinds: p.mixer.kinds.clone(),
                fx_name: ins.name.clone(),
                bypassed: ins.bypassed,
                params: ins.params.clone(),
            }
        }
    };

    let pin_anchor = if ui.rect(&info.anchor).is_some() {
        info.anchor.as_str()
    } else if ui.rect(&info.fallback).is_some() {
        info.fallback.as_str()
    } else {
        info.anchor.as_str()
    };
    let anchor_byp = info
        .anchor
        .strip_suffix("-ui")
        .map(|b| format!("{b}-byp"))
        .unwrap_or_default();
    let esc = !had_menu && ui.keys().iter().any(|k| k.key == Key::Escape);
    let outside = ui.clicked_outside(&[
        "fx-micro-panel",
        &info.anchor,
        &anchor_byp,
        &info.fallback,
        "fx-micro-swap",
        "fx-micro-swap:menu",
    ]);
    if !just_opened && app.view.menu.as_deref() != Some("fx-micro-swap") && (outside || esc) {
        app.view.open_fx = None;
        return None;
    }

    let side = CONTROL * 0.75;
    let sq_btn = |inner: El, hov: bool, id: &str, name: &str, tip: &str| {
        let bx = stack![inner].w(side).h(side);
        let btn = if hov {
            ui::region(&t, Plane::Control, bx)
        } else {
            bx
        };
        btn.w(side)
            .h(side)
            .cursor(Cursor::Pointer)
            .control(a11y_button(name))
            .tip(tip)
            .shrink(0)
            .id(id)
    };

    if activated(ui, "fx-micro-bypass") {
        info.scope
            .emit_bypass_in_app(app, info.slot, !info.bypassed, out);
    }
    let power_tone = if info.bypassed {
        Tone::Dim
    } else {
        Tone::Accent
    };
    let power_dot = sq_btn(
        morf_kit::dot(&t, power_tone).size(SPACE, SPACE).centered(),
        ui.hovered("fx-micro-bypass"),
        "fx-micro-bypass",
        if info.bypassed {
            "Enable effect"
        } else {
            "Bypass effect"
        },
        if info.bypassed {
            "Bypassed — click to enable"
        } else {
            "Active — click to bypass"
        },
    );

    if activated(ui, "fx-micro-close") {
        close_all(app);
        return None;
    }
    let close_hov = ui.hovered("fx-micro-close");
    let close_btn = sq_btn(
        label(&t, "\u{d7}")
            .ty(Type::Caption)
            .tone(if close_hov { Tone::Ink } else { Tone::Dim })
            .el()
            .centered(),
        close_hov,
        "fx-micro-close",
        "Close FX panel",
        "Close",
    );

    let title_col = col![
        label(&t, info.fx_name.clone())
            .ty(Type::Caption)
            .tone(Tone::Ink)
            .weight(WEIGHT_SEMIBOLD)
            .el()
            .lines(1),
        ui::text(&t, &info.subtitle, TextSize::Caption, TextTone::Secondary),
    ]
    .align(Align::Stretch)
    .grow(1)
    .min_w(0);
    let header = htight([power_dot, title_col, close_btn])
        .w(Len::Pct(100.))
        .shrink(0);

    let picks: Vec<&SlotChoice> = info.kinds.iter().filter(|k| !k.empty).collect();
    let pick_names: Vec<&str> = picks.iter().map(|k| k.name.as_str()).collect();
    let current_idx = picks.iter().position(|k| k.name == info.fx_name);
    let (swap_el, swap_pop, swap_changed) = super::super::dropdown_floating(
        ui,
        &t,
        &mut app.view.menu,
        "fx-micro-swap",
        (None, info.fx_name.as_str(), "Swap effect module"),
        &pick_names,
        current_idx,
    );
    if let Some(choice) = swap_changed
        && let Some(k) = picks.get(choice)
    {
        info.scope
            .emit_swap(None, info.slot, Some(k.ty), &info.kinds, out);
    }
    let rm_btn = ui::press(ui, &t, "fx-micro-remove", None, "Remove", PressTone::Danger);
    if rm_btn.changed {
        close_all(app);
        info.scope
            .emit_swap(None, info.slot, None, &info.kinds, out);
        return None;
    }
    let tools = htight([swap_el.grow(1).min_w(0), rm_btn.el])
        .w(Len::Pct(100.))
        .shrink(0);

    let fx = info.effect(app);
    let face = FxFace {
        id: "fx-micro",
        plot_id: "fx-micro-plot",
        plot_h: CONTROL * 4.0,
    };
    let (body, edits) = fx_visual::effect_editor(ui, &t, &face, &fx, &mut fx_visual::plain);
    for (param, norm) in edits.into_iter().flat_map(|e| e.values) {
        info.scope.emit_param(app, info.slot, param, norm, out);
    }
    let body = body.max_h(FX_POPUP_MAX_H).scroll_y().id("fx-micro-scroll");

    let card = ui::region(
        &t,
        Plane::Popup,
        vtight([header, tools, morf_kit::rule(&t), body]).pad(TIGHT),
    )
    .w(FX_PANEL_W)
    .pin(Pin::to(pin_anchor).above().align_center())
    .overlay()
    .id("fx-micro-panel");
    Some((card, swap_pop))
}
