//! Compact generated CC control rack face for SFZ instruments that declare
//! `<control>` opcodes (`label_ccN` / `set_ccN` / `set_hdccN`).

use kontra_ui_model as ui;
use kontra_ui_model::ir;

/// One SFZ `<control>` CC entry consumed by [`build`].
#[derive(Clone, Debug, PartialEq)]
pub struct SfzControl {
    pub cc: u8,
    pub label: String,
    /// Initial MIDI CC value (`0.0..=127.0`).
    pub initial: f64,
}

const PAGE_W: f64 = 720.0;
const PAD: f64 = 16.0;
const HEADER_H: f64 = 48.0;
const PER_ROW: usize = 6;
const KNOB_H: f64 = 96.0;
const GAP: f64 = 10.0;

const BG_PAGE: ui::Rgba = ui::Rgba::rgb(0x16_18_1D);
const BG_CARD: ui::Rgba = ui::Rgba::rgb(0x1F_23_2B);
const BORDER_CARD: ui::Rgba = ui::Rgba::rgb(0x2F_36_43);
const TEXT_PRIMARY: ui::Rgba = ui::Rgba::rgb(0xEC_EF_F4);
const TEXT_MUTED: ui::Rgba = ui::Rgba::rgb(0x98_A2_B3);
const ACCENT_CYAN: ui::Rgba = ui::Rgba::rgb(0x4F_C3_F7);
const ACCENT_AMBER: ui::Rgba = ui::Rgba::rgb(0xF5_A6_23);

/// Synthesizes a compact interactive CC control rack [`ui::Interface`] directly
/// from parsed SFZ `<control>` opcodes (`label_ccN` / `set_ccN`).
#[must_use]
pub fn from_controls(title: &str, controls: &[kontra_format_sfz::ControlSpec]) -> ui::Interface {
    let face_controls: Vec<SfzControl> = controls
        .iter()
        .map(|c| SfzControl {
            cc: c.cc,
            label: c.label.clone(),
            initial: c.initial,
        })
        .collect();
    build(title, &face_controls)
}

