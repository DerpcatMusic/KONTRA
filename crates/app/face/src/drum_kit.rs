//! Sharp KONTRA graphite drum-pad grid face for open drum kits
//! (Hydrogen `.h2drumkit`, SF2 bank-128 percussion, and multi-piece percussion
//! instruments).

use std::collections::BTreeMap;

use kontra_ui_model as ui;
use kontra_ui_model::ir;

/// One percussion piece rendered as a velocity-sensitive pad cell in [`build`].
#[derive(Clone, Debug, PartialEq)]
pub struct DrumPad {
    /// Group index in [`ir::Instrument::groups`] targeted by Level/Pan controls.
    pub group_index: u16,
    /// Primary MIDI trigger note (`0..=127`).
    pub key: u8,
    /// Human-readable kit piece label (e.g. `"Kick"`, `"Snare"`).
    pub name: String,
    /// Initial group volume in dB (`0.0` = unity).
    pub volume_db: f32,
    /// Initial stereo pan (`-1.0..=1.0`).
    pub pan: f32,
    /// Whether the piece starts muted.
    pub muted: bool,
    /// Optional choke / voice group index (e.g. hi-hat open/closed choke).
    pub choke_group: Option<usize>,
}

/// Specification for synthesizing a KONTRA graphite drum-pad grid face.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrumKitSpec {
    pub title: String,
    pub subtitle: String,
    pub pads: Vec<DrumPad>,
}

const PAGE_W: f64 = 720.0;
const PAD: f64 = 16.0;
const TAB_BAR_H: f64 = 26.0;
const HEADER_H: f64 = 68.0;
const HEADER_KNOB_W: f64 = 76.0;
const HEADER_KNOB_GAP: f64 = 8.0;
const COLS: usize = 4;
const PADS_PER_BANK: usize = 16;
const CELL_H: f64 = 136.0;
const CELL_GAP: f64 = 10.0;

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
const ACCENT_MUTE: ui::Rgba = ui::Rgba::rgb(0xC8_4B4B);

/// Returns `true` when `inst` looks like a multi-piece drum or percussion kit
/// suitable for [`from_instrument`] (Hydrogen `.h2drumkit`, SF2 bank-128 kits,
/// or multi-group single-key percussion mappings).
#[must_use]
pub fn is_drum_kit(inst: &ir::Instrument) -> bool {
    if let Some(path) = inst.source_path.as_deref() {
        let is_hydrogen = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("h2drumkit"))
            || path
                .file_name()
                .is_some_and(|f| f.eq_ignore_ascii_case("drumkit.xml"));
        if is_hydrogen && !inst.groups.is_empty() {
            return true;
        }
    }

    let mut populated_groups = 0usize;
    let mut percussion_groups = 0usize;
    let mut distinct_keys = std::collections::BTreeSet::new();

    for group in &inst.groups {
        let Some((lo, hi)) = group_key_span(group) else {
            continue;
        };
        populated_groups += 1;
        let narrow = hi.saturating_sub(lo) <= 1;
        let percussive = narrow && (group.one_shot || group.keytrack.abs() < 0.01);
        if percussive {
            percussion_groups += 1;
            distinct_keys.insert(lo);
        }
    }

    // Require at least 2 distinct percussion keys and a clear majority of
    // populated groups to avoid hijacking melodic instruments with 1 FX group.
    distinct_keys.len() >= 2 && populated_groups >= 2 && percussion_groups * 2 >= populated_groups
}

