//! Native Ample Sound instrument interface builder (`ir::Instrument` -> `ui::Interface`).
//!
//! Renders a clean, script-free studio panel for Ample Sound guitar and bass
//! libraries (`.ascf` / `*_DBConfig.cf` / `.acpf` / `.aspreset` / `.amp`):
//! - Header bar with instrument title, string/perspective summary, master volume/pan, and stereo meters.
//! - Vector 22-fret guitar/bass fretboard (`Kind::Canvas`) with logarithmic fret spacing,
//!   pearl inlays, graduated strings, and active capo bar.
//! - Clickable keyswitch articulation bar (`Binding::Note`).
//! - Mic/pickup perspective bus mixer (`Binding::Param(Scope::Bus(i), Volume)`).
//! - Live capo & transient attack controls (`Binding::Rebuild`).
//! - Amp/Cab/FX rack macro controls derived from `inst.inserts` (`Binding::Param(Scope::Instrument, EffectParam)`).
//! - Semantic keybed color map (`keybed` + `key_names`) distinguishing keyswitches,
//!   pitched playable range, and unpitched FX/strum/body-hit triggers.

use std::collections::{BTreeMap, BTreeSet};

use kontra_ui_model::{
    self as ui, Binding, Colors, Display, Interface, Kind, Orientation, Page, PageRef, Paint,
    ParamBinding, ParamMap, PictureSizing, Range, Rect, Rgba, Seg, Size, Source, StockSkin,
    ValueFormat, VelocityFrom, Widget, ir,
};

const PAGE_W: f64 = 900.0;
const PAGE_H: f64 = 440.0;
const PAD: f64 = 16.0;

// Studio palette (warm dark graphite + rosewood/amber guitar accents)
const BG_PAGE: Rgba = Rgba::rgb(0x1B_1D22);
const BG_CARD: Rgba = Rgba::rgb(0x24_2830);
const BORDER_CARD: Rgba = Rgba::rgb(0x34_3A46);
const ACCENT_AMBER: Rgba = Rgba::rgb(0xE0_9145);
const ACCENT_BLUE: Rgba = Rgba::rgb(0x4E_9AF1);
const ACCENT_GREEN: Rgba = Rgba::rgb(0x48_B878);
const TEXT_PRIMARY: Rgba = Rgba::rgb(0xF2_EFE9);
const TEXT_MUTED: Rgba = Rgba::rgb(0x9A_A3B2);

// Fretboard vector palette
const FRETBOARD_WOOD: Rgba = Rgba::rgb(0x38_2318);
const FRETBOARD_EDGE: Rgba = Rgba::rgb(0x52_3628);
const NUT_BONE: Rgba = Rgba::rgb(0xE8_E2D5);
const FRET_WIRE: Rgba = Rgba::rgb(0xB4_BCC8);
const INLAY_PEARL: Rgba = Rgba::rgb(0xDC_D6C8);
const STRING_STEEL: Rgba = Rgba::rgb(0xD8_CFC0);
const CAPO_BAR: Rgba = Rgba::rgb(0xE0_9145);

const FRET_COUNT: usize = 22;

/// Builds a validated [`ui::Interface`] for an Ample Sound [`ir::Instrument`].
#[must_use]
pub fn interface(inst: &ir::Instrument, overrides: &BTreeMap<String, String>) -> Interface {
    let page = PageRef(0);
    let capo = overrides
        .get("capo")
        .and_then(|s| s.parse::<i8>().ok())
        .unwrap_or(0)
        .clamp(-12, 24);
    let post_attack = overrides
        .get("sample_start_mode")
        .is_some_and(|v| v.eq_ignore_ascii_case("post_attack") || v == "1");

    let string_count = infer_string_count(inst);
    let keyswitches = collect_keyswitches(inst);

    let mut ui_iface = Interface {
        source: Source::Generated,
        performance: true,
        picture_sizing: PictureSizing::PreserveAuthoredRect,
        stock_skin: StockSkin::Minimal,
        pages: vec![Page {
            name: if inst.name.is_empty() {
                "Ample Sound".to_owned()
            } else {
                inst.name.clone()
            },
            size: Size {
                width: PAGE_W,
                height: PAGE_H,
            },
            height_rows: None,
            background: ui::Background {
                color: Some(BG_PAGE),
                ..ui::Background::default()
            },
        }],
        ..Interface::default()
    };

    build_header(&mut ui_iface, page, inst, string_count);
    build_fretboard(&mut ui_iface, page, string_count, capo);
    build_keyswitch_bar(&mut ui_iface, page, &keyswitches, inst.default_keyswitch);
    build_perspective_mixer(&mut ui_iface, page, inst);
    build_capo_and_mode_card(&mut ui_iface, page, capo, post_attack);
    build_fx_rack_card(&mut ui_iface, page, inst);
    populate_keybed(&mut ui_iface, inst, &keyswitches);

    ui_iface
}

