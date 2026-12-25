//! Native `.kontra` Auto-Macro default performance face.
//!
//! Renders a clean, vector-styled (`StockSkin::Minimal`) macro dashboard for
//! native `.kontra` instruments using [`ui::Binding::Macro`] and optional
//! multi-page tabs via [`ui::Binding::SwitchPage`].

use kontra_ui_model as ui;
use kontra_ui_model::ir;

/// One macro control surfaced on a native `.kontra` performance face.
#[derive(Clone, Debug, PartialEq)]
pub struct MacroControl {
    pub index: u16,
    pub label: String,
    pub unit: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub value: f64,
}

impl MacroControl {
    /// Creates a standard normalized `0..=1` macro control.
    #[must_use]
    pub fn normalized(index: u16, label: impl Into<String>, default: f64) -> Self {
        let clamped = default.clamp(0.0, 1.0);
        Self {
            index,
            label: label.into(),
            unit: "PercentNormalized".to_owned(),
            min: 0.0,
            max: 1.0,
            default: clamped,
            value: clamped,
        }
    }
}

/// Input specification for synthesizing a native `.kontra` performance UI.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NativeFaceSpec {
    pub title: String,
    pub subtitle: String,
    pub macros: Vec<MacroControl>,
    /// Optional page names; when more than one page is provided, a tab bar using
    /// [`ui::Binding::SwitchPage`] is generated on every page.
    pub pages: Vec<String>,
}

const PAGE_W: f64 = 720.0;
const PAD: f64 = 16.0;
const HEADER_H: f64 = 68.0;
const HEADER_KNOB_W: f64 = 76.0;
const TAB_BAR_H: f64 = 28.0;
const PER_ROW: usize = 4;
const KNOB_H: f64 = 96.0;
const GAP: f64 = 12.0;

// KONTRA 8-plane achromatic graphite palette
const BG_PAGE: ui::Rgba = ui::Rgba::rgb(0x11_1111);
const BG_WELL: ui::Rgba = ui::Rgba::rgb(0x16_1616);
const BG_CARD: ui::Rgba = ui::Rgba::rgb(0x26_2626);
const BORDER_CARD: ui::Rgba = ui::Rgba::rgb(0x2E_2E2E);
const TEXT_PRIMARY: ui::Rgba = ui::Rgba::rgb(0xEA_EAEA);
const TEXT_MUTED: ui::Rgba = ui::Rgba::rgb(0x9A_9A9A);
const ACCENT_STEEL: ui::Rgba = ui::Rgba::rgb(0xAD_ADAD);
const ACCENT_AMBER: ui::Rgba = ui::Rgba::rgb(0xD4_9B54);

/// Synthesizes the appropriate sharp graphite performance [`ui::Interface`] for
/// an open/native [`ir::Instrument`]: auto-dispatches percussion kits (Hydrogen,
/// Bank-128 GM drums, multi-piece single-key kits) to [`crate::drum_kit::from_instrument`],
/// and melodic instruments to [`build`].
#[must_use]
pub fn build_for_instrument(inst: &ir::Instrument, spec: &NativeFaceSpec) -> ui::Interface {
    if crate::drum_kit::is_drum_kit(inst) {
        crate::drum_kit::from_instrument(inst)
    } else {
        build(spec)
    }
}