/// Extracts per-key kit pieces from `inst.groups`, sorted ascending by MIDI key.
#[must_use]
pub fn extract_pads(inst: &ir::Instrument) -> Vec<DrumPad> {
    let mut by_key: BTreeMap<u8, DrumPad> = BTreeMap::new();

    for (idx, group) in inst.groups.iter().enumerate() {
        let Some((lo, hi)) = group_key_span(group) else {
            continue;
        };
        let key = if lo == hi {
            lo
        } else {
            group.zones.first().map_or(lo, |z| z.root)
        };
        let Ok(group_index) = u16::try_from(idx) else {
            continue;
        };
        by_key.entry(key).or_insert_with(|| {
            let trimmed = group.name.trim();
            let name = if trimmed.is_empty() {
                gm_drum_name(key).map_or_else(
                    || format!("Pad {}", moose_dsp::note::name(i32::from(key), 3)),
                    str::to_owned,
                )
            } else {
                trimmed.to_owned()
            };
            DrumPad {
                group_index,
                key,
                name,
                volume_db: group.volume_db,
                pan: group.pan.clamp(-1.0, 1.0),
                muted: group.muted,
                choke_group: group.voice_group,
            }
        });
    }

    by_key.into_values().collect()
}

/// Synthesizes a sharp KONTRA graphite drum-pad grid [`ui::Interface`] directly
/// from an [`ir::Instrument`].
#[must_use]
pub fn from_instrument(inst: &ir::Instrument) -> ui::Interface {
    let pads = extract_pads(inst);
    let title = if inst.name.is_empty() {
        "Drum Kit".to_owned()
    } else {
        inst.name.clone()
    };
    let subtitle = format!(
        "Drum Kit · {} piece{}",
        pads.len(),
        if pads.len() == 1 { "" } else { "s" }
    );
    build(&DrumKitSpec {
        title,
        subtitle,
        pads,
    })
}