/// Convenience wrapper with empty translator overrides.
#[must_use]
pub fn interface_default(inst: &ir::Instrument) -> Interface {
    interface(inst, &BTreeMap::new())
}

fn infer_string_count(inst: &ir::Instrument) -> usize {
    let bus_count = inst.buses.len().max(1);
    if inst.voice_groups.len() > 1 {
        let per_layer = (inst.voice_groups.len() - 1) / bus_count;
        if (4..=9).contains(&per_layer) {
            return per_layer;
        }
    }
    let mut max_s = 0usize;
    for g in &inst.groups {
        let base = g.name.split(':').nth(1).unwrap_or(&g.name);
        let base = base.split('#').next().unwrap_or(base);
        let digits: String = base
            .chars()
            .rev()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        if let Ok(n) = digits.parse::<usize>()
            && (1..=9).contains(&n)
        {
            max_s = max_s.max(n);
        }
    }
    if (4..=9).contains(&max_s) { max_s } else { 6 }
}

fn collect_keyswitches(inst: &ir::Instrument) -> Vec<(u8, String)> {
    let mut by_key: BTreeMap<u8, String> = BTreeMap::new();
    for g in &inst.groups {
        let label = articulation_short_label(&g.name);
        for (_, rule) in &g.start {
            if let ir::StartRule::Keyswitch { range } = rule {
                let key = *range.start();
                by_key.entry(key).or_insert_with(|| label.clone());
            }
        }
    }
    by_key.into_iter().collect()
}

fn articulation_short_label(group_name: &str) -> String {
    let raw = group_name.split(':').nth(1).unwrap_or(group_name);
    let raw = raw.split('#').next().unwrap_or(raw);
    let prefix = raw.trim_end_matches(|c: char| c.is_ascii_digit());
    match prefix {
        "Sus" | "FA" => "Sustain".to_owned(),
        "NH" => "Harmonic".to_owned(),
        "PM" => "Palm Mute".to_owned(),
        "SI" | "SO" => "Slide In/Out".to_owned(),
        "SD" | "SU" => "Legato Slide".to_owned(),
        "HO" | "PO" | "HOM" | "POM" => "Hammer/Pull".to_owned(),
        "SG" => "Slide Guitar".to_owned(),
        "Tap" => "Tap".to_owned(),
        "PH" => "Pinch Harm".to_owned(),
        "Pop" => "Pop".to_owned(),
        other if !other.is_empty() => other.to_owned(),
        _ => "Articulation".to_owned(),
    }
}

fn midi_note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let name = NAMES.get(usize::from(note % 12)).copied().unwrap_or("C");
    let oct = i32::from(note / 12) - 2;
    format!("{name}{oct}")
}

fn make_card(name: &str, page: PageRef, rect: Rect) -> Widget {
    let mut w = Widget::new(name, page, rect, Kind::Panel);
    w.colors = Colors {
        background: Some(BG_CARD),
        outline: Some(BORDER_CARD),
        ..Colors::default()
    };
    w.intercepts_mouse = false;
    w
}

fn make_label(
    name: &str,
    page: PageRef,
    rect: Rect,
    text: impl Into<String>,
    color: Rgba,
) -> Widget {
    let mut w = Widget::new(name, page, rect, Kind::Label);
    w.text = text.into();
    w.colors = Colors {
        on: Some(color),
        ..Colors::default()
    };
    w.intercepts_mouse = false;
    w
}