/// Synthesizes a compact interactive CC control rack [`ui::Interface`] for an
/// SFZ instrument.
#[must_use]
pub fn build(title: &str, controls: &[SfzControl]) -> ui::Interface {
    let rows = controls.len().max(1).div_ceil(PER_ROW);
    let card_h = 34.0 + (rows as f64) * KNOB_H + (rows.saturating_sub(1) as f64) * GAP + 14.0;
    let page_h = PAD + HEADER_H + 12.0 + card_h + PAD;
    let page = ui::PageRef(0);

    let mut iface = ui::Interface {
        source: ui::Source::Generated,
        performance: true,
        z_order: ui::ZOrder::SiblingLocal,
        picture_sizing: ui::PictureSizing::PreserveAuthoredRect,
        stock_skin: ui::StockSkin::Minimal,
        text_policy: ui::TextPolicy::FALCON_LUA,
        pages: vec![ui::Page {
            name: if title.is_empty() {
                "SFZ".to_owned()
            } else {
                title.to_owned()
            },
            size: ui::Size {
                width: PAGE_W,
                height: page_h,
            },
            height_rows: None,
            background: ui::Background {
                color: Some(BG_PAGE),
                ..Default::default()
            },
        }],
        ..Default::default()
    };

    // Header title + subtitle
    let mut title_w = ui::Widget::new(
        "sfz_title",
        page,
        ui::Rect {
            x: PAD,
            y: PAD,
            width: 380.0,
            height: 24.0,
        },
        ui::Kind::Label,
    );
    title_w.text = if title.is_empty() {
        "SFZ Instrument".to_owned()
    } else {
        title.to_owned()
    };
    title_w.colors.on = Some(TEXT_PRIMARY);
    title_w.intercepts_mouse = false;
    iface.widgets.push(title_w);

    let mut sub_w = ui::Widget::new(
        "sfz_subtitle",
        page,
        ui::Rect {
            x: PAD,
            y: PAD + 24.0,
            width: 380.0,
            height: 16.0,
        },
        ui::Kind::Label,
    );
    sub_w.text = format!(
        "SFZ Control Rack · {} CC control{}",
        controls.len(),
        if controls.len() == 1 { "" } else { "s" }
    );
    sub_w.colors.on = Some(TEXT_MUTED);
    sub_w.intercepts_mouse = false;
    iface.widgets.push(sub_w);

    // Master Volume + Pan knobs in header
    let mut vol = ui::Widget::new(
        "sfz_master_vol",
        page,
        ui::Rect {
            x: PAGE_W - PAD - 148.0,
            y: PAD,
            width: 68.0,
            height: HEADER_H,
        },
        ui::Kind::Knob {
            range: ui::Range {
                min: 0.0,
                max: 2.0,
                default: 1.0,
                step: Some(0.01),
            },
            display: ui::Display {
                ratio: 1.0,
                unit: "LinearGain".to_owned(),
                format: ui::ValueFormat::CompactTrimmed,
            },
        },
    );
    vol.text = "Volume".to_owned();
    vol.initial_value = 1.0;
    vol.value = Some(ui::Value::Real(1.0));
    vol.binding = ui::Binding::Param(ui::ParamBinding::new(
        ir::Scope::Instrument,
        ir::ParamAddr::Volume,
    ));
    vol.colors.on = Some(ACCENT_AMBER);
    iface.widgets.push(vol);

    let mut pan = ui::Widget::new(
        "sfz_master_pan",
        page,
        ui::Rect {
            x: PAGE_W - PAD - 72.0,
            y: PAD,
            width: 72.0,
            height: HEADER_H,
        },
        ui::Kind::Knob {
            range: ui::Range {
                min: -1.0,
                max: 1.0,
                default: 0.0,
                step: Some(0.01),
            },
            display: ui::Display {
                ratio: 1.0,
                unit: "Pan".to_owned(),
                format: ui::ValueFormat::CompactTrimmed,
            },
        },
    );
    pan.text = "Pan".to_owned();
    pan.initial_value = 0.0;
    pan.value = Some(ui::Value::Real(0.0));
    pan.binding = ui::Binding::Param(ui::ParamBinding::new(
        ir::Scope::Instrument,
        ir::ParamAddr::Pan,
    ));
    pan.colors.on = Some(ACCENT_CYAN);
    iface.widgets.push(pan);

    // CC Control Card
    let card_y = PAD + HEADER_H + 12.0;
    let card_w = PAGE_W - PAD * 2.0;
    let mut card = ui::Widget::new(
        "sfz_cc_card",
        page,
        ui::Rect {
            x: PAD,
            y: card_y,
            width: card_w,
            height: card_h,
        },
        ui::Kind::Panel,
    );
    card.colors.background = Some(BG_CARD);
    card.colors.outline = Some(BORDER_CARD);
    card.intercepts_mouse = false;
    iface.widgets.push(card);

    let mut card_title = ui::Widget::new(
        "sfz_cc_title",
        page,
        ui::Rect {
            x: PAD + 12.0,
            y: card_y + 8.0,
            width: card_w - 24.0,
            height: 18.0,
        },
        ui::Kind::Label,
    );
    card_title.text = "MIDI CC CONTROLS".to_owned();
    card_title.colors.on = Some(TEXT_MUTED);
    card_title.intercepts_mouse = false;
    iface.widgets.push(card_title);

    let inner_w = card_w - 24.0;
    let cols_first = controls.len().clamp(1, PER_ROW);
    let knob_w = (inner_w - GAP * ((cols_first - 1) as f64)) / (cols_first as f64);

    for (idx, ctrl) in controls.iter().enumerate() {
        let row = idx / PER_ROW;
        let col = idx % PER_ROW;
        let x = PAD + 12.0 + (col as f64) * (knob_w + GAP);
        let y = card_y + 34.0 + (row as f64) * (KNOB_H + GAP);
        let init = ctrl.initial.clamp(0.0, 127.0);
        let mut knob = ui::Widget::new(
            format!("sfz_cc_{}", ctrl.cc),
            page,
            ui::Rect {
                x,
                y,
                width: knob_w,
                height: KNOB_H,
            },
            ui::Kind::Knob {
                range: ui::Range {
                    min: 0.0,
                    max: 127.0,
                    default: init,
                    step: Some(1.0),
                },
                display: ui::Display {
                    ratio: 1.0,
                    unit: String::new(),
                    format: ui::ValueFormat::CompactTrimmed,
                },
            },
        );
        knob.binding = ui::Binding::Cc { cc: ctrl.cc };
        knob.source_id = None;
        knob.text.clone_from(&ctrl.label);
        knob.tooltip = format!("CC {} · {}", ctrl.cc, ctrl.label);
        knob.initial_value = init;
        knob.value = Some(ui::Value::Real(init));
        knob.colors.on = Some(ACCENT_CYAN);
        iface.widgets.push(knob);
    }

    iface
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesizes_valid_non_overlapping_sfz_cc_rack_across_multiple_rows() {
        let controls: Vec<SfzControl> = (0..9)
            .map(|i| SfzControl {
                cc: i + 1,
                label: format!("Ctrl {}", i + 1),
                initial: f64::from(i * 10),
            })
            .collect();
        let tree = build("Strings", &controls);
        tree.validate().expect("SFZ face must validate");
        assert!(tree.performance);
        let cc_knobs: Vec<&ui::Widget> = tree
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("sfz_cc_") && matches!(w.kind, ui::Kind::Knob { .. }))
            .collect();
        assert_eq!(cc_knobs.len(), 9);
        assert_eq!(cc_knobs[0].binding, ui::Binding::Cc { cc: 1 });
        assert_eq!(cc_knobs[0].source_id, None);
        assert_eq!(cc_knobs[8].binding, ui::Binding::Cc { cc: 9 });
        assert_eq!(cc_knobs[8].source_id, None);
        // Verify zero overlap among all interactive widgets and all fit inside page height.
        let page_h = tree.pages[0].size.height;
        for (i, a) in cc_knobs.iter().enumerate() {
            assert!(a.rect.y + a.rect.height <= page_h);
            for b in cc_knobs.iter().skip(i + 1) {
                let overlap = a.rect.x < b.rect.x + b.rect.width
                    && a.rect.x + a.rect.width > b.rect.x
                    && a.rect.y < b.rect.y + b.rect.height
                    && a.rect.y + a.rect.height > b.rect.y;
                assert!(!overlap, "SFZ knobs overlap: {} vs {}", a.name, b.name);
            }
        }
    }
}