/// Synthesizes a compact, sharp KONTRA graphite drum-pad grid [`ui::Interface`]
/// with velocity-sensitive pads, kit-piece labels, note badges, and per-pad
/// Level, Pan, Mute, and Solo controls.
#[must_use]
pub fn build(spec: &DrumKitSpec) -> ui::Interface {
    let pads: Vec<DrumPad> = if spec.pads.is_empty() {
        default_gm_starter_pads()
    } else {
        spec.pads.clone()
    };

    let bank_count = pads.len().div_ceil(PADS_PER_BANK).max(1);
    let multi_bank = bank_count > 1;
    let tab_offset = if multi_bank { TAB_BAR_H + 10.0 } else { 0.0 };

    let max_rows = pads
        .chunks(PADS_PER_BANK)
        .map(|chunk| chunk.len().div_ceil(COLS).max(1))
        .max()
        .unwrap_or(1);
    let grid_h = (max_rows as f64) * CELL_H + (max_rows.saturating_sub(1) as f64) * CELL_GAP;
    let page_h = PAD + tab_offset + HEADER_H + 12.0 + grid_h + PAD;

    let pages: Vec<ui::Page> = (0..bank_count)
        .map(|bank_idx| {
            let name = if multi_bank {
                format!("Bank {}", bank_label(bank_idx))
            } else if spec.title.is_empty() {
                "Drum Kit".to_owned()
            } else {
                spec.title.clone()
            };
            ui::Page {
                name,
                size: ui::Size {
                    width: PAGE_W,
                    height: page_h,
                },
                height_rows: None,
                background: ui::Background {
                    color: Some(BG_STAGE),
                    ..Default::default()
                },
            }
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

    let inner_w = PAGE_W - PAD * 2.0;
    let cell_w = (inner_w - CELL_GAP * ((COLS - 1) as f64)) / (COLS as f64);

    for (bank_idx, chunk) in pads.chunks(PADS_PER_BANK).enumerate() {
        let page = ui::PageRef(bank_idx);

        // Multi-bank switcher tabs
        if multi_bank {
            let tab_w = (inner_w / (bank_count as f64)).clamp(72.0, 140.0);
            for target_idx in 0..bank_count {
                let mut tab = ui::Widget::new(
                    format!("drum_bank_{bank_idx}_{target_idx}"),
                    page,
                    ui::Rect {
                        x: PAD + (target_idx as f64) * tab_w,
                        y: PAD,
                        width: tab_w - 4.0,
                        height: TAB_BAR_H,
                    },
                    ui::Kind::Button { momentary: false },
                );
                tab.text = format!("BANK {}", bank_label(target_idx));
                let active = bank_idx == target_idx;
                tab.initial_value = if active { 1.0 } else { 0.0 };
                tab.value = Some(ui::Value::Integer(i32::from(active)));
                tab.binding = ui::Binding::SwitchPage(ui::PageRef(target_idx));
                tab.colors.on = Some(ACCENT_AMBER);
                tab.colors.off = Some(BG_PANEL);
                tab.colors.outline = Some(BORDER_SEAM);
                iface.widgets.push(tab);
            }
        }

        // Header on each bank page
        let header_y = PAD + tab_offset;
        let header_text_w = inner_w - (HEADER_KNOB_W * 2.0 + HEADER_KNOB_GAP + 12.0);

        let mut title_w = ui::Widget::new(
            format!("drum_title_{bank_idx}"),
            page,
            ui::Rect {
                x: PAD,
                y: header_y + 10.0,
                width: header_text_w,
                height: 24.0,
            },
            ui::Kind::Label,
        );
        title_w.text = if spec.title.is_empty() {
            "Drum Kit".to_owned()
        } else {
            spec.title.clone()
        };
        title_w.colors.on = Some(TEXT_PRIMARY);
        title_w.intercepts_mouse = false;
        iface.widgets.push(title_w);

        let mut sub_w = ui::Widget::new(
            format!("drum_subtitle_{bank_idx}"),
            page,
            ui::Rect {
                x: PAD,
                y: header_y + 36.0,
                width: header_text_w,
                height: 16.0,
            },
            ui::Kind::Label,
        );
        sub_w.text = if spec.subtitle.is_empty() {
            format!(
                "Drum Kit · {} piece{}",
                pads.len(),
                if pads.len() == 1 { "" } else { "s" }
            )
        } else {
            spec.subtitle.clone()
        };
        sub_w.colors.on = Some(TEXT_MUTED);
        sub_w.intercepts_mouse = false;
        iface.widgets.push(sub_w);

        let pan_x = PAGE_W - PAD - HEADER_KNOB_W;
        let vol_x = pan_x - HEADER_KNOB_GAP - HEADER_KNOB_W;

        let mut master_vol = ui::Widget::new(
            format!("drum_master_vol_{bank_idx}"),
            page,
            ui::Rect {
                x: vol_x,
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
        master_vol.text = "Volume".to_owned();
        master_vol.initial_value = 1.0;
        master_vol.value = Some(ui::Value::Real(1.0));
        master_vol.binding = ui::Binding::Param(ui::ParamBinding::new(
            ir::Scope::Instrument,
            ir::ParamAddr::Volume,
        ));
        master_vol.colors.on = Some(ACCENT_AMBER);
        master_vol.colors.background = Some(BG_WELL);
        master_vol.colors.outline = Some(BORDER_SEAM);
        iface.widgets.push(master_vol);

        let mut master_pan = ui::Widget::new(
            format!("drum_master_pan_{bank_idx}"),
            page,
            ui::Rect {
                x: pan_x,
                y: header_y,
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
        master_pan.text = "Pan".to_owned();
        master_pan.initial_value = 0.0;
        master_pan.value = Some(ui::Value::Real(0.0));
        master_pan.binding = ui::Binding::Param(ui::ParamBinding::new(
            ir::Scope::Instrument,
            ir::ParamAddr::Pan,
        ));
        master_pan.colors.on = Some(ACCENT_STEEL);
        master_pan.colors.background = Some(BG_WELL);
        master_pan.colors.outline = Some(BORDER_SEAM);
        iface.widgets.push(master_pan);

        let grid_y = header_y + HEADER_H + 12.0;

        for (local_idx, pad) in chunk.iter().enumerate() {
            let global_idx = bank_idx * PADS_PER_BANK + local_idx;
            let row = local_idx / COLS;
            let col = local_idx % COLS;
            let cx = PAD + (col as f64) * (cell_w + CELL_GAP);
            let cy = grid_y + (row as f64) * (CELL_H + CELL_GAP);

            // Pad cell frame
            let mut card = ui::Widget::new(
                format!("drum_cell_{global_idx}"),
                page,
                ui::Rect {
                    x: cx,
                    y: cy,
                    width: cell_w,
                    height: CELL_H,
                },
                ui::Kind::Panel,
            );
            card.colors.background = Some(BG_PANEL);
            card.colors.outline = Some(BORDER_SEAM);
            card.intercepts_mouse = false;
            iface.widgets.push(card);

            // Top row: Kit-piece label + MIDI note badge
            let badge_w = 50.0;
            let mut name_lbl = ui::Widget::new(
                format!("drum_name_{global_idx}"),
                page,
                ui::Rect {
                    x: cx + 8.0,
                    y: cy + 6.0,
                    width: (cell_w - badge_w - 20.0).max(40.0),
                    height: 18.0,
                },
                ui::Kind::Label,
            );
            name_lbl.text.clone_from(&pad.name);
            name_lbl.colors.on = Some(TEXT_PRIMARY);
            name_lbl.intercepts_mouse = false;
            iface.widgets.push(name_lbl);

            let note_name = moose_dsp::note::name(i32::from(pad.key), 3);
            let mut badge = ui::Widget::new(
                format!("drum_note_{global_idx}"),
                page,
                ui::Rect {
                    x: cx + cell_w - badge_w - 8.0,
                    y: cy + 6.0,
                    width: badge_w,
                    height: 18.0,
                },
                ui::Kind::Label,
            );
            badge.text = format!("{note_name}·{}", pad.key);
            badge.colors.background = Some(BG_WELL);
            badge.colors.outline = Some(BORDER_SEAM);
            badge.colors.on = Some(TEXT_MUTED);
            badge.intercepts_mouse = false;
            iface.widgets.push(badge);

            // Center: velocity-sensitive clickable strike pad
            let mut hit = ui::Widget::new(
                format!("drum_pad_{global_idx}"),
                page,
                ui::Rect {
                    x: cx + 8.0,
                    y: cy + 28.0,
                    width: cell_w - 16.0,
                    height: 50.0,
                },
                ui::Kind::Button { momentary: true },
            );
            hit.text.clone_from(&pad.name);
            hit.tooltip = match pad.choke_group {
                Some(choke) => {
                    format!(
                        "{} · {note_name} (MIDI {}) · Choke {choke} · vertical velocity",
                        pad.name, pad.key
                    )
                }
                None => format!(
                    "{} · {note_name} (MIDI {}) · vertical velocity",
                    pad.name, pad.key
                ),
            };
            hit.binding = ui::Binding::Note {
                key: pad.key,
                velocity: ui::VelocityFrom::Vertical,
            };
            hit.colors.on = Some(ACCENT_AMBER);
            hit.colors.off = Some(BG_CONTROL);
            hit.colors.outline = Some(BORDER_SEAM);
            iface.widgets.push(hit);

            // Bottom strip: Level knob, Pan knob, Mute (M), Solo (S)
            let ctrl_y = cy + 84.0;
            let knob_size = 44.0;
            let init_gain = db_to_linear(pad.volume_db).clamp(0.0, 2.0);

            let mut lvl = ui::Widget::new(
                format!("drum_lvl_{global_idx}"),
                page,
                ui::Rect {
                    x: cx + 8.0,
                    y: ctrl_y,
                    width: knob_size,
                    height: knob_size,
                },
                ui::Kind::Knob {
                    range: ui::Range {
                        min: 0.0,
                        max: 2.0,
                        default: init_gain,
                        step: Some(0.01),
                    },
                    display: ui::Display {
                        ratio: 1.0,
                        unit: "LinearGain".to_owned(),
                        format: ui::ValueFormat::CompactTrimmed,
                    },
                },
            );
            lvl.text = "Lvl".to_owned();
            lvl.tooltip = format!("{} Level", pad.name);
            lvl.initial_value = init_gain;
            lvl.value = Some(ui::Value::Real(init_gain));
            lvl.binding = ui::Binding::Param(ui::ParamBinding::new(
                ir::Scope::Group(pad.group_index),
                ir::ParamAddr::Volume,
            ));
            lvl.colors.on = Some(ACCENT_AMBER);
            lvl.colors.background = Some(BG_WELL);
            lvl.colors.outline = Some(BORDER_SEAM);
            iface.widgets.push(lvl);

            let init_pan = f64::from(pad.pan.clamp(-1.0, 1.0));
            let mut pan_k = ui::Widget::new(
                format!("drum_pan_{global_idx}"),
                page,
                ui::Rect {
                    x: cx + 8.0 + knob_size + 6.0,
                    y: ctrl_y,
                    width: knob_size,
                    height: knob_size,
                },
                ui::Kind::Knob {
                    range: ui::Range {
                        min: -1.0,
                        max: 1.0,
                        default: init_pan,
                        step: Some(0.01),
                    },
                    display: ui::Display {
                        ratio: 1.0,
                        unit: "Pan".to_owned(),
                        format: ui::ValueFormat::CompactTrimmed,
                    },
                },
            );
            pan_k.text = "Pan".to_owned();
            pan_k.tooltip = format!("{} Pan", pad.name);
            pan_k.initial_value = init_pan;
            pan_k.value = Some(ui::Value::Real(init_pan));
            pan_k.binding = ui::Binding::Param(ui::ParamBinding::new(
                ir::Scope::Group(pad.group_index),
                ir::ParamAddr::Pan,
            ));
            pan_k.colors.on = Some(ACCENT_STEEL);
            pan_k.colors.background = Some(BG_WELL);
            pan_k.colors.outline = Some(BORDER_SEAM);
            iface.widgets.push(pan_k);

            let btn_x = cx + cell_w - 8.0 - 44.0;
            let mut mute_btn = ui::Widget::new(
                format!("drum_mute_{global_idx}"),
                page,
                ui::Rect {
                    x: btn_x,
                    y: ctrl_y + 1.0,
                    width: 44.0,
                    height: 19.0,
                },
                ui::Kind::Button { momentary: false },
            );
            mute_btn.text = "M".to_owned();
            mute_btn.tooltip = format!("Mute {}", pad.name);
            mute_btn.initial_value = if pad.muted { 1.0 } else { 0.0 };
            mute_btn.value = Some(ui::Value::Integer(i32::from(pad.muted)));
            mute_btn.colors.on = Some(ACCENT_MUTE);
            mute_btn.colors.off = Some(BG_WELL);
            mute_btn.colors.outline = Some(BORDER_SEAM);
            iface.widgets.push(mute_btn);

            let mut solo_btn = ui::Widget::new(
                format!("drum_solo_{global_idx}"),
                page,
                ui::Rect {
                    x: btn_x,
                    y: ctrl_y + 24.0,
                    width: 44.0,
                    height: 19.0,
                },
                ui::Kind::Button { momentary: false },
            );
            solo_btn.text = "S".to_owned();
            solo_btn.tooltip = format!("Solo {}", pad.name);
            solo_btn.initial_value = 0.0;
            solo_btn.value = Some(ui::Value::Integer(0));
            solo_btn.colors.on = Some(ACCENT_AMBER);
            solo_btn.colors.off = Some(BG_WELL);
            solo_btn.colors.outline = Some(BORDER_SEAM);
            iface.widgets.push(solo_btn);
        }
    }

    iface
}

fn group_key_span(group: &ir::Group) -> Option<(u8, u8)> {
    let mut lo = u8::MAX;
    let mut hi = 0u8;
    for zone in &group.zones {
        lo = lo.min(*zone.keys.start());
        hi = hi.max(*zone.keys.end());
    }
    (lo <= hi).then_some((lo, hi))
}

fn db_to_linear(db: f32) -> f64 {
    if !db.is_finite() || db <= -96.0 {
        0.0
    } else {
        10.0_f64.powf(f64::from(db) / 20.0)
    }
}

fn bank_label(idx: usize) -> String {
    if idx < 26 {
        char::from(b'A' + idx as u8).to_string()
    } else {
        format!("{}", idx + 1)
    }
}

fn gm_drum_name(key: u8) -> Option<&'static str> {
    Some(match key {
        35 => "Acoustic Kick",
        36 => "Kick",
        37 => "Rimshot",
        38 => "Snare",
        39 => "Clap",
        40 => "Electric Snare",
        41 => "Low Floor Tom",
        42 => "Closed Hat",
        43 => "High Floor Tom",
        44 => "Pedal Hat",
        45 => "Low Tom",
        46 => "Open Hat",
        47 => "Mid Tom",
        48 => "High Tom",
        49 => "Crash 1",
        50 => "High Tom 2",
        51 => "Ride 1",
        52 => "China",
        53 => "Ride Bell",
        54 => "Tambourine",
        55 => "Splash",
        56 => "Cowbell",
        57 => "Crash 2",
        59 => "Ride 2",
        _ => return None,
    })
}

fn default_gm_starter_pads() -> Vec<DrumPad> {
    [
        (36, "Kick"),
        (38, "Snare"),
        (42, "Closed Hat"),
        (46, "Open Hat"),
        (45, "Low Tom"),
        (47, "Mid Tom"),
        (49, "Crash 1"),
        (51, "Ride 1"),
    ]
    .into_iter()
    .enumerate()
    .map(|(idx, (key, name))| DrumPad {
        group_index: idx as u16,
        key,
        name: name.to_owned(),
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        choke_group: None,
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rects_overlap(a: ui::Rect, b: ui::Rect) -> bool {
        a.x < b.x + b.width && a.x + a.width > b.x && a.y < b.y + b.height && a.y + a.height > b.y
    }

    fn test_zone(id: u32, keys: std::ops::RangeInclusive<u8>, root: u8) -> ir::Zone {
        ir::Zone {
            id,
            sample: 0,
            keys,
            velocities: 1..=127,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root,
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
        }
    }

    fn make_drum_instrument(pieces: &[(u8, &str, bool)]) -> ir::Instrument {
        let groups = pieces
            .iter()
            .enumerate()
            .map(|(i, &(key, name, muted))| ir::Group {
                name: name.to_owned(),
                one_shot: true,
                keytrack: 0.0,
                muted,
                zones: vec![test_zone(i as u32, key..=key, key)],
                ..ir::Group::DEFAULT
            })
            .collect();
        ir::Instrument {
            name: "Hydrogen GM Kit".to_owned(),
            source_path: Some(std::path::PathBuf::from("GMkit.h2drumkit")),
            groups,
            ..ir::Instrument::DEFAULT
        }
    }

    #[test]
    fn detects_drum_kits_and_rejects_melodic_instruments() {
        let kit = make_drum_instrument(&[
            (36, "Kick", false),
            (38, "Snare", false),
            (42, "Closed Hat", false),
            (46, "Open Hat", true),
        ]);
        assert!(is_drum_kit(&kit));

        // Melodic piano spanning wide key ranges must NOT trigger drum kit detection.
        let melodic = ir::Instrument {
            name: "Grand Piano".to_owned(),
            groups: vec![
                ir::Group {
                    name: "Close".to_owned(),
                    one_shot: false,
                    keytrack: 1.0,
                    zones: vec![test_zone(0, 21..=108, 60)],
                    ..ir::Group::DEFAULT
                },
                ir::Group {
                    name: "Room".to_owned(),
                    one_shot: false,
                    keytrack: 1.0,
                    zones: vec![test_zone(1, 21..=108, 60)],
                    ..ir::Group::DEFAULT
                },
            ],
            ..ir::Instrument::DEFAULT
        };
        assert!(!is_drum_kit(&melodic));
    }

    #[test]
    fn builds_valid_non_overlapping_drum_pad_grid_with_velocity_pads_and_mixer_controls() {
        let kit = make_drum_instrument(&[
            (36, "Kick", false),
            (38, "Snare", false),
            (42, "Closed Hat", false),
            (46, "Open Hat", true),
            (45, "Low Tom", false),
            (47, "Mid Tom", false),
            (49, "Crash", false),
            (51, "Ride", false),
        ]);
        let tree = from_instrument(&kit);
        tree.validate().expect("drum kit face must validate");
        assert_eq!(tree.stock_skin, ui::StockSkin::Minimal);
        assert_eq!(tree.pages.len(), 1);
        assert_eq!(tree.pages[0].background.color, Some(BG_STAGE));

        let strike_pads: Vec<&ui::Widget> = tree
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("drum_pad_"))
            .collect();
        assert_eq!(strike_pads.len(), 8);
        assert_eq!(
            strike_pads[0].binding,
            ui::Binding::Note {
                key: 36,
                velocity: ui::VelocityFrom::Vertical,
            }
        );

        let lvl_0 = tree
            .widgets
            .iter()
            .find(|w| w.name == "drum_lvl_0")
            .expect("pad 0 level knob");
        assert_eq!(
            lvl_0.binding,
            ui::Binding::Param(ui::ParamBinding::new(
                ir::Scope::Group(0),
                ir::ParamAddr::Volume
            ))
        );
        let pan_0 = tree
            .widgets
            .iter()
            .find(|w| w.name == "drum_pan_0")
            .expect("pad 0 pan knob");
        assert_eq!(
            pan_0.binding,
            ui::Binding::Param(ui::ParamBinding::new(
                ir::Scope::Group(0),
                ir::ParamAddr::Pan
            ))
        );
        // Sorted ascending by MIDI key: 36, 38, 42, 45, 46 (Open Hat, muted), 47, 49, 51.
        let mute_open_hat = tree
            .widgets
            .iter()
            .find(|w| w.name == "drum_mute_4")
            .expect("Open Hat (key 46, sorted index 4) mute button");
        assert_eq!(mute_open_hat.value, Some(ui::Value::Integer(1)));

        // Every interactive widget must stay inside page bounds and never overlap a sibling.
        let interactive: Vec<&ui::Widget> =
            tree.widgets.iter().filter(|w| w.intercepts_mouse).collect();
        let page = &tree.pages[0].size;
        for (i, a) in interactive.iter().enumerate() {
            assert!(
                a.rect.x >= 0.0
                    && a.rect.y >= 0.0
                    && a.rect.x + a.rect.width <= page.width + 0.01
                    && a.rect.y + a.rect.height <= page.height + 0.01,
                "widget {} out of page bounds: {:?} vs {:?}",
                a.name,
                a.rect,
                page
            );
            for b in interactive.iter().skip(i + 1) {
                assert!(
                    !rects_overlap(a.rect, b.rect),
                    "drum kit interactive widgets overlap: {} ({:?}) vs {} ({:?})",
                    a.name,
                    a.rect,
                    b.name,
                    b.rect
                );
            }
        }
    }

    #[test]
    fn paginates_kits_over_16_pads_with_switch_page_bank_tabs() {
        let pieces: Vec<(u8, &str, bool)> = (0..20u8).map(|i| (36 + i, "", false)).collect();
        let kit = make_drum_instrument(&pieces);
        let tree = from_instrument(&kit);
        tree.validate().expect("multi-bank drum kit must validate");
        assert_eq!(tree.pages.len(), 2);
        assert!(
            tree.widgets
                .iter()
                .any(|w| w.binding == ui::Binding::SwitchPage(ui::PageRef(1)))
        );
        let bank_b_pads = tree
            .widgets
            .iter()
            .filter(|w| w.page == ui::PageRef(1) && w.name.starts_with("drum_pad_"))
            .count();
        assert_eq!(bank_b_pads, 4);
    }
}