fn build_header(iface: &mut Interface, page: PageRef, inst: &ir::Instrument, string_count: usize) {
    let y = 12.0;
    let h = 42.0;

    let title = if inst.name.is_empty() {
        "Ample Sound".to_owned()
    } else {
        inst.name.clone()
    };
    iface.widgets.push(make_label(
        "ample_title",
        page,
        Rect {
            x: PAD,
            y: y + 2.0,
            width: 320.0,
            height: 22.0,
        },
        title,
        TEXT_PRIMARY,
    ));

    let subtitle = format!(
        "{string_count}-String · {} mic{} · {} groups",
        inst.buses.len().max(1),
        if inst.buses.len() == 1 { "" } else { "s" },
        inst.groups.len()
    );
    iface.widgets.push(make_label(
        "ample_subtitle",
        page,
        Rect {
            x: PAD,
            y: y + 24.0,
            width: 320.0,
            height: 16.0,
        },
        subtitle,
        TEXT_MUTED,
    ));

    // Master Volume knob
    let mut vol = Widget::new(
        "ample_master_vol",
        page,
        Rect {
            x: 690.0,
            y,
            width: 68.0,
            height: h,
        },
        Kind::Knob {
            range: Range {
                min: -24.0,
                max: 6.0,
                default: f64::from(inst.output.volume_db).clamp(-24.0, 6.0),
                step: Some(0.1),
            },
            display: Display {
                ratio: 1.0,
                unit: "Decibels".to_owned(),
                format: ValueFormat::CompactTrimmed,
            },
        },
    );
    vol.text = "Master".to_owned();
    vol.initial_value = f64::from(inst.output.volume_db).clamp(-24.0, 6.0);
    vol.binding = Binding::Param(ParamBinding::new(
        ir::Scope::Instrument,
        ir::ParamAddr::Volume,
    ));
    vol.colors = Colors {
        on: Some(ACCENT_AMBER),
        ..Colors::default()
    };
    iface.widgets.push(vol);

    // Master Pan knob
    let mut pan = Widget::new(
        "ample_master_pan",
        page,
        Rect {
            x: 766.0,
            y,
            width: 68.0,
            height: h,
        },
        Kind::Knob {
            range: Range {
                min: -1.0,
                max: 1.0,
                default: f64::from(inst.output.pan).clamp(-1.0, 1.0),
                step: Some(0.01),
            },
            display: Display {
                ratio: 1.0,
                unit: "Pan".to_owned(),
                format: ValueFormat::CompactTrimmed,
            },
        },
    );
    pan.text = "Pan".to_owned();
    pan.initial_value = f64::from(inst.output.pan).clamp(-1.0, 1.0);
    pan.binding = Binding::Param(ParamBinding::new(ir::Scope::Instrument, ir::ParamAddr::Pan));
    pan.colors = Colors {
        on: Some(ACCENT_BLUE),
        ..Colors::default()
    };
    iface.widgets.push(pan);

    // Stereo output meters
    for ch in 0..2u8 {
        let mut meter = Widget::new(
            format!("ample_meter_{ch}"),
            page,
            Rect {
                x: 848.0 + f64::from(ch) * 18.0,
                y: y + 2.0,
                width: 14.0,
                height: h - 4.0,
            },
            Kind::LevelMeter {
                orientation: Orientation::Vertical,
                channel: Some(ch),
                bus: None,
            },
        );
        meter.binding = Binding::Meter {
            bus: None,
            channel: ch,
        };
        meter.intercepts_mouse = false;
        iface.widgets.push(meter);
    }
}

fn fret_x(fret: usize, nut_x: f64, span_w: f64) -> f64 {
    // Authentic 12-TET logarithmic fret spacing normalized to 22 frets.
    let norm = 1.0 - 2.0_f64.powf(-(FRET_COUNT as f64) / 12.0);
    let pos = 1.0 - 2.0_f64.powf(-(fret as f64) / 12.0);
    nut_x + (pos / norm) * span_w
}

fn rect_path(x: f64, y: f64, w: f64, h: f64) -> Vec<Seg> {
    vec![
        Seg::Move([x, y]),
        Seg::Line([x + w, y]),
        Seg::Line([x + w, y + h]),
        Seg::Line([x, y + h]),
        Seg::Close,
    ]
}