/// Synthesizes a native `.kontra` Auto-Macro [`ui::Interface`] with `StockSkin::Minimal`.
#[must_use]
pub fn build(spec: &NativeFaceSpec) -> ui::Interface {
    let page_names: Vec<String> = if spec.pages.is_empty() {
        vec![if spec.title.is_empty() {
            "Performance".to_owned()
        } else {
            spec.title.clone()
        }]
    } else {
        spec.pages.clone()
    };
    let multi_page = page_names.len() > 1;
    let tab_offset = if multi_page { TAB_BAR_H + 8.0 } else { 0.0 };
    let macros: Vec<MacroControl> = if spec.macros.is_empty() {
        (0..4u16)
            .map(|i| MacroControl::normalized(i, format!("Macro {}", i + 1), 0.5))
            .collect()
    } else {
        spec.macros.clone()
    };

    let rows = macros.len().div_ceil(PER_ROW).max(1);
    let grid_h = (rows as f64) * KNOB_H + ((rows - 1) as f64) * GAP;
    let page_h = (PAD + tab_offset + HEADER_H + 16.0 + grid_h + PAD * 2.0).max(240.0);

    let pages = page_names
        .iter()
        .map(|name| ui::Page {
            name: name.clone(),
            size: ui::Size {
                width: PAGE_W,
                height: page_h,
            },
            height_rows: None,
            background: ui::Background {
                color: Some(BG_PAGE),
                ..Default::default()
            },
        })
        .collect();

    let mut iface = ui::Interface {
        source: ui::Source::Generated,
        performance: true,
        z_order: ui::ZOrder::SiblingLocal,
        picture_sizing: ui::PictureSizing::PreserveAuthoredRect,
        stock_skin: ui::StockSkin::Minimal,
        text_policy: ui::TextPolicy::FALCON_LUA,
        pages,
        ..Default::default()
    };

    let main_page = ui::PageRef(0);

    if multi_page {
        let tab_w = ((PAGE_W - PAD * 2.0) / page_names.len() as f64).clamp(72.0, 160.0);
        for (page_idx, _) in page_names.iter().enumerate() {
            let host_page = ui::PageRef(page_idx);
            for (target_idx, target_name) in page_names.iter().enumerate() {
                let mut tab = ui::Widget::new(
                    format!("kontra_tab_{page_idx}_{target_idx}"),
                    host_page,
                    ui::Rect {
                        x: PAD + (target_idx as f64) * tab_w,
                        y: PAD,
                        width: tab_w - 4.0,
                        height: TAB_BAR_H,
                    },
                    ui::Kind::Button { momentary: false },
                );
                tab.text = target_name.clone();
                let active = page_idx == target_idx;
                tab.initial_value = if active { 1.0 } else { 0.0 };
                tab.value = Some(ui::Value::Integer(i32::from(active)));
                tab.binding = ui::Binding::SwitchPage(ui::PageRef(target_idx));
                tab.colors.on = Some(ACCENT_AMBER);
                tab.colors.off = Some(BG_CARD);
                tab.colors.outline = Some(BORDER_CARD);
                iface.widgets.push(tab);
            }
        }
    }

    let header_y = PAD + tab_offset;

    let mut title_w = ui::Widget::new(
        "kontra_title",
        main_page,
        ui::Rect {
            x: PAD,
            y: header_y,
            width: 380.0,
            height: 24.0,
        },
        ui::Kind::Label,
    );
    title_w.text = if spec.title.is_empty() {
        "KONTRA Instrument".to_owned()
    } else {
        spec.title.clone()
    };
    title_w.colors.on = Some(TEXT_PRIMARY);
    title_w.intercepts_mouse = false;
    iface.widgets.push(title_w);

    let mut sub_w = ui::Widget::new(
        "kontra_subtitle",
        main_page,
        ui::Rect {
            x: PAD,
            y: header_y + 24.0,
            width: 380.0,
            height: 16.0,
        },
        ui::Kind::Label,
    );
    sub_w.text = if spec.subtitle.is_empty() {
        format!(
            "Native Performance · {} Macro{}",
            macros.len(),
            if macros.len() == 1 { "" } else { "s" }
        )
    } else {
        spec.subtitle.clone()
    };
    sub_w.colors.on = Some(TEXT_MUTED);
    sub_w.intercepts_mouse = false;
    iface.widgets.push(sub_w);

    // Master Volume knob
    let mut vol = ui::Widget::new(
        "kontra_master_vol",
        main_page,
        ui::Rect {
            x: PAGE_W - PAD - HEADER_KNOB_W,
            y: header_y,
            width: HEADER_KNOB_W,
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
    vol.colors.background = Some(BG_WELL);
    vol.colors.outline = Some(BORDER_CARD);
    iface.widgets.push(vol);

    // Macro deck card (sharp 0px-radius KONTRA graphite)
    let card_y = header_y + HEADER_H + 12.0;
    let card_w = PAGE_W - PAD * 2.0;
    let card_h = grid_h + PAD * 2.0;
    let mut card = ui::Widget::new(
        "kontra_macro_card",
        main_page,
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

    let cell_w = (card_w - PAD * 2.0 - GAP * ((PER_ROW - 1) as f64)) / (PER_ROW as f64);
    for (idx, m) in macros.iter().enumerate() {
        let row = idx / PER_ROW;
        let col = idx % PER_ROW;
        let x = PAD * 2.0 + (col as f64) * (cell_w + GAP);
        let y = card_y + PAD + (row as f64) * (KNOB_H + GAP);

        let mut knob = ui::Widget::new(
            format!("kontra_macro_{}", m.index),
            main_page,
            ui::Rect {
                x,
                y,
                width: cell_w,
                height: KNOB_H,
            },
            ui::Kind::Knob {
                range: ui::Range {
                    min: m.min,
                    max: m.max,
                    default: m.default,
                    step: None,
                },
                display: ui::Display {
                    ratio: 1.0,
                    unit: m.unit.clone(),
                    format: ui::ValueFormat::CompactTrimmed,
                },
            },
        );
        knob.text = if m.label.is_empty() {
            format!("Macro {}", m.index + 1)
        } else {
            m.label.clone()
        };
        knob.initial_value = m.default;
        knob.value = Some(ui::Value::Real(m.value));
        knob.binding = ui::Binding::Macro(m.index);
        knob.colors.on = Some(if idx % 2 == 0 {
            ACCENT_STEEL
        } else {
            ACCENT_AMBER
        });
        knob.colors.background = Some(BG_WELL);
        knob.colors.outline = Some(BORDER_CARD);
        iface.widgets.push(knob);
    }

    iface
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_minimal_auto_macro_face_with_switch_page_tabs() {
        let spec = NativeFaceSpec {
            title: "Glass Pad".into(),
            subtitle: "Native Wavetable".into(),
            macros: vec![
                MacroControl::normalized(0, "Brightness", 0.6),
                MacroControl::normalized(1, "Movement", 0.35),
            ],
            pages: vec!["Perform".into(), "Effects".into()],
        };
        let iface = build(&spec);
        assert_eq!(iface.validate(), Ok(()));
        assert_eq!(iface.stock_skin, ui::StockSkin::Minimal);
        assert_eq!(iface.pages.len(), 2);
        assert!(
            iface
                .widgets
                .iter()
                .any(|w| w.binding == ui::Binding::Macro(0))
        );
        assert!(
            iface
                .widgets
                .iter()
                .any(|w| w.binding == ui::Binding::Macro(1))
        );
        assert!(
            iface
                .widgets
                .iter()
                .any(|w| w.binding == ui::Binding::SwitchPage(ui::PageRef(1)))
        );
    }

    #[test]
    fn build_for_instrument_auto_dispatches_drum_kits_to_drum_pad_grid() {
        let zone = |id: u32, key: u8| ir::Zone {
            id,
            sample: 0,
            keys: key..=key,
            velocities: 1..=127,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root: key,
            tune: 0.0,
            volume_db: 0.0,
            pan: 0.0,
            start: 0,
            end: 0,
            start_mod: 0,
            loops: Vec::new(),
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        };
        let drum_inst = ir::Instrument {
            name: "Test Kit".into(),
            source_path: Some(std::path::PathBuf::from("Test.h2drumkit")),
            groups: vec![
                ir::Group {
                    name: "Kick".into(),
                    one_shot: true,
                    keytrack: 0.0,
                    zones: vec![zone(0, 36)],
                    ..ir::Group::DEFAULT
                },
                ir::Group {
                    name: "Snare".into(),
                    one_shot: true,
                    keytrack: 0.0,
                    zones: vec![zone(1, 38)],
                    ..ir::Group::DEFAULT
                },
            ],
            ..ir::Instrument::DEFAULT
        };
        let iface = build_for_instrument(&drum_inst, &NativeFaceSpec::default());
        assert_eq!(iface.validate(), Ok(()));
        assert!(iface.widgets.iter().any(|w| w.name == "drum_pad_0"));
        assert!(iface.widgets.iter().any(|w| w.name == "drum_pad_1"));
    }
}
