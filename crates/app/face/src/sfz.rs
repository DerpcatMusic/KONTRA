//! Compact sharp-graphite performance face for SFZ instruments.
//!
//! Renders `<control>` CC knobs (`label_ccN` / `set_ccN` / `set_hdccN`) and,
//! when built from an [`ir::Instrument`], a clickable keyswitch articulation
//! pill bar extracted from `inst.groups` (`sw_label` / `sw_lokey`).

use std::collections::BTreeMap;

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

/// One SFZ keyswitch articulation extracted from `inst.groups` (`sw_label` / `sw_lokey`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SfzKeyswitch {
    pub key: u8,
    pub label: String,
    pub is_default: bool,
}

const PAGE_W: f64 = 720.0;
const PAD: f64 = 16.0;
const HEADER_H: f64 = 68.0;
const HEADER_KNOB_W: f64 = 76.0;
const HEADER_KNOB_GAP: f64 = 8.0;
const KS_PER_ROW: usize = 6;
const KS_PILL_H: f64 = 30.0;
const KS_GAP: f64 = 8.0;
const PER_ROW: usize = 6;
const KNOB_H: f64 = 96.0;
const GAP: f64 = 10.0;

// KONTRA 8-plane achromatic graphite palette
const BG_STAGE: ui::Rgba = ui::Rgba::rgb(0x11_1111);
const BG_WELL: ui::Rgba = ui::Rgba::rgb(0x16_1616);
const BG_PANEL: ui::Rgba = ui::Rgba::rgb(0x26_2626);
const BG_CONTROL: ui::Rgba = ui::Rgba::rgb(0x35_3535);
const BORDER_SEAM: ui::Rgba = ui::Rgba::rgb(0x2E_2E2E);
const TEXT_PRIMARY: ui::Rgba = ui::Rgba::rgb(0xEA_EAEA);
const TEXT_MUTED: ui::Rgba = ui::Rgba::rgb(0x9A_9A9A);
const ACCENT_STEEL: ui::Rgba = ui::Rgba::rgb(0xAD_ADAD);
const ACCENT_AMBER: ui::Rgba = ui::Rgba::rgb(0xD4_9B54);

/// Extracts deduplicated keyswitch articulations from `inst.groups`
/// (`ir::StartRule::Keyswitch` + `group.name` from `sw_label`).
#[must_use]
pub fn extract_keyswitches(inst: &ir::Instrument) -> Vec<SfzKeyswitch> {
    let mut by_key: BTreeMap<u8, String> = BTreeMap::new();
    for group in &inst.groups {
        for (_, rule) in &group.start {
            if let ir::StartRule::Keyswitch { range } = rule {
                let key = *range.start();
                let label = group.name.trim();
                by_key
                    .entry(key)
                    .and_modify(|existing| {
                        if existing.is_empty() && !label.is_empty() {
                            *existing = label.to_owned();
                        }
                    })
                    .or_insert_with(|| label.to_owned());
            }
        }
    }
    let default_key = inst
        .default_keyswitch
        .or_else(|| by_key.keys().next().copied());
    by_key
        .into_iter()
        .map(|(key, name)| {
            let label = if name.is_empty() {
                moose_dsp::note::name(i32::from(key), 3)
            } else {
                name
            };
            SfzKeyswitch {
                key,
                label,
                is_default: default_key == Some(key),
            }
        })
        .collect()
}

/// Synthesizes a compact interactive SFZ [`ui::Interface`] combining `<control>`
/// CC knobs with any keyswitch articulations discovered on `inst.groups`.
#[must_use]
pub fn from_instrument(
    inst: &ir::Instrument,
    controls: &[kontra_format_sfz::ControlSpec],
) -> ui::Interface {
    let face_controls: Vec<SfzControl> = controls
        .iter()
        .map(|c| SfzControl {
            cc: c.cc,
            label: c.label.clone(),
            initial: c.initial,
        })
        .collect();
    let keyswitches = extract_keyswitches(inst);
    build_with_keyswitches(&inst.name, &face_controls, &keyswitches)
}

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
    build_with_keyswitches(title, controls, &[])
}