fn build_fretboard(iface: &mut Interface, page: PageRef, string_count: usize, capo: i8) {
    let rect = Rect {
        x: PAD,
        y: 62.0,
        width: PAGE_W - PAD * 2.0,
        height: 140.0,
    };
    let w = rect.width;
    let h = rect.height;
    let nut_x = 24.0;
    let span_w = w - nut_x - 16.0;

    let mut paints = Vec::new();

    // Rosewood fretboard body
    paints.push(Paint {
        path: rect_path(0.0, 0.0, w, h),
        fill: Some(FRETBOARD_WOOD),
        stroke: Some((FRETBOARD_EDGE, 2.0)),
    });

    // Bone nut at fret 0
    paints.push(Paint {
        path: rect_path(nut_x - 4.0, 2.0, 6.0, h - 4.0),
        fill: Some(NUT_BONE),
        stroke: None,
    });

    // 22 nickel frets
    for fret in 1..=FRET_COUNT {
        let fx = fret_x(fret, nut_x, span_w);
        paints.push(Paint {
            path: vec![Seg::Move([fx, 2.0]), Seg::Line([fx, h - 2.0])],
            fill: None,
            stroke: Some((FRET_WIRE, 1.5)),
        });
    }

    // Pearl fret inlays (3, 5, 7, 9, 12 double, 15, 17, 19, 21)
    for fret in [3usize, 5, 7, 9, 12, 15, 17, 19, 21] {
        let x0 = fret_x(fret - 1, nut_x, span_w);
        let x1 = fret_x(fret, nut_x, span_w);
        let cx = 0.5 * (x0 + x1);
        let r = 4.0;
        if fret == 12 {
            for cy in [h * 0.28, h * 0.72] {
                paints.push(Paint {
                    path: rect_path(cx - r, cy - r, r * 2.0, r * 2.0),
                    fill: Some(INLAY_PEARL),
                    stroke: None,
                });
            }
        } else {
            let cy = h * 0.5;
            paints.push(Paint {
                path: rect_path(cx - r, cy - r, r * 2.0, r * 2.0),
                fill: Some(INLAY_PEARL),
                stroke: None,
            });
        }
    }

    // Active capo bar
    if capo > 0 {
        let fret = usize::try_from(capo).unwrap_or(0).min(FRET_COUNT);
        if fret >= 1 {
            let x0 = fret_x(fret - 1, nut_x, span_w);
            let x1 = fret_x(fret, nut_x, span_w);
            let cx = 0.5 * (x0 + x1);
            paints.push(Paint {
                path: rect_path(cx - 4.0, 2.0, 8.0, h - 4.0),
                fill: Some(CAPO_BAR),
                stroke: Some((BG_PAGE, 1.0)),
            });
        }
    }

    // Graduated steel strings (high string 1 at top -> low string N at bottom)
    let count = string_count.clamp(4, 9);
    let top_pad = 14.0;
    let bot_pad = 14.0;
    let usable_h = h - top_pad - bot_pad;
    for s in 0..count {
        let frac = if count > 1 {
            (s as f64) / ((count - 1) as f64)
        } else {
            0.5
        };
        let sy = top_pad + frac * usable_h;
        let gauge = 1.0 + frac * 1.8;
        paints.push(Paint {
            path: vec![Seg::Move([4.0, sy]), Seg::Line([w - 4.0, sy])],
            fill: None,
            stroke: Some((STRING_STEEL, gauge)),
        });
    }

    let mut canvas = Widget::new("ample_fretboard", page, rect, Kind::Canvas(paints));
    canvas.intercepts_mouse = false;
    iface.widgets.push(canvas);
}

fn build_keyswitch_bar(
    iface: &mut Interface,
    page: PageRef,
    keyswitches: &[(u8, String)],
    default_ks: Option<u8>,
) {
    let y = 212.0;
    let h = 46.0;
    let total_w = PAGE_W - PAD * 2.0;

    if keyswitches.is_empty() {
        iface.widgets.push(make_label(
            "ample_ks_empty",
            page,
            Rect {
                x: PAD,
                y: y + 12.0,
                width: total_w,
                height: 22.0,
            },
            "Single-articulation instrument (no keyswitches)",
            TEXT_MUTED,
        ));
        return;
    }

    let gap = 8.0;
    let count = keyswitches.len().min(12);
    let btn_w = ((total_w - gap * ((count - 1) as f64)) / (count as f64)).max(56.0);
    for (idx, (key, label)) in keyswitches.iter().take(count).enumerate() {
        let x = PAD + (idx as f64) * (btn_w + gap);
        let mut btn = Widget::new(
            format!("ample_ks_{idx}"),
            page,
            Rect {
                x,
                y,
                width: btn_w,
                height: h,
            },
            Kind::Button { momentary: false },
        );
        btn.text = format!("{label}\n{}", midi_note_name(*key));
        btn.binding = Binding::Note {
            key: *key,
            velocity: VelocityFrom::Fixed(100),
        };
        if default_ks == Some(*key) {
            btn.initial_value = 1.0;
        }
        btn.colors = Colors {
            background: Some(BG_CARD),
            on: Some(ACCENT_AMBER),
            off: Some(TEXT_MUTED),
            outline: Some(BORDER_CARD),
            ..Colors::default()
        };
        iface.widgets.push(btn);
    }
}

fn build_perspective_mixer(iface: &mut Interface, page: PageRef, inst: &ir::Instrument) {
    let card_rect = Rect {
        x: PAD,
        y: 268.0,
        width: 316.0,
        height: 156.0,
    };
    iface
        .widgets
        .push(make_card("ample_mics_card", page, card_rect));
    iface.widgets.push(make_label(
        "ample_mics_title",
        page,
        Rect {
            x: card_rect.x + 12.0,
            y: card_rect.y + 8.0,
            width: card_rect.width - 24.0,
            height: 18.0,
        },
        "MIC / PICKUP PERSPECTIVES",
        TEXT_MUTED,
    ));

    if inst.buses.is_empty() {
        iface.widgets.push(make_label(
            "ample_mics_empty",
            page,
            Rect {
                x: card_rect.x + 12.0,
                y: card_rect.y + 64.0,
                width: card_rect.width - 24.0,
                height: 20.0,
            },
            "Direct Output",
            TEXT_PRIMARY,
        ));
        return;
    }

    let count = inst.buses.len().min(4);
    let inner_w = card_rect.width - 24.0;
    let gap = 8.0;
    let slot_w = (inner_w - gap * ((count - 1) as f64)) / (count as f64);

    for (idx, bus) in inst.buses.iter().take(count).enumerate() {
        let x = card_rect.x + 12.0 + (idx as f64) * (slot_w + gap);
        let default_db = f64::from(bus.volume_db).clamp(-36.0, 6.0);
        let mut knob = Widget::new(
            format!("ample_bus_vol_{idx}"),
            page,
            Rect {
                x,
                y: card_rect.y + 34.0,
                width: slot_w,
                height: 108.0,
            },
            Kind::Knob {
                range: Range {
                    min: -36.0,
                    max: 6.0,
                    default: default_db,
                    step: Some(0.1),
                },
                display: Display {
                    ratio: 1.0,
                    unit: "Decibels".to_owned(),
                    format: ValueFormat::CompactTrimmed,
                },
            },
        );
        knob.text = bus.name.split(" (").next().unwrap_or(&bus.name).to_owned();
        knob.initial_value = default_db;
        knob.binding = Binding::Param(ParamBinding::new(
            ir::Scope::Bus(u16::try_from(idx).unwrap_or(u16::MAX)),
            ir::ParamAddr::Volume,
        ));
        knob.colors = Colors {
            on: Some(ACCENT_AMBER),
            ..Colors::default()
        };
        iface.widgets.push(knob);
    }
}

fn build_capo_and_mode_card(iface: &mut Interface, page: PageRef, capo: i8, post_attack: bool) {
    let card_rect = Rect {
        x: 344.0,
        y: 268.0,
        width: 212.0,
        height: 156.0,
    };
    iface
        .widgets
        .push(make_card("ample_capo_card", page, card_rect));
    iface.widgets.push(make_label(
        "ample_capo_title",
        page,
        Rect {
            x: card_rect.x + 12.0,
            y: card_rect.y + 8.0,
            width: card_rect.width - 24.0,
            height: 18.0,
        },
        format!("CAPO ({capo:+}) & ATTACK"),
        TEXT_MUTED,
    ));

    let presets = [0i8, 2, 4, 5, 7];
    let gap = 6.0;
    let inner_w = card_rect.width - 24.0;
    let btn_w = (inner_w - gap * ((presets.len() - 1) as f64)) / (presets.len() as f64);
    for (idx, fret) in presets.iter().enumerate() {
        let x = card_rect.x + 12.0 + (idx as f64) * (btn_w + gap);
        let mut btn = Widget::new(
            format!("ample_capo_{fret}"),
            page,
            Rect {
                x,
                y: card_rect.y + 34.0,
                width: btn_w,
                height: 36.0,
            },
            Kind::Button { momentary: false },
        );
        btn.text = if *fret == 0 {
            "Off".to_owned()
        } else {
            format!("+{fret}")
        };
        btn.initial_value = if capo == *fret { 1.0 } else { 0.0 };
        btn.binding = Binding::Rebuild {
            option: "capo".to_owned(),
            value: fret.to_string(),
        };
        btn.colors = Colors {
            on: Some(ACCENT_AMBER),
            off: Some(TEXT_MUTED),
            ..Colors::default()
        };
        iface.widgets.push(btn);
    }

    let mode_w = (inner_w - gap) * 0.5;
    for (idx, (label, val, active)) in [
        ("Full Attack", "full", !post_attack),
        ("Post-Attack", "post_attack", post_attack),
    ]
    .into_iter()
    .enumerate()
    {
        let mut btn = Widget::new(
            format!("ample_attack_mode_{idx}"),
            page,
            Rect {
                x: card_rect.x + 12.0 + (idx as f64) * (mode_w + gap),
                y: card_rect.y + 86.0,
                width: mode_w,
                height: 44.0,
            },
            Kind::Button { momentary: false },
        );
        btn.text = label.to_owned();
        btn.initial_value = if active { 1.0 } else { 0.0 };
        btn.binding = Binding::Rebuild {
            option: "sample_start_mode".to_owned(),
            value: val.to_owned(),
        };
        btn.colors = Colors {
            on: Some(ACCENT_BLUE),
            off: Some(TEXT_MUTED),
            ..Colors::default()
        };
        iface.widgets.push(btn);
    }
}