/// Synthesizes a sharp KONTRA graphite SFZ [`ui::Interface`] with optional
/// keyswitch articulation pills and MIDI CC control knobs.
#[must_use]
pub fn build_with_keyswitches(
    title: &str,
    controls: &[SfzControl],
    keyswitches: &[SfzKeyswitch],
) -> ui::Interface {
    let has_ks = !keyswitches.is_empty();
    let has_cc = !controls.is_empty() || !has_ks;

    let ks_rows = if has_ks {
        keyswitches.len().div_ceil(KS_PER_ROW)
    } else {
        0
    };
    let ks_card_h = if has_ks {
        32.0 + (ks_rows as f64) * KS_PILL_H + (ks_rows.saturating_sub(1) as f64) * KS_GAP + 12.0
    } else {
        0.0
    };

    let cc_rows = controls.len().max(1).div_ceil(PER_ROW);
    let cc_card_h = if has_cc {
        34.0 + (cc_rows as f64) * KNOB_H + (cc_rows.saturating_sub(1) as f64) * GAP + 14.0
    } else {
        0.0
    };

    let mut page_h = PAD + HEADER_H + 12.0;
    if has_ks {
        page_h += ks_card_h + if has_cc { 12.0 } else { 0.0 };
    }
    if has_cc {
        page_h += cc_card_h;
    }
    page_h += PAD;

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
                color: Some(BG_STAGE),
                ..Default::default()
            },
        }],
        ..Default::default()
    };

    // Header title + subtitle
    let header_text_w = PAGE_W - PAD * 2.0 - (HEADER_KNOB_W * 2.0 + HEADER_KNOB_GAP + 12.0);
    let mut title_w = ui::Widget::new(
        "sfz_title",
        page,
        ui::Rect {
            x: PAD,
            y: PAD + 10.0,
            width: header_text_w,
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
            y: PAD + 36.0,
            width: header_text_w,
            height: 16.0,
        },
        ui::Kind::Label,
    );
    sub_w.text = match (keyswitches.len(), controls.len()) {
        (0, cc) => format!(
            "SFZ Control Rack · {cc} CC control{}",
            if cc == 1 { "" } else { "s" }
        ),
        (ks, 0) => format!(
            "SFZ Instrument · {ks} articulation{}",
            if ks == 1 { "" } else { "s" }
        ),
        (ks, cc) => format!(
            "SFZ Control Rack · {ks} articulation{} · {cc} CC control{}",
            if ks == 1 { "" } else { "s" },
            if cc == 1 { "" } else { "s" }
        ),
    };
    sub_w.colors.on = Some(TEXT_MUTED);
    sub_w.intercepts_mouse = false;
    iface.widgets.push(sub_w);

    // Master Volume + Pan knobs in header (full 76x68 cells so dial, title & value never squish)
    let pan_x = PAGE_W - PAD - HEADER_KNOB_W;
    let vol_x = pan_x - HEADER_KNOB_GAP - HEADER_KNOB_W;

    let mut vol = ui::Widget::new(
        "sfz_master_vol",
        page,
        ui::Rect {
            x: vol_x,
            y: PAD,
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
    vol.colors.outline = Some(BORDER_SEAM);
    iface.widgets.push(vol);

    let mut pan = ui::Widget::new(
        "sfz_master_pan",
        page,
        ui::Rect {
            x: pan_x,
            y: PAD,
            width: HEADER_KNOB_W,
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
    pan.colors.on = Some(ACCENT_STEEL);
    pan.colors.background = Some(BG_WELL);
    pan.colors.outline = Some(BORDER_SEAM);
    iface.widgets.push(pan);

    let card_w = PAGE_W - PAD * 2.0;
    let mut cursor_y = PAD + HEADER_H + 12.0;

    // Keyswitch Articulation Bar
    if has_ks {
        let mut ks_card = ui::Widget::new(
            "sfz_ks_card",
            page,
            ui::Rect {
                x: PAD,
                y: cursor_y,
                width: card_w,
                height: ks_card_h,
            },
            ui::Kind::Panel,
        );
        ks_card.colors.background = Some(BG_PANEL);
        ks_card.colors.outline = Some(BORDER_SEAM);
        ks_card.intercepts_mouse = false;
        iface.widgets.push(ks_card);

        let mut ks_title = ui::Widget::new(
            "sfz_ks_title",
            page,
            ui::Rect {
                x: PAD + 12.0,
                y: cursor_y + 8.0,
                width: card_w - 24.0,
                height: 16.0,
            },
            ui::Kind::Label,
        );
        ks_title.text = "KEYSWITCH ARTICULATIONS".to_owned();
        ks_title.colors.on = Some(TEXT_MUTED);
        ks_title.intercepts_mouse = false;
        iface.widgets.push(ks_title);

        let inner_w = card_w - 24.0;
        for (row_idx, chunk) in keyswitches.chunks(KS_PER_ROW).enumerate() {
            let count = chunk.len().max(1);
            let pill_w = (inner_w - KS_GAP * ((count - 1) as f64)) / (count as f64);
            let row_y = cursor_y + 32.0 + (row_idx as f64) * (KS_PILL_H + KS_GAP);
            for (col_idx, ks) in chunk.iter().enumerate() {
                let x = PAD + 12.0 + (col_idx as f64) * (pill_w + KS_GAP);
                let note = moose_dsp::note::name(i32::from(ks.key), 3);
                let mut pill = ui::Widget::new(
                    format!("sfz_ks_{}", ks.key),
                    page,
                    ui::Rect {
                        x,
                        y: row_y,
                        width: pill_w,
                        height: KS_PILL_H,
                    },
                    ui::Kind::Button { momentary: false },
                );
                pill.text = if ks.label.eq_ignore_ascii_case(&note) {
                    note.clone()
                } else {
                    format!("{} · {note}", ks.label)
                };
                pill.tooltip = format!("Keyswitch {note} (MIDI {}) · {}", ks.key, ks.label);
                pill.binding = ui::Binding::Note {
                    key: ks.key,
                    velocity: ui::VelocityFrom::Fixed(100),
                };
                pill.initial_value = if ks.is_default { 1.0 } else { 0.0 };
                pill.value = Some(ui::Value::Integer(i32::from(ks.is_default)));
                pill.colors.on = Some(ACCENT_AMBER);
                pill.colors.off = Some(BG_CONTROL);
                pill.colors.outline = Some(BORDER_SEAM);
                iface.widgets.push(pill);
            }
        }
        cursor_y += ks_card_h + 12.0;
    }

    // CC Control Card
    if has_cc {
        let mut card = ui::Widget::new(
            "sfz_cc_card",
            page,
            ui::Rect {
                x: PAD,
                y: cursor_y,
                width: card_w,
                height: cc_card_h,
            },
            ui::Kind::Panel,
        );
        card.colors.background = Some(BG_PANEL);
        card.colors.outline = Some(BORDER_SEAM);
        card.intercepts_mouse = false;
        iface.widgets.push(card);

        let mut card_title = ui::Widget::new(
            "sfz_cc_title",
            page,
            ui::Rect {
                x: PAD + 12.0,
                y: cursor_y + 8.0,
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
            let y = cursor_y + 34.0 + (row as f64) * (KNOB_H + GAP);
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
            knob.colors.on = Some(ACCENT_STEEL);
            knob.colors.background = Some(BG_WELL);
            knob.colors.outline = Some(BORDER_SEAM);
            iface.widgets.push(knob);
        }
    }

    iface
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rects_overlap(a: ui::Rect, b: ui::Rect) -> bool {
        a.x < b.x + b.width && a.x + a.width > b.x && a.y < b.y + b.height && a.y + a.height > b.y
    }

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
        assert_eq!(tree.pages[0].background.color, Some(BG_STAGE));
        let master_vol = tree
            .widgets
            .iter()
            .find(|w| w.name == "sfz_master_vol")
            .expect("master volume");
        let master_pan = tree
            .widgets
            .iter()
            .find(|w| w.name == "sfz_master_pan")
            .expect("master pan");
        assert!(
            master_vol.rect.height >= 64.0 && master_pan.rect.height >= 64.0,
            "header knobs must have >=64px height to avoid squishing dial+value"
        );
        assert!(!rects_overlap(master_vol.rect, master_pan.rect));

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
        let page_h = tree.pages[0].size.height;
        for (i, a) in cc_knobs.iter().enumerate() {
            assert!(a.rect.y + a.rect.height <= page_h);
            for b in cc_knobs.iter().skip(i + 1) {
                assert!(
                    !rects_overlap(a.rect, b.rect),
                    "SFZ knobs overlap: {} vs {}",
                    a.name,
                    b.name
                );
            }
        }
    }

    #[test]
    fn extracts_keyswitch_articulation_pills_from_sfz_instrument_groups() {
        let sfz = r#"
<control>
label_cc1=Dynamics
set_cc1=96
label_cc11=Expression
set_cc11=110

<group>
sw_lokey=24
sw_hikey=26
sw_default=24
sw_last=24
sw_label=Sustain
<region> sample=*sine key=60

<group>
sw_lokey=24
sw_hikey=26
sw_last=25
sw_label=Spiccato
<region> sample=*sine key=60

<group>
sw_lokey=24
sw_hikey=26
sw_last=26
sw_label=Pizzicato
<region> sample=*sine key=60
"#;
        let inst = kontra_format_sfz::parse(sfz, std::path::Path::new("."));
        let controls = kontra_format_sfz::parse_controls(sfz, std::path::Path::new("."));
        let ks = extract_keyswitches(&inst);
        assert_eq!(ks.len(), 3);
        assert_eq!(ks[0].key, 24);
        assert_eq!(ks[0].label, "Sustain");
        assert!(ks[0].is_default);
        assert_eq!(ks[1].key, 25);
        assert_eq!(ks[1].label, "Spiccato");
        assert!(!ks[1].is_default);
        assert_eq!(ks[2].key, 26);
        assert_eq!(ks[2].label, "Pizzicato");

        let tree = from_instrument(&inst, &controls);
        tree.validate().expect("SFZ keyswitch face must validate");
        let pills: Vec<&ui::Widget> = tree
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("sfz_ks_") && matches!(w.kind, ui::Kind::Button { .. }))
            .collect();
        assert_eq!(pills.len(), 3);
        assert_eq!(
            pills[0].binding,
            ui::Binding::Note {
                key: 24,
                velocity: ui::VelocityFrom::Fixed(100),
            }
        );
        assert_eq!(pills[0].value, Some(ui::Value::Integer(1)));
        assert_eq!(pills[1].value, Some(ui::Value::Integer(0)));
        assert!(pills[0].text.contains("Sustain"));
        assert!(pills[1].text.contains("Spiccato"));
        for (i, a) in pills.iter().enumerate() {
            for b in pills.iter().skip(i + 1) {
                assert!(!rects_overlap(a.rect, b.rect));
            }
        }
        // Keyswitch pills must not overlap CC knobs below them.
        let cc_knobs: Vec<&ui::Widget> = tree
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("sfz_cc_") && matches!(w.kind, ui::Kind::Knob { .. }))
            .collect();
        assert_eq!(cc_knobs.len(), 2);
        for p in &pills {
            for k in &cc_knobs {
                assert!(!rects_overlap(p.rect, k.rect));
            }
        }
    }
}