fn build_fx_rack_card(iface: &mut Interface, page: PageRef, inst: &ir::Instrument) {
    let card_rect = Rect {
        x: 568.0,
        y: 268.0,
        width: 316.0,
        height: 156.0,
    };
    iface
        .widgets
        .push(make_card("ample_fx_card", page, card_rect));
    iface.widgets.push(make_label(
        "ample_fx_title",
        page,
        Rect {
            x: card_rect.x + 12.0,
            y: card_rect.y + 8.0,
            width: card_rect.width - 24.0,
            height: 18.0,
        },
        "AMP / CAB / FX RACK",
        TEXT_MUTED,
    ));

    let mut fx_slots: Vec<(u8, String, ir::EffectParam, Range, String, f64)> = Vec::new();
    for (slot_idx, slot) in inst.inserts.iter().enumerate() {
        let Some(fx) = slot else { continue };
        let Ok(insert) = u8::try_from(slot_idx) else {
            continue;
        };
        match &fx.kind {
            ir::EffectKind::Overdrive(od) => fx_slots.push((
                insert,
                "OD Drive".to_owned(),
                ir::EffectParam::OverdriveDrive,
                Range {
                    min: 0.0,
                    max: 10.0,
                    default: f64::from(od.drive).clamp(0.0, 10.0),
                    step: Some(0.1),
                },
                "Generic".to_owned(),
                f64::from(od.drive).clamp(0.0, 10.0),
            )),
            ir::EffectKind::AmpStack(_) => fx_slots.push((
                insert,
                "Amp Out".to_owned(),
                ir::EffectParam::Output,
                Range {
                    min: 0.0,
                    max: 2.0,
                    default: f64::from(fx.output).clamp(0.0, 2.0),
                    step: Some(0.01),
                },
                "LinearGain".to_owned(),
                f64::from(fx.output).clamp(0.0, 2.0),
            )),
            ir::EffectKind::Cabinet(_) => fx_slots.push((
                insert,
                "Cab Out".to_owned(),
                ir::EffectParam::Output,
                Range {
                    min: 0.0,
                    max: 2.0,
                    default: f64::from(fx.output).clamp(0.0, 2.0),
                    step: Some(0.01),
                },
                "LinearGain".to_owned(),
                f64::from(fx.output).clamp(0.0, 2.0),
            )),
            ir::EffectKind::Compressor(c) => fx_slots.push((
                insert,
                "Comp Thr".to_owned(),
                ir::EffectParam::CompressorThreshold,
                Range {
                    min: -40.0,
                    max: 0.0,
                    default: f64::from(c.threshold_db).clamp(-40.0, 0.0),
                    step: Some(0.5),
                },
                "Decibels".to_owned(),
                f64::from(c.threshold_db).clamp(-40.0, 0.0),
            )),
            ir::EffectKind::Delay(d) => {
                let delay_ms = match d.time {
                    ir::DelayTime::Ms(ms) => f64::from(ms),
                    ir::DelayTime::Beats(b) => f64::from(b) * 500.0,
                }
                .clamp(10.0, 1500.0);
                fx_slots.push((
                    insert,
                    "Delay".to_owned(),
                    ir::EffectParam::DelayMs,
                    Range {
                        min: 10.0,
                        max: 1500.0,
                        default: delay_ms,
                        step: Some(1.0),
                    },
                    "MilliSeconds".to_owned(),
                    delay_ms,
                ));
            }
            ir::EffectKind::Reverb(r) => {
                let secs = f64::from(r.seconds).clamp(0.2, 8.0);
                fx_slots.push((
                    insert,
                    "Reverb".to_owned(),
                    ir::EffectParam::ReverbSeconds,
                    Range {
                        min: 0.2,
                        max: 8.0,
                        default: secs,
                        step: Some(0.05),
                    },
                    "Seconds".to_owned(),
                    secs,
                ));
            }
            _ => fx_slots.push((
                insert,
                format!("FX {}", insert + 1),
                ir::EffectParam::Output,
                Range {
                    min: 0.0,
                    max: 2.0,
                    default: f64::from(fx.output).clamp(0.0, 2.0),
                    step: Some(0.01),
                },
                "LinearGain".to_owned(),
                f64::from(fx.output).clamp(0.0, 2.0),
            )),
        }
    }

    if fx_slots.is_empty() {
        iface.widgets.push(make_label(
            "ample_fx_empty",
            page,
            Rect {
                x: card_rect.x + 12.0,
                y: card_rect.y + 60.0,
                width: card_rect.width - 24.0,
                height: 36.0,
            },
            "Clean / Dry Signal\nLoad an .acpf or .aspreset for Amp & FX",
            TEXT_MUTED,
        ));
        return;
    }

    let count = fx_slots.len().min(4);
    let inner_w = card_rect.width - 24.0;
    let gap = 8.0;
    let slot_w = (inner_w - gap * ((count - 1) as f64)) / (count as f64);

    for (idx, (insert, label, param, range, unit, init)) in
        fx_slots.into_iter().take(count).enumerate()
    {
        let x = card_rect.x + 12.0 + (idx as f64) * (slot_w + gap);
        let mut knob = Widget::new(
            format!("ample_fx_slot_{idx}"),
            page,
            Rect {
                x,
                y: card_rect.y + 34.0,
                width: slot_w,
                height: 108.0,
            },
            Kind::Knob {
                range,
                display: Display {
                    ratio: 1.0,
                    unit,
                    format: ValueFormat::CompactTrimmed,
                },
            },
        );
        knob.text = label;
        knob.initial_value = init;
        knob.binding = Binding::Param(ParamBinding::with_map(
            ir::Scope::Instrument,
            ir::ParamAddr::EffectParam { insert, param },
            ParamMap::Direct,
        ));
        knob.colors = Colors {
            on: Some(ACCENT_GREEN),
            ..Colors::default()
        };
        iface.widgets.push(knob);
    }
}

fn populate_keybed(iface: &mut Interface, inst: &ir::Instrument, keyswitches: &[(u8, String)]) {
    let mut pitched = BTreeSet::<u8>::new();
    let mut unpitched = BTreeSet::<u8>::new();

    for g in &inst.groups {
        let target = if g.keytrack == 0.0 {
            &mut unpitched
        } else {
            &mut pitched
        };
        for z in &g.zones {
            for k in *z.keys.start()..=*z.keys.end() {
                target.insert(k);
            }
        }
    }

    let ks_set: BTreeSet<u8> = keyswitches.iter().map(|(k, _)| *k).collect();

    for k in pitched {
        if !ks_set.contains(&k) {
            iface.keybed.push((k, ACCENT_BLUE));
        }
    }
    for k in unpitched {
        if !ks_set.contains(&k) && !iface.keybed.iter().any(|(n, _)| *n == k) {
            iface.keybed.push((k, ACCENT_GREEN));
        }
    }
    for (k, label) in keyswitches {
        iface.keybed.push((*k, ACCENT_AMBER));
        iface.key_names.push((*k, label.clone()));
    }
    iface.keybed.sort_by_key(|(k, _)| *k);
    iface.key_names.sort_by_key(|(k, _)| *k);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_ample_instrument() -> ir::Instrument {
        let mut inst = ir::Instrument {
            name: "Ample Guitar M".to_owned(),
            default_keyswitch: Some(24),
            buses: vec![
                ir::Bus::new("Condenser Mic (AGMCm)"),
                ir::Bus::new("Stereo Mic (AGMSm)"),
            ],
            voice_groups: vec![
                ir::VoiceGroup {
                    voices: 1,
                    steal: ir::Steal::Oldest,
                    prefer_released: true,
                    fade_ms: 5.0,
                    exclusive: None,
                    per_note: false,
                    legato: false,
                    returns: false,
                    per_key: None,
                    quieter_only: false,
                    release: false,
                };
                2 * 6 + 1
            ],
            inserts: vec![
                Some(ir::Effect {
                    kind: ir::EffectKind::AmpStack(ir::AmpStack {
                        voicing: ir::AmpVoicing::CleanCombo,
                        preamp_gain: 0.4,
                        alt_preamp_gain: 0.4,
                        drive: 0.4,
                        master: 0.8,
                        bass_db: 0.0,
                        mid_db: 0.0,
                        mid_hz: 750.0,
                        treble_db: 0.0,
                        presence_db: 0.0,
                        resonance_db: 0.0,
                        tone_cut_hz: 10_000.0,
                        tremolo_hz: 0.0,
                        tremolo_depth: 0.0,
                        geq_gain_db: 0.0,
                        high_gain: false,
                        bright: false,
                        low_boost: false,
                        high_boost: false,
                        geq_enabled: false,
                        mono: false,
                        geq_db: [0.0; 9],
                    }),
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                }),
                Some(ir::Effect {
                    kind: ir::EffectKind::Reverb(ir::Reverb {
                        seconds: 1.8,
                        size: 0.7,
                        network: None,
                        damping: 0.4,
                        diffusion: 0.7,
                        predelay_ms: 12.0,
                        high_cut_hz: 8000.0,
                        low_shelf_db: 0.0,
                        stereo: 1.0,
                        modulation_ms: 0.0,
                        modulation_hz: 0.5,
                    }),
                    bypass: false,
                    output: 0.5,
                    dry: 0.5,
                }),
            ],
            ..ir::Instrument::DEFAULT
        };

        let test_zone = |keys: std::ops::RangeInclusive<u8>, root: u8| ir::Zone {
            id: 0,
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
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        };

        inst.groups.push(ir::Group {
            name: "AGMCm:Sus1".to_owned(),
            keytrack: 1.0,
            bus: 0,
            start: vec![(ir::Join::And, ir::StartRule::Keyswitch { range: 24..=24 })],
            zones: vec![test_zone(40..=64, 60)],
            ..ir::Group::DEFAULT
        });
        inst.groups.push(ir::Group {
            name: "AGMCm:PM1".to_owned(),
            keytrack: 1.0,
            bus: 0,
            start: vec![(ir::Join::And, ir::StartRule::Keyswitch { range: 26..=26 })],
            zones: vec![test_zone(40..=64, 60)],
            ..ir::Group::DEFAULT
        });
        inst.groups.push(ir::Group {
            name: "AGMCm:HitTopOpen".to_owned(),
            keytrack: 0.0,
            bus: 0,
            zones: vec![test_zone(84..=85, 84)],
            ..ir::Group::DEFAULT
        });
        inst
    }

    fn rects_overlap(a: Rect, b: Rect) -> bool {
        a.x < b.x + b.width && a.x + a.width > b.x && a.y < b.y + b.height && a.y + a.height > b.y
    }

    #[test]
    fn ample_interface_validates_has_non_overlapping_controls_and_matches_ir() {
        let inst = synthetic_ample_instrument();
        let mut overrides = BTreeMap::new();
        overrides.insert("capo".to_owned(), "2".to_owned());

        let ui_iface = interface(&inst, &overrides);
        ui_iface
            .validate()
            .expect("Ample UI interface must validate");

        // Interactive widgets must never overlap each other and must stay within page bounds.
        let interactive: Vec<&Widget> = ui_iface
            .widgets
            .iter()
            .filter(|w| !matches!(w.kind, Kind::Panel | Kind::Label | Kind::Canvas(_)))
            .collect();
        for w in &interactive {
            assert!(
                w.rect.x >= 0.0
                    && w.rect.y >= 0.0
                    && w.rect.x + w.rect.width <= PAGE_W
                    && w.rect.y + w.rect.height <= PAGE_H,
                "widget {} out of page bounds: {:?}",
                w.name,
                w.rect
            );
        }
        for (i, a) in interactive.iter().enumerate() {
            for b in interactive.iter().skip(i + 1) {
                assert!(
                    !rects_overlap(a.rect, b.rect),
                    "interactive widgets overlap: {} ({:?}) vs {} ({:?})",
                    a.name,
                    a.rect,
                    b.name,
                    b.rect
                );
            }
        }

        // Keyswitch buttons match distinct keyswitches in IR.
        let ks_buttons: Vec<u8> = ui_iface
            .widgets
            .iter()
            .filter_map(|w| match w.binding {
                Binding::Note { key, .. } => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(ks_buttons, vec![24, 26]);

        // Mic perspective knobs match inst.buses count.
        let bus_knobs: Vec<u16> = ui_iface
            .widgets
            .iter()
            .filter_map(|w| match w.binding {
                Binding::Param(p) => match p.scope {
                    ir::Scope::Bus(i) => Some(i),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(bus_knobs, vec![0, 1]);

        // FX knobs match active inserts count.
        let fx_knobs: Vec<u8> = ui_iface
            .widgets
            .iter()
            .filter_map(|w| match w.binding {
                Binding::Param(p) => match p.addr {
                    ir::ParamAddr::EffectParam { insert, .. } => Some(insert),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(fx_knobs, vec![0, 1]);

        // Semantic keybed covers keyswitches (amber), pitched range (blue), and FX (green).
        assert!(ui_iface.keybed.contains(&(24, ACCENT_AMBER)));
        assert!(ui_iface.keybed.contains(&(26, ACCENT_AMBER)));
        assert!(ui_iface.keybed.contains(&(40, ACCENT_BLUE)));
        assert!(ui_iface.keybed.contains(&(64, ACCENT_BLUE)));
        assert!(ui_iface.keybed.contains(&(84, ACCENT_GREEN)));
        assert!(ui_iface.key_names.contains(&(24, "Sustain".to_owned())));
        assert!(ui_iface.key_names.contains(&(26, "Palm Mute".to_owned())));
    }

    #[test]
    fn fretboard_canvas_contains_frets_strings_inlays_and_capo() {
        let inst = synthetic_ample_instrument();
        let mut overrides = BTreeMap::new();
        overrides.insert("capo".to_owned(), "5".to_owned());
        let ui_iface = interface(&inst, &overrides);

        let fb = ui_iface
            .widgets
            .iter()
            .find(|w| w.name == "ample_fretboard")
            .expect("missing fretboard canvas");
        let Kind::Canvas(paints) = &fb.kind else {
            panic!("ample_fretboard must be Kind::Canvas");
        };
        // 1 body + 1 nut + 22 frets + 10 inlays (9 frets, 12th double) + 1 capo + 6 strings = 41
        assert_eq!(paints.len(), 41);
    }
}
