//! Native Ample Sound instrument interface builder (`ir::Instrument` -> `ui::Interface`).
//!
//! Renders an integrated KONTRA achromatic-graphite studio panel for Ample Sound
//! guitar and bass libraries (`.a*state`, `*_DBConfig.cf`, `.acpf`, `.aspreset`, `.ascf`):
//! - Flush graphite header bar with instrument title, live tuning readout, properly
//!   proportioned `Master`/`Pan` machined knobs, and recessed stereo output meters.
//! - Interactive 22-fret guitar/bass fretboard supporting 4–9 strings (including 9-string
//!   AMH), real per-string tuning labels at the nut reflecting custom `Str 1..9 Tuner`,
//!   clickable Capo bar (`0..=12`), real fret numbers (`3, 5, 7, 9, 12, 15, 17, 19, 21`),
//!   and clickable per-(string, fret) audition hit regions (`Binding::Note`).
//! - Radio-exclusive keyswitch articulation bar (`Kind::Button { momentary: false }` +
//!   `Binding::Note`, mutually exclusive selection handled by `kontra_ui::input::apply`).
//! - Playing-mode (`Finger / Pick / Strum`), pickup/mic mixer, guitar mechanics
//!   (Fret Position, Attack, Release/Fret/Resonance/Width), and always-useful
//!   Tone / Amp / EQ / Delay / Reverb strip.

use std::collections::{BTreeMap, BTreeSet};

use kontra_ui_model::{
    self as ui, Align, Binding, Colors, Display, Font, Interface, Kind, Orientation, Page, PageRef,
    Paint, ParamBinding, ParamMap, PictureSizing, Range, Rect, Rgba, Seg, Size, Source, StockSkin,
    StyleRef, TextStyle, ValueFormat, VelocityFrom, Widget, ir,
};

const PAGE_W: f64 = 920.0;
const PAD: f64 = 16.0;
const INNER_W: f64 = PAGE_W - PAD * 2.0; // 888.0

// Ample Sound Original Guitar Panel warm hardware palette (rosewood, bronze, ivory, gold)
const STAGE: Rgba = Rgba::rgb(0x16_120F);
const WELL: Rgba = Rgba::rgb(0x1D_1713);
const SIDEBAR: Rgba = Rgba::rgb(0x23_1C17);
const PANEL: Rgba = Rgba::rgb(0x2B_231C);
const SHELL: Rgba = Rgba::rgb(0x36_2C23);
const CONTROL: Rgba = Rgba::rgb(0x46_392D);
const SEAM: Rgba = Rgba::rgb(0x56_4637);
const FRAME: Rgba = Rgba::rgb(0x76_614D);

const INK_PRIMARY: Rgba = Rgba::rgb(0xF3_EAD9);
const INK_SECONDARY: Rgba = Rgba::rgb(0xC2_B29B);
const INK_MUTED: Rgba = Rgba::rgb(0x8E_7E6B);

// Authentic Ample Sound warm hardware accents (gold/amber LEDs, emerald/teal meters)
const ACCENT_AMBER: Rgba = Rgba::rgb(0xE4_A34A);
const ACCENT_TEAL: Rgba = Rgba::rgb(0x55_B4A2);
const ACCENT_FX_GREEN: Rgba = Rgba::rgb(0x62_B882);

// Authentic Rosewood Guitar Fretboard & hardware vector tones
const WOOD_ROSEWOOD: Rgba = Rgba::rgb(0x2B_1C14);
const WOOD_GRAIN_LIGHT: Rgba = Rgba::rgb(0x37_251A);
const WOOD_GRAIN_DARK: Rgba = Rgba::rgb(0x20_140E);
const WOOD_BINDING: Rgba = Rgba::rgb(0xB8_A282);
const NUT_IVORY: Rgba = Rgba::rgb(0xEC_E3CE);
const FRET_NICKEL: Rgba = Rgba::rgb(0xA6_9F94);
const FRET_TWELVE: Rgba = Rgba::rgb(0xC9_C1B4);
const INLAY_PEARL: Rgba = Rgba::rgb(0xDC_D5C5);
const INLAY_SHEEN: Rgba = Rgba::rgb(0xF6_F1E6);
const STRING_STEEL: Rgba = Rgba::rgb(0xD8_D5CE);
const STRING_BRONZE: Rgba = Rgba::rgb(0xC8_9B62);
const CAPO_DIM_OVERLAY: Rgba = Rgba {
    r: 0x0E,
    g: 0x0A,
    b: 0x07,
    a: 0x7A,
};
const HIT_TRANSPARENT: Rgba = Rgba {
    r: 0,
    g: 0,
    b: 0,
    a: 0,
};
const HIT_PRESS_GLOW: Rgba = Rgba {
    r: 0xE4,
    g: 0xA3,
    b: 0x4A,
    a: 0x78,
};

const FRET_COUNT: usize = 22;
const NUT_X: f64 = 54.0;
const RIGHT_MARGIN: f64 = 12.0;

const HEADER_H: f64 = 80.0;
const CAPO_BAR_H: f64 = 24.0;
const FRET_NUM_H: f64 = 16.0;

/// Style handles registered once per face on `iface.styles`.
#[derive(Clone, Copy)]
struct FaceStyles {
    title: StyleRef,
    subtitle: StyleRef,
    section: StyleRef,
    nut_note: StyleRef,
    fret_num: StyleRef,
    capo_btn: StyleRef,
    ks_btn: StyleRef,
    chip: StyleRef,
    chip_dim: StyleRef,
    micro: StyleRef,
    menu: StyleRef,
}

fn register_styles(iface: &mut Interface) -> FaceStyles {
    let mut push = |size: f32, weight: Option<f32>, color: Rgba, align: Align| -> StyleRef {
        let idx = iface.styles.len();
        iface.styles.push(TextStyle {
            font: Font::Default,
            size: Some(size),
            weight,
            inset: None,
            color,
            align,
        });
        StyleRef(idx)
    };
    FaceStyles {
        title: push(15.0, Some(600.0), INK_PRIMARY, Align::Left),
        subtitle: push(11.0, None, INK_SECONDARY, Align::Left),
        section: push(10.5, Some(600.0), INK_SECONDARY, Align::Left),
        nut_note: push(10.0, Some(600.0), INK_PRIMARY, Align::Center),
        fret_num: push(9.5, None, INK_MUTED, Align::Center),
        capo_btn: push(10.0, Some(600.0), INK_SECONDARY, Align::Center),
        ks_btn: push(10.5, Some(600.0), INK_PRIMARY, Align::Center),
        chip: push(10.0, Some(600.0), INK_PRIMARY, Align::Center),
        chip_dim: push(10.0, Some(600.0), INK_MUTED, Align::Center),
        micro: push(9.5, None, INK_SECONDARY, Align::Left),
        menu: push(10.5, None, INK_PRIMARY, Align::Left),
    }
}

/// Builds a validated [`ui::Interface`] for an Ample Sound [`ir::Instrument`].
#[must_use]
pub fn interface(inst: &ir::Instrument, overrides: &BTreeMap<String, String>) -> Interface {
    let page = PageRef(0);
    let capo = overrides
        .get("capo")
        .and_then(|s| s.parse::<i8>().ok())
        .unwrap_or(0)
        .clamp(-12, 24);
    let fret_pos = overrides
        .get("fret_pos")
        .and_then(|s| s.parse::<u8>().ok())
        .unwrap_or(0)
        .clamp(0, 15);
    let post_attack = overrides
        .get("sample_start_mode")
        .is_some_and(|v| v.eq_ignore_ascii_case("post_attack") || v == "1");

    let string_count = infer_string_count(inst);
    let open_pitches = infer_open_string_pitches(inst, string_count, capo, overrides);
    let keyswitches = collect_keyswitches(inst);

    let fb_h = fretboard_height(string_count);
    let fb_top = HEADER_H + 10.0;
    let fb_canvas_y = fb_top + CAPO_BAR_H + 2.0;
    let fret_num_y = fb_canvas_y + fb_h + 2.0;
    let deck_y = fret_num_y + FRET_NUM_H + 10.0;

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
                height: 540.0,
            },
            height_rows: None,
            background: ui::Background {
                color: Some(STAGE),
                ..ui::Background::default()
            },
        }],
        ..Interface::default()
    };

    let styles = register_styles(&mut ui_iface);

    build_header(
        &mut ui_iface,
        page,
        inst,
        string_count,
        &open_pitches,
        capo,
        fret_pos,
        styles,
    );
    build_capo_bar(&mut ui_iface, page, fb_top, capo, styles);
    build_fretboard(
        &mut ui_iface,
        page,
        fb_canvas_y,
        fb_h,
        string_count,
        capo,
        &open_pitches,
        &[],
        styles,
    );
    build_fret_numbers(&mut ui_iface, page, fret_num_y, styles);

    let has_stereo_slot = inst.inserts.iter().enumerate().find_map(|(i, slot)| {
        matches!(
            slot.as_ref().map(|e| &e.kind),
            Some(ir::EffectKind::Stereo { .. })
        )
        .then_some(i)
    });

    let fx_plan = collect_tone_fx_plan(inst, has_stereo_slot);
    let deck_h = 204.0;

    // 4 Ample Sound Hardware Tabs (`Main` visible by default; `Amp`, `FX`, `Mechanics`
    // toggled live via `hidden` in `Presentation::Original`, while `Presentation::Kontra`
    // reads the same semantic widgets into its clean KONTRA 3-column graphite deck).
    build_main_tab_panel(
        &mut ui_iface,
        page,
        inst,
        overrides,
        has_stereo_slot,
        deck_y,
        deck_h,
        styles,
    );
    build_amp_tab_panel(&mut ui_iface, page, &fx_plan, deck_y, deck_h, styles);
    build_tone_fx_panel(&mut ui_iface, page, &fx_plan, deck_y, deck_h, styles);
    build_mechanics_panel(
        &mut ui_iface,
        page,
        inst,
        overrides,
        capo,
        fret_pos,
        post_attack,
        deck_y,
        deck_h,
        styles,
    );

    // Bottom full-width Ample Articulation Keyswitch Bar (always visible across all tabs).
    let ks_y = deck_y + deck_h + 10.0;
    let ks_h = build_keyswitch_bar(
        &mut ui_iface,
        page,
        ks_y,
        &keyswitches,
        inst.default_keyswitch,
        styles,
    );

    let total_h = ks_y + ks_h + PAD;
    if let Some(p) = ui_iface.pages.get_mut(0) {
        p.size.height = total_h;
    }
    populate_keybed(&mut ui_iface, inst, &keyswitches);

    ui_iface
}

/// Convenience wrapper with empty translator overrides.
#[must_use]
pub fn interface_default(inst: &ir::Instrument) -> Interface {
    interface(inst, &BTreeMap::new())
}

fn fretboard_height(string_count: usize) -> f64 {
    if string_count > 6 { 176.0 } else { 138.0 }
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

/// Standard open-string MIDI pitches (high string 1 at index 0 -> low string N).
fn open_string_pitches(string_count: usize) -> &'static [u8] {
    match string_count {
        4 => &[43, 38, 33, 28],                     // 4-string bass: G2 D2 A1 E1
        5 => &[43, 38, 33, 28, 23],                 // 5-string bass: G2 D2 A1 E1 B0
        7 => &[64, 59, 55, 50, 45, 40, 35],         // 7-string guitar
        8 => &[64, 59, 55, 50, 45, 40, 35, 30],     // 8-string guitar
        9 => &[64, 59, 55, 50, 45, 40, 35, 30, 25], // 9-string guitar (AMH)
        _ => &[64, 59, 55, 50, 45, 40],             // 6-string guitar: E4 B3 G3 D3 A2 E2
    }
}

/// Infers real per-string open MIDI pitches from translated IR zones (capturing
/// custom preset `Str 1..9 Tuner` detunes automatically) and any live overrides.
fn infer_open_string_pitches(
    inst: &ir::Instrument,
    string_count: usize,
    capo: i8,
    overrides: &BTreeMap<String, String>,
) -> Vec<u8> {
    let count = string_count.clamp(4, 9);
    let std_tuning = open_string_pitches(count);
    let mut from_ir: Vec<Option<u8>> = vec![None; count];

    for g in &inst.groups {
        if g.keytrack == 0.0 || g.muted {
            continue;
        }
        let base = g.name.split(':').nth(1).unwrap_or(&g.name);
        let base = base.split('#').next().unwrap_or(base);
        let Some(rest) = base.strip_prefix("Sus") else {
            continue;
        };
        let Ok(str_num) = rest.parse::<usize>() else {
            continue;
        };
        if !(1..=count).contains(&str_num) {
            continue;
        }
        let s_idx = str_num - 1;
        for z in &g.zones {
            let key = *z.keys.start();
            // Compute the unshifted open string pitch from `(key - (root - open))` when
            // zone keys span a full string, or directly take the minimum key on that string.
            let inferred_open = if z.root > 0 {
                // In `translate.rs`, `key - root == tuner`, so `std + capo + (key - root)`
                // recovers exact per-string tuning even when string ownership trims higher frets!
                let delta = i16::from(key) - i16::from(z.root);
                let std_open = i16::from(std_tuning.get(s_idx).copied().unwrap_or(40));
                if delta.abs() <= 12 {
                    (std_open + i16::from(capo) + delta).clamp(0, 127) as u8
                } else {
                    key
                }
            } else {
                key
            };
            if let Some(slot) = from_ir.get_mut(s_idx) {
                *slot = Some(slot.map_or(inferred_open, |cur| cur.min(inferred_open)));
            }
        }
    }

    (0..count)
        .map(|s_idx| {
            let s_num = s_idx + 1;
            let override_tuner = overrides
                .get(&format!("str_{s_num}_tuner"))
                .or_else(|| overrides.get(&format!("Str {s_num} Tuner")))
                .and_then(|v| v.trim().parse::<i8>().ok())
                .map(|v| v.clamp(-12, 12));
            if let Some(tuner) = override_tuner {
                let std_open = i16::from(std_tuning.get(s_idx).copied().unwrap_or(40));
                return (std_open + i16::from(capo) + i16::from(tuner)).clamp(0, 127) as u8;
            }
            if let Some(open) = from_ir.get(s_idx).copied().flatten() {
                return open;
            }
            let std_open = i16::from(std_tuning.get(s_idx).copied().unwrap_or(40));
            (std_open + i16::from(capo)).clamp(0, 127) as u8
        })
        .collect()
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
        "Sus" | "FA" | "Res" | "Rel" => "Sustain".to_owned(),
        "NH" => "Harmonic".to_owned(),
        "PM" => "Palm Mute".to_owned(),
        "SI" => "Slide In".to_owned(),
        "SO" => "Slide Out".to_owned(),
        "SD" => "Slide Down".to_owned(),
        "SU" => "Slide Up".to_owned(),
        "HO" => "Hammer-On".to_owned(),
        "PO" => "Pull-Off".to_owned(),
        "HOM" | "POM" => "Legato Mute".to_owned(),
        "SG" => "Slide".to_owned(),
        "Tap" => "Tap".to_owned(),
        "PH" => "Pinch Harm".to_owned(),
        "Pop" => "Pop".to_owned(),
        other if !other.is_empty() => other.to_owned(),
        _ => "Articulation".to_owned(),
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn make_plane(name: &str, page: PageRef, rect: Rect, bg: Rgba, outline: Option<Rgba>) -> Widget {
    let w = rect.width.max(1.0);
    let h = rect.height.max(1.0);
    let inset = if outline.is_some() { 0.5 } else { 0.0 };
    let path = vec![
        Seg::Move([inset, inset]),
        Seg::Line([w - inset, inset]),
        Seg::Line([w - inset, h - inset]),
        Seg::Line([inset, h - inset]),
        Seg::Close,
    ];
    let mut w_out = Widget::new(
        name,
        page,
        rect,
        Kind::Canvas(vec![Paint {
            path,
            fill: Some(bg),
            stroke: outline.map(|c| (c, 1.0)),
        }]),
    );
    w_out.colors = Colors {
        background: Some(bg),
        outline,
        ..Colors::default()
    };
    w_out.intercepts_mouse = false;
    w_out
}

fn make_seam(name: &str, page: PageRef, x: f64, y: f64, width: f64, height: f64) -> Widget {
    make_plane(
        name,
        page,
        Rect {
            x,
            y,
            width,
            height,
        },
        SEAM,
        None,
    )
}

fn make_label(
    name: &str,
    page: PageRef,
    rect: Rect,
    text: impl Into<String>,
    color: Rgba,
    style: StyleRef,
) -> Widget {
    let mut w = Widget::new(name, page, rect, Kind::Label);
    w.text = text.into();
    w.style = Some(style);
    w.colors = Colors {
        on: Some(color),
        ..Colors::default()
    };
    w.intercepts_mouse = false;
    w
}

#[allow(clippy::too_many_arguments)]
fn build_header(
    iface: &mut Interface,
    page: PageRef,
    inst: &ir::Instrument,
    string_count: usize,
    open_pitches: &[u8],
    capo: i8,
    fret_pos: u8,
    styles: FaceStyles,
) {
    // Flush Panel header bar with 1 px bottom seam.
    iface.widgets.push(make_plane(
        "ample_header_bg",
        page,
        Rect {
            x: 0.0,
            y: 0.0,
            width: PAGE_W,
            height: HEADER_H,
        },
        PANEL,
        None,
    ));
    iface.widgets.push(make_seam(
        "ample_header_seam",
        page,
        0.0,
        HEADER_H - 1.0,
        PAGE_W,
        1.0,
    ));

    let title = if inst.name.is_empty() {
        "Ample Sound".to_owned()
    } else {
        inst.name.clone()
    };
    // Top gold accent strip + brushed bronze header bezel.
    iface.widgets.push(make_plane(
        "ample_header_gold_trim",
        page,
        Rect {
            x: 0.0,
            y: 0.0,
            width: PAGE_W,
            height: 2.0,
        },
        ACCENT_AMBER,
        None,
    ));
    iface.widgets.push(make_label(
        "ample_title",
        page,
        Rect {
            x: PAD,
            y: 10.0,
            width: 320.0,
            height: 22.0,
        },
        title,
        INK_PRIMARY,
        styles.title,
    ));

    let active_buses: Vec<&str> = inst
        .buses
        .iter()
        .filter(|b| !b.muted)
        .map(|b| b.name.split(" (").next().unwrap_or(&b.name))
        .collect();
    let mix_desc = if active_buses.is_empty() {
        "Direct".to_owned()
    } else {
        active_buses.join(" + ")
    };
    let capo_desc = if capo == 0 {
        "Capo Off".to_owned()
    } else {
        format!("Capo {capo:+}")
    };
    let pos_desc = if fret_pos == 0 {
        "Pos Open".to_owned()
    } else {
        format!("Pos Fret {fret_pos}")
    };
    let subtitle = format!("{string_count}-String · {mix_desc} · {capo_desc} · {pos_desc}");
    iface.widgets.push(make_label(
        "ample_subtitle",
        page,
        Rect {
            x: PAD,
            y: 34.0,
            width: 324.0,
            height: 16.0,
        },
        subtitle,
        INK_SECONDARY,
        styles.subtitle,
    ));

    // Tuning readout (low-to-high string order as musicians read guitar tunings).
    let tuning_notes: Vec<String> = open_pitches
        .iter()
        .rev()
        .map(|&n| moose_dsp::note::name(i32::from(n), 3))
        .collect();
    iface.widgets.push(make_label(
        "ample_tuning_line",
        page,
        Rect {
            x: PAD,
            y: 52.0,
            width: 324.0,
            height: 16.0,
        },
        format!("Tuning: {}", tuning_notes.join(" ")),
        INK_MUTED,
        styles.subtitle,
    ));

    // Authentic Ample Sound Top Mode Tabs (`Main` | `Amp` | `FX` | `Mechanics`).
    let tab_specs = [
        ("ample_tab_main", "Main", true),
        ("ample_tab_amp", "Amp", false),
        ("ample_tab_fx", "FX", false),
        ("ample_tab_mechanics", "Mechanics", false),
    ];
    let tab_x0 = 348.0;
    let tab_gap = 6.0;
    let tab_w = 78.0;
    for (idx, (tname, tlabel, active)) in tab_specs.into_iter().enumerate() {
        let mut btn = Widget::new(
            tname,
            page,
            Rect {
                x: tab_x0 + (idx as f64) * (tab_w + tab_gap),
                y: 24.0,
                width: tab_w,
                height: 32.0,
            },
            Kind::Button { momentary: false },
        );
        btn.text = tlabel.to_owned();
        btn.style = Some(styles.ks_btn);
        btn.initial_value = if active { 1.0 } else { 0.0 };
        btn.value = Some(ui::Value::Integer(i32::from(active)));
        btn.binding = Binding::None;
        btn.colors = Colors {
            background: Some(SHELL),
            on: Some(ACCENT_AMBER),
            off: Some(WELL),
            outline: Some(if active { ACCENT_AMBER } else { SEAM }),
            ..Colors::default()
        };
        iface.widgets.push(btn);
    }

    // Properly proportioned 74×66 Master & Pan machined knobs (title + dial + readout).
    let master_db = round1(f64::from(inst.output.volume_db).clamp(-24.0, 6.0));
    let mut vol = Widget::new(
        "ample_master_vol",
        page,
        Rect {
            x: 696.0,
            y: 5.0,
            width: 74.0,
            height: 66.0,
        },
        Kind::Knob {
            range: Range {
                min: -24.0,
                max: 6.0,
                default: master_db,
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
    vol.initial_value = master_db;
    vol.binding = Binding::Param(ParamBinding::new(
        ir::Scope::Instrument,
        ir::ParamAddr::Volume,
    ));
    vol.colors = Colors {
        background: Some(WELL),
        outline: Some(SEAM),
        on: Some(ACCENT_AMBER),
        ..Colors::default()
    };
    iface.widgets.push(vol);

    let mut pan = Widget::new(
        "ample_master_pan",
        page,
        Rect {
            x: 778.0,
            y: 5.0,
            width: 74.0,
            height: 66.0,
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
        background: Some(WELL),
        outline: Some(SEAM),
        on: Some(ACCENT_TEAL),
        ..Colors::default()
    };
    iface.widgets.push(pan);

    // Recessed stereo output meters.
    for ch in 0..2u8 {
        let mut meter = Widget::new(
            format!("ample_meter_{ch}"),
            page,
            Rect {
                x: 868.0 + f64::from(ch) * 18.0,
                y: 10.0,
                width: 14.0,
                height: HEADER_H - 20.0,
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
        meter.colors = Colors {
            background: Some(WELL),
            outline: Some(SEAM),
            on: Some(ACCENT_TEAL),
            ..Colors::default()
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

fn circle_path(cx: f64, cy: f64, r: f64) -> Vec<Seg> {
    let k = r * 0.5523;
    vec![
        Seg::Move([cx + r, cy]),
        Seg::Cubic([cx + r, cy + k, cx + k, cy + r, cx, cy + r]),
        Seg::Cubic([cx - k, cy + r, cx - r, cy + k, cx - r, cy]),
        Seg::Cubic([cx - r, cy - k, cx - k, cy - r, cx, cy - r]),
        Seg::Cubic([cx + k, cy - r, cx + r, cy - k, cx + r, cy]),
        Seg::Close,
    ]
}

/// Maps a MIDI note onto `(string_index, fret)` for a guitar/bass fretboard,
/// preferring the lowest playable fret at or above `capo`.
fn note_to_string_fret_with_tuning(note: u8, tuning: &[u8], capo: i8) -> Option<(usize, usize)> {
    let min_fret = usize::try_from(capo.max(0)).unwrap_or(0).min(FRET_COUNT);
    let mut best: Option<(usize, usize)> = None;
    for (s_idx, &open) in tuning.iter().enumerate() {
        // `open` already includes capo/tuner when derived from IR; recover fret 0 pitch
        // relative to nut when capo > 0 so dots land on visual frets `>= capo`.
        let nut_pitch = i16::from(open) - i16::from(capo.max(0));
        let diff = i16::from(note) - nut_pitch;
        if diff < min_fret as i16 || diff > FRET_COUNT as i16 {
            continue;
        }
        let fret = diff as usize;
        if best.is_none_or(|(_, best_f)| fret < best_f) {
            best = Some((s_idx, fret));
        }
    }
    best
}

fn fretboard_paints_for_tuning(
    string_count: usize,
    capo: i8,
    tuning: &[u8],
    active_notes: &[u8],
) -> Vec<Paint> {
    let w = INNER_W;
    let h = fretboard_height(string_count);
    let span_w = w - NUT_X - RIGHT_MARGIN;

    let mut paints = Vec::new();

    // Authentic rosewood guitar fretboard body + warm cream neck binding + seam.
    paints.push(Paint {
        path: rect_path(0.0, 0.0, w, h),
        fill: Some(WOOD_ROSEWOOD),
        stroke: Some((SEAM, 1.0)),
    });

    // Subtle longitudinal rosewood woodgrain bands.
    for band in 0..7usize {
        let by = 5.0 + (band as f64) * ((h - 10.0) / 7.0);
        let bh = ((h - 10.0) / 14.0).max(2.0);
        let grain = if band % 2 == 0 {
            WOOD_GRAIN_LIGHT
        } else {
            WOOD_GRAIN_DARK
        };
        paints.push(Paint {
            path: rect_path(NUT_X + 1.0, by, w - NUT_X - 2.0, bh),
            fill: Some(grain),
            stroke: None,
        });
    }

    // Top & bottom cream neck binding strips.
    paints.push(Paint {
        path: rect_path(NUT_X, 1.0, w - NUT_X - 1.0, 2.5),
        fill: Some(WOOD_BINDING),
        stroke: None,
    });
    paints.push(Paint {
        path: rect_path(NUT_X, h - 3.5, w - NUT_X - 1.0, 2.5),
        fill: Some(WOOD_BINDING),
        stroke: None,
    });

    // Left ebony headstock nut rail.
    paints.push(Paint {
        path: rect_path(1.0, 1.0, NUT_X - 4.0, h - 2.0),
        fill: Some(STAGE),
        stroke: None,
    });

    // Cream bone/ivory nut bar at fret 0.
    paints.push(Paint {
        path: rect_path(NUT_X - 3.5, 1.0, 5.0, h - 2.0),
        fill: Some(NUT_IVORY),
        stroke: Some((STAGE, 0.6)),
    });

    // 22 precision 12-TET brushed nickel-silver fret wires.
    for fret in 1..=FRET_COUNT {
        let fx = fret_x(fret, NUT_X, span_w);
        let (wire_col, wire_w) = if fret == 12 {
            (FRET_TWELVE, 2.0)
        } else {
            (FRET_NICKEL, 1.3)
        };
        paints.push(Paint {
            path: vec![Seg::Move([fx, 3.0]), Seg::Line([fx, h - 3.0])],
            fill: None,
            stroke: Some((wire_col, wire_w)),
        });
    }

    // Mother-of-pearl fretboard inlays (3, 5, 7, 9, 12 double, 15, 17, 19, 21).
    for fret in [3usize, 5, 7, 9, 12, 15, 17, 19, 21] {
        let x0 = fret_x(fret - 1, NUT_X, span_w);
        let x1 = fret_x(fret, NUT_X, span_w);
        let cx = 0.5 * (x0 + x1);
        let r = 4.2;
        if fret == 12 {
            for cy in [h * 0.28, h * 0.72] {
                paints.push(Paint {
                    path: circle_path(cx, cy, r),
                    fill: Some(INLAY_PEARL),
                    stroke: Some((WOOD_GRAIN_DARK, 0.6)),
                });
                paints.push(Paint {
                    path: circle_path(cx - 0.8, cy - 0.8, r * 0.42),
                    fill: Some(INLAY_SHEEN),
                    stroke: None,
                });
            }
        } else {
            paints.push(Paint {
                path: circle_path(cx, h * 0.5, r),
                fill: Some(INLAY_PEARL),
                stroke: Some((WOOD_GRAIN_DARK, 0.6)),
            });
            paints.push(Paint {
                path: circle_path(cx - 0.8, h * 0.5 - 0.8, r * 0.42),
                fill: Some(INLAY_SHEEN),
                stroke: None,
            });
        }
    }

    // Active brass/gold capo clamp + subtle dimmed behind-capo region.
    if capo > 0 {
        let fret = usize::try_from(capo).unwrap_or(0).min(FRET_COUNT);
        if fret >= 1 {
            let x0 = fret_x(fret - 1, NUT_X, span_w);
            let x1 = fret_x(fret, NUT_X, span_w);
            let cx = 0.5 * (x0 + x1);
            paints.push(Paint {
                path: rect_path(NUT_X + 1.5, 1.0, (cx - NUT_X - 5.0).max(0.0), h - 2.0),
                fill: Some(CAPO_DIM_OVERLAY),
                stroke: None,
            });
            paints.push(Paint {
                path: rect_path(cx - 4.0, 1.0, 8.0, h - 2.0),
                fill: Some(ACCENT_AMBER),
                stroke: Some((STAGE, 1.0)),
            });
        }
    }

    // Graduated bronze-wound bass & bright steel treble strings.
    let count = string_count.clamp(4, 9);
    let (top_pad, bot_pad) = (13.0, 13.0);
    let usable_h = h - top_pad - bot_pad;
    let string_y = |s: usize| {
        let frac = if count > 1 {
            (s as f64) / ((count - 1) as f64)
        } else {
            0.5
        };
        top_pad + frac * usable_h
    };
    for s in 0..count {
        let frac = if count > 1 {
            (s as f64) / ((count - 1) as f64)
        } else {
            0.5
        };
        let sy = string_y(s);
        let gauge = 0.95 + frac * 1.85;
        let str_col = if s >= 2 { STRING_BRONZE } else { STRING_STEEL };
        paints.push(Paint {
            path: vec![Seg::Move([NUT_X + 1.5, sy]), Seg::Line([w - 4.0, sy])],
            fill: None,
            stroke: Some((str_col, gauge)),
        });
    }

    // Live active MIDI note dots in luminous Ample gold with ivory highlight rim.
    let mut drawn = BTreeSet::new();
    for &note in active_notes {
        let Some((s_idx, fret)) = note_to_string_fret_with_tuning(note, tuning, capo) else {
            continue;
        };
        if !drawn.insert((s_idx, fret)) {
            continue;
        }
        let cx = if fret == 0 {
            NUT_X - 1.0
        } else {
            let x0 = fret_x(fret - 1, NUT_X, span_w);
            let x1 = fret_x(fret, NUT_X, span_w);
            0.5 * (x0 + x1)
        };
        let cy = string_y(s_idx);
        paints.push(Paint {
            path: circle_path(cx, cy, 7.2),
            fill: Some(ACCENT_AMBER),
            stroke: Some((NUT_IVORY, 1.5)),
        });
    }

    paints
}

/// Builds the full vector paint list for the Ample fretboard canvas, including
/// active note markers for `active_notes`.
#[must_use]
pub fn fretboard_paints(string_count: usize, capo: i8, active_notes: &[u8]) -> Vec<Paint> {
    let count = string_count.clamp(4, 9);
    let tuning: Vec<u8> = open_string_pitches(count)
        .iter()
        .map(|&p| (i16::from(p) + i16::from(capo)).clamp(0, 127) as u8)
        .collect();
    fretboard_paints_for_tuning(count, capo, &tuning, active_notes)
}

/// Updates an Ample face's `"ample_fretboard"` canvas widget with live active
/// MIDI notes, returning `Some(widget_index)` when the canvas changed.
pub fn update_fretboard(iface: &mut Interface, active_notes: &[u8]) -> Option<usize> {
    let idx = iface
        .widgets
        .iter()
        .position(|w| w.name == "ample_fretboard")?;
    let w = iface.widgets.get_mut(idx)?;
    let (string_count, capo, tuning) = match w.value.as_ref() {
        Some(ui::Value::Integers(meta)) => match meta.as_slice() {
            [strings, capo, rest @ ..] => {
                let count = (*strings).clamp(4, 9) as usize;
                let capo_i8 = (*capo).clamp(-12, 24) as i8;
                let tuning = if rest.len() >= count {
                    rest.iter()
                        .take(count)
                        .map(|&n| n.clamp(0, 127) as u8)
                        .collect()
                } else {
                    open_string_pitches(count)
                        .iter()
                        .map(|&p| (i16::from(p) + i16::from(capo_i8)).clamp(0, 127) as u8)
                        .collect()
                };
                (count, capo_i8, tuning)
            }
            _ => (6, 0, open_string_pitches(6).to_vec()),
        },
        _ => (6, 0, open_string_pitches(6).to_vec()),
    };
    let next = fretboard_paints_for_tuning(string_count, capo, &tuning, active_notes);
    if matches!(&w.kind, Kind::Canvas(prev) if *prev == next) {
        return None;
    }
    w.kind = Kind::Canvas(next);
    Some(idx)
}

/// Clickable Capo bar along the fretboard ruler (`0..=12` clickable frets + reference markers).
fn build_capo_bar(iface: &mut Interface, page: PageRef, y: f64, capo: i8, styles: FaceStyles) {
    let span_w = INNER_W - NUT_X - RIGHT_MARGIN;
    let clamped_capo = capo.clamp(0, 12);

    iface.widgets.push(make_plane(
        "ample_capo_bar_bg",
        page,
        Rect {
            x: PAD,
            y,
            width: INNER_W,
            height: CAPO_BAR_H,
        },
        SIDEBAR,
        Some(SEAM),
    ));

    // Left capo-off (`0`) button inside the nut header column.
    let mut off_btn = Widget::new(
        "ample_capo_bar_0",
        page,
        Rect {
            x: PAD + 2.0,
            y: y + 2.0,
            width: NUT_X - 6.0,
            height: CAPO_BAR_H - 4.0,
        },
        Kind::Button { momentary: true },
    );
    off_btn.text = "CAPO 0".to_owned();
    off_btn.style = Some(styles.capo_btn);
    off_btn.initial_value = if clamped_capo == 0 { 1.0 } else { 0.0 };
    off_btn.value = Some(ui::Value::Integer(i32::from(clamped_capo == 0)));
    off_btn.binding = Binding::Rebuild {
        option: "capo".to_owned(),
        value: "0".to_owned(),
    };
    off_btn.colors = Colors {
        background: Some(SIDEBAR),
        on: Some(CONTROL),
        off: Some(SIDEBAR),
        outline: Some(if clamped_capo == 0 { FRAME } else { SEAM }),
        ..Colors::default()
    };
    iface.widgets.push(off_btn);

    // Clickable capo fret buttons `1..=12` aligned strictly to logarithmic fret bays.
    for fret in 1..=12usize {
        let x0 = PAD + fret_x(fret - 1, NUT_X, span_w) + 1.0;
        let x1 = PAD + fret_x(fret, NUT_X, span_w) - 1.0;
        let w = (x1 - x0).max(12.0);
        let active = usize::try_from(clamped_capo).ok() == Some(fret);
        let mut btn = Widget::new(
            format!("ample_capo_bar_{fret}"),
            page,
            Rect {
                x: x0,
                y: y + 2.0,
                width: w,
                height: CAPO_BAR_H - 4.0,
            },
            Kind::Button { momentary: true },
        );
        btn.text = fret.to_string();
        btn.style = Some(styles.capo_btn);
        btn.initial_value = if active { 1.0 } else { 0.0 };
        btn.value = Some(ui::Value::Integer(i32::from(active)));
        btn.binding = Binding::Rebuild {
            option: "capo".to_owned(),
            value: fret.to_string(),
        };
        btn.colors = Colors {
            background: Some(if active { ACCENT_AMBER } else { SIDEBAR }),
            on: Some(ACCENT_AMBER),
            off: Some(SIDEBAR),
            outline: Some(if active { ACCENT_AMBER } else { SEAM }),
            ..Colors::default()
        };
        iface.widgets.push(btn);
    }

    // Quiet reference fret markers `15, 17, 19, 21` on the upper neck ruler.
    for fret in [15usize, 17, 19, 21] {
        let x0 = PAD + fret_x(fret - 1, NUT_X, span_w);
        let x1 = PAD + fret_x(fret, NUT_X, span_w);
        iface.widgets.push(make_label(
            &format!("ample_ruler_fret_{fret}"),
            page,
            Rect {
                x: x0,
                y: y + 3.0,
                width: (x1 - x0).max(16.0),
                height: CAPO_BAR_H - 6.0,
            },
            fret.to_string(),
            INK_MUTED,
            styles.fret_num,
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn build_fretboard(
    iface: &mut Interface,
    page: PageRef,
    y: f64,
    h: f64,
    string_count: usize,
    capo: i8,
    open_pitches: &[u8],
    active_notes: &[u8],
    styles: FaceStyles,
) {
    let count = string_count.clamp(4, 9);
    let span_w = INNER_W - NUT_X - RIGHT_MARGIN;
    let rect = Rect {
        x: PAD,
        y,
        width: INNER_W,
        height: h,
    };
    let paints = fretboard_paints_for_tuning(count, capo, open_pitches, active_notes);
    let mut meta = Vec::with_capacity(2 + count);
    meta.push(count as i32);
    meta.push(i32::from(capo));
    for &p in open_pitches.iter().take(count) {
        meta.push(i32::from(p));
    }
    let mut canvas = Widget::new("ample_fretboard", page, rect, Kind::Canvas(paints));
    canvas.value = Some(ui::Value::Integers(meta));
    canvas.intercepts_mouse = false;
    iface.widgets.push(canvas);

    // Per-string geometry matching `fretboard_paints_for_tuning`.
    let (top_pad, bot_pad) = (13.0, 13.0);
    let usable_h = h - top_pad - bot_pad;
    let row_step = if count > 1 {
        usable_h / ((count - 1) as f64)
    } else {
        usable_h
    };
    let string_y = |s: usize| {
        if count > 1 {
            y + top_pad + (s as f64) * row_step
        } else {
            y + h * 0.5
        }
    };

    // Real per-string tuning labels at the nut (reflecting custom `Str N Tuner`).
    let label_h = (row_step - 2.0).clamp(13.0, 18.0);
    for (s, &open_midi) in open_pitches.iter().take(count).enumerate() {
        let sy = string_y(s);
        let note_name = moose_dsp::note::name(i32::from(open_midi), 3);
        iface.widgets.push(make_label(
            &format!("ample_str_label_{}", s + 1),
            page,
            Rect {
                x: PAD + 2.0,
                y: sy - label_h * 0.5,
                width: NUT_X - 6.0,
                height: label_h,
            },
            note_name,
            INK_PRIMARY,
            styles.nut_note,
        ));
    }

    // Clickable per-(string, fret) audition hit regions (`Binding::Note`, momentary
    // so pressing a fret auditions via `Action::PartNote` without disturbing the
    // radio-exclusive keyswitch bar!).
    let hit_h = (row_step - 2.0).max(10.0);
    let nut_open_base = i16::from(capo.max(0));
    for (s, &open_midi) in open_pitches.iter().take(count).enumerate() {
        let sy = string_y(s);
        let cell_y = (sy - hit_h * 0.5).clamp(y + 1.0, y + h - hit_h - 1.0);
        let uncapo_open = i16::from(open_midi) - nut_open_base;

        // Open-string audition hit over the nut label column (`fret = 0`).
        let mut open_hit = Widget::new(
            format!("ample_fret_s{}_f0", s + 1),
            page,
            Rect {
                x: PAD + 2.0,
                y: cell_y,
                width: NUT_X - 6.0,
                height: hit_h,
            },
            Kind::Button { momentary: true },
        );
        open_hit.binding = Binding::Note {
            key: open_midi.min(127),
            velocity: VelocityFrom::Fixed(100),
        };
        open_hit.colors = Colors {
            background: Some(HIT_TRANSPARENT),
            off: Some(HIT_TRANSPARENT),
            outline: Some(HIT_TRANSPARENT),
            on: Some(HIT_PRESS_GLOW),
            ..Colors::default()
        };
        iface.widgets.push(open_hit);

        // Fretted audition cells (`1..=22`), strictly disjoint along X and Y.
        for fret in 1..=FRET_COUNT {
            let x0 = PAD + fret_x(fret - 1, NUT_X, span_w) + 1.0;
            let x1 = PAD + fret_x(fret, NUT_X, span_w) - 1.0;
            let cw = (x1 - x0).max(8.0);
            let midi_key = (uncapo_open + fret as i16).clamp(0, 127) as u8;
            let mut hit = Widget::new(
                format!("ample_fret_s{}_f{fret}", s + 1),
                page,
                Rect {
                    x: x0,
                    y: cell_y,
                    width: cw,
                    height: hit_h,
                },
                Kind::Button { momentary: true },
            );
            hit.binding = Binding::Note {
                key: midi_key,
                velocity: VelocityFrom::Fixed(100),
            };
            hit.colors = Colors {
                background: Some(HIT_TRANSPARENT),
                off: Some(HIT_TRANSPARENT),
                outline: Some(HIT_TRANSPARENT),
                on: Some(HIT_PRESS_GLOW),
                ..Colors::default()
            };
            iface.widgets.push(hit);
        }
    }
}

fn build_fret_numbers(iface: &mut Interface, page: PageRef, y: f64, styles: FaceStyles) {
    let span_w = INNER_W - NUT_X - RIGHT_MARGIN;
    for fret in [3usize, 5, 7, 9, 12, 15, 17, 19, 21] {
        let x0 = PAD + fret_x(fret - 1, NUT_X, span_w);
        let x1 = PAD + fret_x(fret, NUT_X, span_w);
        let w = (x1 - x0).max(20.0);
        let cx = 0.5 * (x0 + x1);
        iface.widgets.push(make_label(
            &format!("ample_fret_num_{fret}"),
            page,
            Rect {
                x: cx - w * 0.5,
                y,
                width: w,
                height: FRET_NUM_H,
            },
            fret.to_string(),
            INK_MUTED,
            styles.fret_num,
        ));
    }
}

/// Radio-exclusive keyswitch articulation bar (`momentary: false` + `Binding::Note`).
fn build_keyswitch_bar(
    iface: &mut Interface,
    page: PageRef,
    y: f64,
    keyswitches: &[(u8, String)],
    default_ks: Option<u8>,
    styles: FaceStyles,
) -> f64 {
    let row_h = 34.0;
    let gap = 6.0;

    if keyswitches.is_empty() {
        iface.widgets.push(make_plane(
            "ample_ks_empty_bg",
            page,
            Rect {
                x: PAD,
                y,
                width: INNER_W,
                height: row_h,
            },
            PANEL,
            Some(SEAM),
        ));
        iface.widgets.push(make_label(
            "ample_ks_empty",
            page,
            Rect {
                x: PAD + 12.0,
                y: y + 8.0,
                width: INNER_W - 24.0,
                height: 18.0,
            },
            "Single-articulation instrument (no keyswitches)",
            INK_SECONDARY,
            styles.subtitle,
        ));
        return row_h;
    }

    // Ensure exactly one radio keyswitch starts selected.
    let active_key = default_ks
        .filter(|k| keyswitches.iter().any(|(ks, _)| ks == k))
        .or_else(|| keyswitches.first().map(|(k, _)| *k));

    let per_row = 9usize;
    let rows = keyswitches.len().div_ceil(per_row);
    for (row_idx, chunk) in keyswitches.chunks(per_row).enumerate() {
        let count = chunk.len();
        let btn_w = ((INNER_W - gap * ((count - 1) as f64)) / (count as f64)).max(72.0);
        let row_y = y + (row_idx as f64) * (row_h + gap);
        for (col_idx, (key, label)) in chunk.iter().enumerate() {
            let idx = row_idx * per_row + col_idx;
            let x = PAD + (col_idx as f64) * (btn_w + gap);
            let mut btn = Widget::new(
                format!("ample_ks_{idx}"),
                page,
                Rect {
                    x,
                    y: row_y,
                    width: btn_w,
                    height: row_h,
                },
                Kind::Button { momentary: false },
            );
            let note_str = moose_dsp::note::name(i32::from(*key), 3);
            let compact_label = if count >= 8 {
                match label.as_str() {
                    "Slide In/Out" => "Slide I/O",
                    "Hammer/Pull" => "HO / PO",
                    "Legato Slide" => "Legato",
                    "Pinch Harm" => "Pinch",
                    other => other,
                }
            } else {
                label.as_str()
            };
            btn.text = format!("{compact_label} · {note_str}");
            btn.style = Some(styles.ks_btn);
            btn.binding = Binding::Note {
                key: *key,
                velocity: VelocityFrom::Fixed(100),
            };
            let active = active_key == Some(*key);
            btn.initial_value = if active { 1.0 } else { 0.0 };
            btn.value = Some(ui::Value::Integer(i32::from(active)));
            btn.colors = Colors {
                background: Some(PANEL),
                on: Some(ACCENT_AMBER),
                off: Some(PANEL),
                outline: Some(SEAM),
                ..Colors::default()
            };
            iface.widgets.push(btn);
        }
    }

    (rows as f64) * row_h + ((rows.saturating_sub(1)) as f64) * gap
}

fn make_section_panel(
    iface: &mut Interface,
    page: PageRef,
    id_prefix: &str,
    rect: Rect,
    title: &str,
    styles: FaceStyles,
) {
    iface.widgets.push(make_plane(
        &format!("{id_prefix}_card"),
        page,
        rect,
        PANEL,
        Some(SEAM),
    ));
    iface.widgets.push(make_plane(
        &format!("{id_prefix}_head"),
        page,
        Rect {
            x: rect.x + 1.0,
            y: rect.y + 1.0,
            width: rect.width - 2.0,
            height: 24.0,
        },
        SHELL,
        None,
    ));
    iface.widgets.push(make_seam(
        &format!("{id_prefix}_head_seam"),
        page,
        rect.x + 1.0,
        rect.y + 25.0,
        rect.width - 2.0,
        1.0,
    ));
    iface.widgets.push(make_label(
        &format!("{id_prefix}_title"),
        page,
        Rect {
            x: rect.x + 10.0,
            y: rect.y + 5.0,
            width: rect.width - 20.0,
            height: 16.0,
        },
        title,
        INK_SECONDARY,
        styles.section,
    ));
}

/// Detects whether the instrument contains acoustic playing-mode buses (`Finger / Pick / Strum`).
fn detect_playing_modes(inst: &ir::Instrument) -> Vec<(&'static str, &'static str, bool)> {
    let mut modes = Vec::new();
    for (label, code, suffix) in [
        ("Finger", "fg", "fg)"),
        ("Pick", "pk", "pk)"),
        ("Strum", "st", "st)"),
    ] {
        if let Some(bus) = inst
            .buses
            .iter()
            .find(|b| b.name.to_ascii_lowercase().ends_with(suffix))
        {
            modes.push((label, code, !bus.muted));
        }
    }
    modes
}

/// Tab 0 (`Main`, default visible): Playing Mode (`Finger/Pick/Strum`), Sound Mode
/// (`MS1/MS2/AB/Mono`), Middle/Side vertical mic faders, and Doubling/Width/Res/FA/FR/Vibrato!
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn build_main_tab_panel(
    iface: &mut Interface,
    page: PageRef,
    inst: &ir::Instrument,
    overrides: &BTreeMap<String, String>,
    stereo_slot: Option<usize>,
    y: f64,
    h: f64,
    styles: FaceStyles,
) {
    // Left bay: Mic Mix & Playing Mode (Middle/Side vertical faders or Bridge/Neck).
    let left_w = 328.0;
    let left_card = Rect {
        x: PAD,
        y,
        width: left_w,
        height: h,
    };
    let modes = detect_playing_modes(inst);
    let left_title = if modes.len() > 1 {
        "MIC MIX & PLAYING MODE"
    } else if inst.buses.len() > 1 {
        "PICKUP & MIC FADERS"
    } else {
        "OUTPUT MIX"
    };
    make_section_panel(iface, page, "ample_mics", left_card, left_title, styles);

    let inner_x = left_card.x + 12.0;
    let inner_w = left_card.width - 24.0;
    let mut body_y = left_card.y + 32.0;

    // Surface Finger / Pick / Strum mode switcher when available (AGM).
    if modes.len() > 1 {
        let gap = 6.0;
        let btn_w = (inner_w - gap * ((modes.len() - 1) as f64)) / (modes.len() as f64);
        let override_mode = overrides
            .get("play_mode")
            .map(|s| s.trim().to_ascii_lowercase());
        for (idx, (label, code, bus_active)) in modes.iter().enumerate() {
            let active = override_mode
                .as_deref()
                .map_or(*bus_active, |ov| ov == *code);
            let mut btn = Widget::new(
                format!("ample_play_mode_{code}"),
                page,
                Rect {
                    x: inner_x + (idx as f64) * (btn_w + gap),
                    y: body_y,
                    width: btn_w,
                    height: 26.0,
                },
                Kind::Button { momentary: false },
            );
            btn.text = (*label).to_owned();
            btn.style = Some(styles.chip);
            btn.initial_value = if active { 1.0 } else { 0.0 };
            btn.value = Some(ui::Value::Integer(i32::from(active)));
            btn.binding = Binding::Rebuild {
                option: "play_mode".to_owned(),
                value: (*code).to_owned(),
            };
            btn.colors = Colors {
                background: Some(WELL),
                on: Some(ACCENT_AMBER),
                off: Some(WELL),
                outline: Some(if active { ACCENT_AMBER } else { SEAM }),
                ..Colors::default()
            };
            iface.widgets.push(btn);
        }
        body_y += 34.0;
    }

    // Build Middle / Side (or Pickup) vertical faders in Left Bay.
    if inst.buses.is_empty() {
        iface.widgets.push(make_label(
            "ample_mics_direct",
            page,
            Rect {
                x: inner_x,
                y: body_y + 24.0,
                width: inner_w,
                height: 20.0,
            },
            "Direct Output",
            INK_PRIMARY,
            styles.subtitle,
        ));
    } else {
        let visible_buses: Vec<(usize, &ir::Bus)> = if modes.len() > 1 {
            let active: Vec<(usize, &ir::Bus)> = inst
                .buses
                .iter()
                .enumerate()
                .filter(|(_, b)| !b.muted)
                .collect();
            if active.is_empty() {
                inst.buses.iter().enumerate().take(2).collect()
            } else {
                active.into_iter().take(3).collect()
            }
        } else {
            inst.buses.iter().enumerate().take(4).collect()
        };

        let fader_area_h = (left_card.y + left_card.height - body_y - 10.0).max(86.0);
        let label_h = 16.0;
        let fader_h = (fader_area_h - label_h - 4.0).max(58.0);
        let gap = 10.0;

        if visible_buses.len() == 1
            && let Some(&(bus_idx, bus)) = visible_buses.first()
        {
            let slot_w = (inner_w - gap) * 0.5;
            let label = bus.name.split(" (").next().unwrap_or(&bus.name);
            let default_db = round1(f64::from(bus.volume_db).clamp(-36.0, 6.0));
            let fader_w = 28.0;
            let fx = inner_x + (slot_w - fader_w) * 0.5;
            let mut vol = Widget::new(
                format!("ample_bus_vol_{bus_idx}"),
                page,
                Rect {
                    x: fx,
                    y: body_y,
                    width: fader_w,
                    height: fader_h,
                },
                Kind::Slider {
                    range: Range {
                        min: -36.0,
                        max: 6.0,
                        default: default_db,
                        step: Some(0.1),
                    },
                    orientation: Orientation::Vertical,
                },
            );
            vol.text = format!("{label} Vol");
            vol.initial_value = default_db;
            vol.binding = Binding::Param(ParamBinding::new(
                ir::Scope::Bus(u16::try_from(bus_idx).unwrap_or(u16::MAX)),
                ir::ParamAddr::Volume,
            ));
            vol.colors = Colors {
                background: Some(WELL),
                bar: Some(ACCENT_AMBER),
                on: Some(ACCENT_AMBER),
                outline: Some(SEAM),
                ..Colors::default()
            };
            iface.widgets.push(vol);
            iface.widgets.push(make_label(
                &format!("ample_mics_lbl_{bus_idx}"),
                page,
                Rect {
                    x: inner_x,
                    y: body_y + fader_h + 3.0,
                    width: slot_w,
                    height: label_h,
                },
                format!("{label} Mic"),
                INK_SECONDARY,
                styles.chip,
            ));

            let default_pan = f64::from(bus.pan).clamp(-1.0, 1.0);
            let knob_h = fader_h.clamp(68.0, 80.0);
            let mut pan = Widget::new(
                format!("ample_bus_pan_{bus_idx}"),
                page,
                Rect {
                    x: inner_x + slot_w + gap,
                    y: body_y + ((fader_area_h - knob_h) * 0.5).max(0.0),
                    width: slot_w,
                    height: knob_h,
                },
                Kind::Knob {
                    range: Range {
                        min: -1.0,
                        max: 1.0,
                        default: default_pan,
                        step: Some(0.01),
                    },
                    display: Display {
                        ratio: 1.0,
                        unit: "Pan".to_owned(),
                        format: ValueFormat::CompactTrimmed,
                    },
                },
            );
            pan.text = format!("{label} Pan");
            pan.initial_value = default_pan;
            pan.binding = Binding::Param(ParamBinding::new(
                ir::Scope::Bus(u16::try_from(bus_idx).unwrap_or(u16::MAX)),
                ir::ParamAddr::Pan,
            ));
            pan.colors = Colors {
                background: Some(WELL),
                outline: Some(SEAM),
                on: Some(ACCENT_TEAL),
                ..Colors::default()
            };
            iface.widgets.push(pan);
        } else {
            let count = visible_buses.len();
            let slot_w = (inner_w - gap * ((count - 1) as f64)) / (count as f64);
            let fader_w = 28.0_f64.min(slot_w - 6.0);
            for (col, &(bus_idx, bus)) in visible_buses.iter().enumerate() {
                let col_x = inner_x + (col as f64) * (slot_w + gap);
                let fx = col_x + (slot_w - fader_w) * 0.5;
                let default_db = round1(f64::from(bus.volume_db).clamp(-36.0, 6.0));
                let base_label = bus.name.split(" (").next().unwrap_or(&bus.name);
                let display_label = if modes.len() > 1 && col == 0 && base_label == "Common" {
                    "Side / FX"
                } else if modes.len() > 1 && col == 1 {
                    "Middle Mic"
                } else {
                    base_label
                };
                let mut fader = Widget::new(
                    format!("ample_bus_vol_{bus_idx}"),
                    page,
                    Rect {
                        x: fx,
                        y: body_y,
                        width: fader_w,
                        height: fader_h,
                    },
                    Kind::Slider {
                        range: Range {
                            min: -36.0,
                            max: 6.0,
                            default: default_db,
                            step: Some(0.1),
                        },
                        orientation: Orientation::Vertical,
                    },
                );
                fader.text = if bus.muted {
                    format!("{base_label} (Off)")
                } else {
                    base_label.to_owned()
                };
                fader.initial_value = default_db;
                fader.binding = Binding::Param(ParamBinding::new(
                    ir::Scope::Bus(u16::try_from(bus_idx).unwrap_or(u16::MAX)),
                    ir::ParamAddr::Volume,
                ));
                let accent = if bus.muted {
                    INK_MUTED
                } else if col == 0 {
                    ACCENT_AMBER
                } else {
                    ACCENT_TEAL
                };
                fader.colors = Colors {
                    background: Some(WELL),
                    bar: Some(accent),
                    on: Some(accent),
                    outline: Some(SEAM),
                    ..Colors::default()
                };
                iface.widgets.push(fader);
                iface.widgets.push(make_label(
                    &format!("ample_mics_lbl_{bus_idx}"),
                    page,
                    Rect {
                        x: col_x,
                        y: body_y + fader_h + 3.0,
                        width: slot_w,
                        height: label_h,
                    },
                    display_label,
                    if bus.muted { INK_MUTED } else { INK_SECONDARY },
                    styles.chip,
                ));
            }
        }
    }

    // Right bay: Authentic Ample Main Panel (`MS1/MS2/AB/Mono` Stereo Mode +
    // Doubling / Width / Res / FA / FR / Vibrato controls!).
    let right_x = PAD + left_w + 12.0;
    let right_w = INNER_W - left_w - 12.0; // 548.0
    let right_card = Rect {
        x: right_x,
        y,
        width: right_w,
        height: h,
    };
    make_section_panel(
        iface,
        page,
        "ample_main_panel",
        right_card,
        "MAIN · STEREO MODE & GUITAR DYNAMICS",
        styles,
    );

    let rx = right_card.x + 12.0;
    let rw = right_card.width - 24.0;

    // Row 1: Stereo Sound Mode (`MS1 | MS2 | AB | Mono`) switches.
    let active_sm = overrides
        .get("sound_mode")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| {
            if modes.len() > 1 {
                "ms1".to_owned()
            } else {
                "stereo".to_owned()
            }
        });
    let sm_options = [
        ("MS1 (Mid/Side)", "ms1"),
        ("MS2 (Wide M/S)", "ms2"),
        ("AB Stereo", "ab"),
        ("Mono", "mono"),
    ];
    let sm_gap = 6.0;
    let sm_w = (rw - sm_gap * ((sm_options.len() - 1) as f64)) / (sm_options.len() as f64);
    for (idx, (lbl, code)) in sm_options.into_iter().enumerate() {
        let active = active_sm == code;
        let mut btn = Widget::new(
            format!("ample_sound_mode_{code}"),
            page,
            Rect {
                x: rx + (idx as f64) * (sm_w + sm_gap),
                y: right_card.y + 32.0,
                width: sm_w,
                height: 26.0,
            },
            Kind::Button { momentary: false },
        );
        btn.text = lbl.to_owned();
        btn.style = Some(styles.chip);
        btn.initial_value = if active { 1.0 } else { 0.0 };
        btn.value = Some(ui::Value::Integer(i32::from(active)));
        btn.binding = Binding::Rebuild {
            option: "sound_mode".to_owned(),
            value: code.to_owned(),
        };
        btn.colors = Colors {
            background: Some(WELL),
            on: Some(ACCENT_AMBER),
            off: Some(WELL),
            outline: Some(if active { ACCENT_AMBER } else { SEAM }),
            ..Colors::default()
        };
        iface.widgets.push(btn);
    }

    // Row 2: Stereo Width live slider (`ample_width_slider` / `ample_width_menu`) + Doubling / Vibrato.
    let row2_y = right_card.y + 68.0;
    let half_w = (rw - 10.0) * 0.5;
    if let Some(slot_idx) = stereo_slot
        && let Ok(insert) = u8::try_from(slot_idx)
        && let Some(Some(fx)) = inst.inserts.get(slot_idx)
        && let ir::EffectKind::Stereo { width, .. } = fx.kind
    {
        let width_val = f64::from(width).clamp(0.0, 1.0);
        let width_pct = (width_val * 200.0).round() as i32;
        iface.widgets.push(make_label(
            "ample_width_label",
            page,
            Rect {
                x: rx,
                y: row2_y,
                width: half_w,
                height: 14.0,
            },
            format!("Stereo Width · {width_pct}%"),
            INK_SECONDARY,
            styles.micro,
        ));
        let mut slider = Widget::new(
            "ample_width_slider",
            page,
            Rect {
                x: rx,
                y: row2_y + 16.0,
                width: half_w,
                height: 18.0,
            },
            Kind::Slider {
                range: Range {
                    min: 0.0,
                    max: 1.0,
                    default: width_val,
                    step: Some(0.02),
                },
                orientation: Orientation::Horizontal,
            },
        );
        slider.text = "Width".to_owned();
        slider.initial_value = width_val;
        slider.binding = Binding::Param(ParamBinding::with_map(
            ir::Scope::Instrument,
            ir::ParamAddr::EffectParam {
                insert,
                param: ir::EffectParam::StereoWidth,
            },
            ParamMap::Direct,
        ));
        slider.colors = Colors {
            background: Some(WELL),
            bar: Some(ACCENT_AMBER),
            on: Some(ACCENT_AMBER),
            outline: Some(SEAM),
            ..Colors::default()
        };
        iface.widgets.push(slider);
    } else {
        iface.widgets.push(make_trim_menu(
            "ample_width_menu",
            "Width",
            "width",
            page,
            Rect {
                x: rx,
                y: row2_y + 4.0,
                width: half_w,
                height: 28.0,
            },
            overrides,
            styles,
        ));
    }

    // Doubling / Vibrato selector right next to Width.
    iface.widgets.push(make_trim_menu(
        "ample_main_vibrato",
        "Vibrato",
        "vibrato",
        page,
        Rect {
            x: rx + half_w + 10.0,
            y: row2_y + 4.0,
            width: half_w,
            height: 28.0,
        },
        overrides,
        styles,
    ));

    // Row 3: Iconic Ample Main Acoustic/Guitar Dynamics (`Res`, `FA`, `FR`, `Rel`).
    let row3_y = right_card.y + 114.0;
    let dyn_gap = 8.0;
    let dyn_w = (rw - dyn_gap * 3.0) / 4.0;
    let dynamics = [
        ("ample_main_res", "Res", "res_gain"),
        ("ample_main_fa", "FA", "fa_gain"),
        ("ample_main_fr", "FR", "fr_gain"),
        ("ample_main_rel", "Rel", "rel_gain"),
    ];
    for (idx, (wname, prefix, opt)) in dynamics.into_iter().enumerate() {
        iface.widgets.push(make_trim_menu(
            wname,
            prefix,
            opt,
            page,
            Rect {
                x: rx + (idx as f64) * (dyn_w + dyn_gap),
                y: row3_y,
                width: dyn_w,
                height: 30.0,
            },
            overrides,
            styles,
        ));
    }

    // Row 4: Start Offset (`M-Start Time`) & Bend Range readout strip.
    let row4_y = right_card.y + 154.0;
    let start_steps = [
        ("Start: 0ms (Full)", "0"),
        ("Start: 35ms (Tight)", "35"),
        ("Start: 50ms (Snap)", "50"),
    ];
    let cur_start = overrides
        .get("start_time_ms")
        .map(String::as_str)
        .unwrap_or("35");
    let st_gap = 8.0;
    let st_w = (rw - st_gap * 2.0) / 3.0;
    for (idx, (lbl, val)) in start_steps.into_iter().enumerate() {
        let active = cur_start == val;
        let mut btn = Widget::new(
            format!("ample_main_start_{val}"),
            page,
            Rect {
                x: rx + (idx as f64) * (st_w + st_gap),
                y: row4_y,
                width: st_w,
                height: 28.0,
            },
            Kind::Button { momentary: false },
        );
        btn.text = lbl.to_owned();
        btn.style = Some(styles.chip);
        btn.initial_value = if active { 1.0 } else { 0.0 };
        btn.value = Some(ui::Value::Integer(i32::from(active)));
        btn.binding = Binding::Rebuild {
            option: "start_time_ms".to_owned(),
            value: val.to_owned(),
        };
        btn.colors = Colors {
            background: Some(WELL),
            on: Some(ACCENT_TEAL),
            off: Some(WELL),
            outline: Some(if active { ACCENT_TEAL } else { SEAM }),
            ..Colors::default()
        };
        iface.widgets.push(btn);
    }
}

/// Tab 1 (`Amp`, initially hidden in Original view): Ample Amp Head & Speaker Cabinet bay.
fn build_amp_tab_panel(
    iface: &mut Interface,
    page: PageRef,
    plan: &ToneFxPlan,
    y: f64,
    h: f64,
    styles: FaceStyles,
) {
    let start_idx = iface.widgets.len();
    let card = Rect {
        x: PAD,
        y,
        width: INNER_W,
        height: h,
    };
    let title = if plan.has_amp || plan.has_cab {
        "AMP & CABINET · ACTIVE RIG"
    } else {
        "AMP & CABINET · DIRECT ACOUSTIC / DI SIGNAL"
    };
    make_section_panel(iface, page, "ample_amp", card, title, styles);

    let inner_x = card.x + 16.0;
    let inner_w = card.width - 32.0;

    if plan.amp_knobs.is_empty() {
        iface.widgets.push(make_label(
            "ample_amp_direct_info",
            page,
            Rect {
                x: inner_x,
                y: card.y + 76.0,
                width: inner_w,
                height: 24.0,
            },
            "Direct Acoustic / Studio DI path active — load an electric .agvcstate / .amhstate preset for Amp & Cabinet controls.",
            INK_SECONDARY,
            styles.subtitle,
        ));
    } else {
        let count = plan.amp_knobs.len().min(6);
        let gap = 14.0;
        let slot_w = ((inner_w - gap * ((count - 1) as f64)) / (count as f64)).min(112.0);
        let row_w = (count as f64) * slot_w + ((count - 1) as f64) * gap;
        let row_x = inner_x + (inner_w - row_w) * 0.5;
        let knob_h = 84.0;
        let knob_y = card.y + 34.0 + ((card.height - 44.0 - knob_h) * 0.5).max(0.0);
        for (idx, spec) in plan.amp_knobs.iter().take(count).enumerate() {
            let mut knob = Widget::new(
                format!("ample_amp_slot_{idx}"),
                page,
                Rect {
                    x: row_x + (idx as f64) * (slot_w + gap),
                    y: knob_y,
                    width: slot_w,
                    height: knob_h,
                },
                Kind::Knob {
                    range: spec.range,
                    display: Display {
                        ratio: 1.0,
                        unit: spec.unit.clone(),
                        format: ValueFormat::CompactTrimmed,
                    },
                },
            );
            knob.text.clone_from(&spec.label);
            knob.initial_value = spec.init;
            knob.binding = Binding::Param(ParamBinding::with_map(
                spec.scope,
                spec.addr,
                ParamMap::Direct,
            ));
            knob.colors = Colors {
                background: Some(WELL),
                outline: Some(SEAM),
                on: Some(spec.accent),
                ..Colors::default()
            };
            iface.widgets.push(knob);
        }
    }

    for w in iface.widgets.iter_mut().skip(start_idx) {
        w.hidden = true;
    }
}

/// Builds a compact level selector menu (`Off / 50% / 100% / 150%`) bound via `Binding::Rebuild`.
#[allow(clippy::too_many_arguments)]
fn make_trim_menu(
    name: &str,
    prefix: &str,
    option: &str,
    page: PageRef,
    rect: Rect,
    overrides: &BTreeMap<String, String>,
    styles: FaceStyles,
) -> Widget {
    let steps = [("Off", "0"), ("50%", "0.5"), ("100%", "1"), ("150%", "1.5")];
    let current = overrides.get(option).map(String::as_str).unwrap_or("1");
    let cur_idx = steps.iter().position(|&(_, v)| v == current).unwrap_or(2);
    let items: Vec<ui::MenuItem> = steps
        .iter()
        .enumerate()
        .map(|(i, &(lbl, _))| ui::MenuItem {
            text: format!("{prefix}: {lbl}"),
            value: i as i32,
            visible: true,
        })
        .collect();
    let rebuild_values: Vec<String> = steps.iter().map(|&(_, v)| v.to_owned()).collect();
    let mut m = Widget::new(name, page, rect, Kind::Menu { items });
    m.text = format!("{prefix}: {}", steps.get(cur_idx).map_or("100%", |s| s.0));
    m.style = Some(styles.menu);
    m.initial_value = cur_idx as f64;
    m.value = Some(ui::Value::Integer(cur_idx as i32));
    m.binding = Binding::Rebuild {
        option: option.to_owned(),
        value: steps.get(cur_idx).map_or("1", |s| s.1).to_owned(),
    };
    m.rebuild_values = rebuild_values;
    m.colors = Colors {
        background: Some(WELL),
        outline: Some(SEAM),
        on: Some(INK_PRIMARY),
        arrow: Some(INK_SECONDARY),
        ..Colors::default()
    };
    m
}

/// Tab 3 (`Mechanics`, initially hidden in Original view): Capo, Fret Position,
/// Play Style (`Keyboard Poly` vs `Guitar Mono`), Attack Mode, Release/Fret/Resonance trims.
#[allow(clippy::too_many_arguments)]
fn build_mechanics_panel(
    iface: &mut Interface,
    page: PageRef,
    _inst: &ir::Instrument,
    overrides: &BTreeMap<String, String>,
    capo: i8,
    fret_pos: u8,
    post_attack: bool,
    y: f64,
    h: f64,
    styles: FaceStyles,
) {
    let start_idx = iface.widgets.len();
    let card = Rect {
        x: PAD,
        y,
        width: INNER_W,
        height: h,
    };
    make_section_panel(
        iface,
        page,
        "ample_mech",
        card,
        "GUITAR MECHANICS · PLAY STYLE, CAPO & NOISE TRIMS",
        styles,
    );

    let inner_x = card.x + 16.0;
    let inner_w = card.width - 32.0;
    let gap = 10.0;
    let col_w = (inner_w - gap * 2.0) / 3.0;
    let row_h = 30.0;

    // Row 1: Capo (`0..=12`), Fret Position (`0..=12`), and Play Style (`Keyboard Poly` / `Guitar Mono`).
    let clamped_capo = capo.clamp(0, 12);
    let capo_items: Vec<ui::MenuItem> = (0..=12i32)
        .map(|fret| ui::MenuItem {
            text: if fret == 0 {
                "Capo: Off".to_owned()
            } else {
                format!("Capo: +{fret}")
            },
            value: fret,
            visible: true,
        })
        .collect();
    let mut capo_menu = Widget::new(
        "ample_capo",
        page,
        Rect {
            x: inner_x,
            y: card.y + 38.0,
            width: col_w,
            height: row_h,
        },
        Kind::Menu { items: capo_items },
    );
    capo_menu.text = if clamped_capo == 0 {
        "Capo: Off".to_owned()
    } else {
        format!("Capo: +{clamped_capo}")
    };
    capo_menu.style = Some(styles.menu);
    capo_menu.initial_value = f64::from(clamped_capo);
    capo_menu.value = Some(ui::Value::Integer(i32::from(clamped_capo)));
    capo_menu.binding = Binding::Rebuild {
        option: "capo".to_owned(),
        value: clamped_capo.to_string(),
    };
    capo_menu.rebuild_values = (0..=12).map(|f| f.to_string()).collect();
    capo_menu.colors = Colors {
        background: Some(WELL),
        outline: Some(if clamped_capo > 0 { ACCENT_AMBER } else { SEAM }),
        on: Some(INK_PRIMARY),
        arrow: Some(INK_SECONDARY),
        ..Colors::default()
    };
    iface.widgets.push(capo_menu);

    let clamped_pos = fret_pos.clamp(0, 12);
    let pos_items: Vec<ui::MenuItem> = (0..=12i32)
        .map(|f| ui::MenuItem {
            text: if f == 0 {
                "Pos: Open".to_owned()
            } else {
                format!("Pos: Fret {f}")
            },
            value: f,
            visible: true,
        })
        .collect();
    let mut pos_menu = Widget::new(
        "ample_fret_pos",
        page,
        Rect {
            x: inner_x + col_w + gap,
            y: card.y + 38.0,
            width: col_w,
            height: row_h,
        },
        Kind::Menu { items: pos_items },
    );
    pos_menu.text = if clamped_pos == 0 {
        "Pos: Open".to_owned()
    } else {
        format!("Pos: Fret {clamped_pos}")
    };
    pos_menu.style = Some(styles.menu);
    pos_menu.initial_value = f64::from(clamped_pos);
    pos_menu.value = Some(ui::Value::Integer(i32::from(clamped_pos)));
    pos_menu.binding = Binding::Rebuild {
        option: "fret_pos".to_owned(),
        value: clamped_pos.to_string(),
    };
    pos_menu.rebuild_values = (0..=12).map(|f| f.to_string()).collect();
    pos_menu.colors = Colors {
        background: Some(WELL),
        outline: Some(if clamped_pos > 0 { ACCENT_TEAL } else { SEAM }),
        on: Some(INK_PRIMARY),
        arrow: Some(INK_SECONDARY),
        ..Colors::default()
    };
    iface.widgets.push(pos_menu);

    // Keyboard Mode (polyphonic chords) vs Guitar Mode (1 voice per string).
    let is_guitar_mode = overrides
        .get("play_style")
        .or_else(|| overrides.get("keyboard_mode"))
        .is_some_and(|v| {
            let l = v.trim().to_ascii_lowercase();
            matches!(l.as_str(), "0" | "false" | "off" | "guitar" | "instrument")
        });
    let ps_half = (col_w - 6.0) * 0.5;
    for (idx, (lbl, val, active)) in [
        ("Keyboard Poly", "keyboard", !is_guitar_mode),
        ("Guitar Mono", "guitar", is_guitar_mode),
    ]
    .into_iter()
    .enumerate()
    {
        let mut btn = Widget::new(
            format!("ample_play_style_{idx}"),
            page,
            Rect {
                x: inner_x + (col_w + gap) * 2.0 + (idx as f64) * (ps_half + 6.0),
                y: card.y + 38.0,
                width: ps_half,
                height: row_h,
            },
            Kind::Button { momentary: false },
        );
        btn.text = lbl.to_owned();
        btn.style = Some(styles.chip);
        btn.initial_value = if active { 1.0 } else { 0.0 };
        btn.value = Some(ui::Value::Integer(i32::from(active)));
        btn.binding = Binding::Rebuild {
            option: "play_style".to_owned(),
            value: val.to_owned(),
        };
        btn.colors = Colors {
            background: Some(WELL),
            on: Some(ACCENT_AMBER),
            off: Some(WELL),
            outline: Some(if active { ACCENT_AMBER } else { SEAM }),
            ..Colors::default()
        };
        iface.widgets.push(btn);
    }

    // Row 2: Attack Mode (`Full Attack` / `Post-Attack`).
    let half_w = (inner_w - gap) * 0.5;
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
                x: inner_x + (idx as f64) * (half_w + gap),
                y: card.y + 82.0,
                width: half_w,
                height: row_h,
            },
            Kind::Button { momentary: false },
        );
        btn.text = label.to_owned();
        btn.style = Some(styles.chip);
        btn.initial_value = if active { 1.0 } else { 0.0 };
        btn.value = Some(ui::Value::Integer(i32::from(active)));
        btn.binding = Binding::Rebuild {
            option: "sample_start_mode".to_owned(),
            value: val.to_owned(),
        };
        btn.colors = Colors {
            background: Some(WELL),
            on: Some(CONTROL),
            off: Some(WELL),
            outline: Some(if active { FRAME } else { SEAM }),
            ..Colors::default()
        };
        iface.widgets.push(btn);
    }

    // Row 3: Release Noise, Fret Noise, Resonance level menus.
    iface.widgets.push(make_trim_menu(
        "ample_rel_gain",
        "Rel",
        "rel_gain",
        page,
        Rect {
            x: inner_x,
            y: card.y + 126.0,
            width: col_w,
            height: row_h,
        },
        overrides,
        styles,
    ));
    iface.widgets.push(make_trim_menu(
        "ample_fr_gain",
        "Fret",
        "fr_gain",
        page,
        Rect {
            x: inner_x + col_w + gap,
            y: card.y + 126.0,
            width: col_w,
            height: row_h,
        },
        overrides,
        styles,
    ));
    iface.widgets.push(make_trim_menu(
        "ample_res_gain",
        "Res",
        "res_gain",
        page,
        Rect {
            x: inner_x + (col_w + gap) * 2.0,
            y: card.y + 126.0,
            width: col_w,
            height: row_h,
        },
        overrides,
        styles,
    ));

    for w in iface.widgets.iter_mut().skip(start_idx) {
        w.hidden = true;
    }
}

struct FxKnobSpec {
    label: String,
    scope: ir::Scope,
    addr: ir::ParamAddr,
    range: Range,
    unit: String,
    init: f64,
    accent: Rgba,
}

struct ToneFxPlan {
    has_amp: bool,
    has_cab: bool,
    has_comp: bool,
    has_eq: bool,
    has_delay: bool,
    has_reverb: bool,
    amp_knobs: Vec<FxKnobSpec>,
    knobs: Vec<FxKnobSpec>,
}

fn collect_tone_fx_plan(inst: &ir::Instrument, stereo_slot: Option<usize>) -> ToneFxPlan {
    let mut has_amp = false;
    let mut has_cab = false;
    let mut has_comp = false;
    let mut has_eq = false;
    let mut has_delay = false;
    let mut has_reverb = false;

    for fx in inst.inserts.iter().flatten() {
        if fx.bypass {
            continue;
        }
        match &fx.kind {
            ir::EffectKind::AmpStack(_) | ir::EffectKind::Overdrive(_) => has_amp = true,
            ir::EffectKind::Cabinet(_) => has_cab = true,
            ir::EffectKind::Compressor(_) => has_comp = true,
            ir::EffectKind::Eq(_) => has_eq = true,
            ir::EffectKind::Delay(_) => has_delay = true,
            ir::EffectKind::Reverb(_) => has_reverb = true,
            _ => {}
        }
    }
    for fx in inst.sends.iter().flatten() {
        if fx.bypass {
            continue;
        }
        match &fx.kind {
            ir::EffectKind::Delay(_) => has_delay = true,
            ir::EffectKind::Reverb(_) => has_reverb = true,
            _ => {}
        }
    }

    let mut amp_knobs: Vec<FxKnobSpec> = Vec::new();
    let mut knobs: Vec<FxKnobSpec> = Vec::new();
    for (slot_idx, slot) in inst.inserts.iter().enumerate() {
        let Some(fx) = slot else { continue };
        let Ok(insert) = u8::try_from(slot_idx) else {
            continue;
        };
        match &fx.kind {
            ir::EffectKind::Overdrive(od) => {
                let d = round1(f64::from(od.drive).clamp(0.0, 10.0));
                amp_knobs.push(FxKnobSpec {
                    label: "OD Drive".to_owned(),
                    scope: ir::Scope::Instrument,
                    addr: ir::ParamAddr::EffectParam {
                        insert,
                        param: ir::EffectParam::OverdriveDrive,
                    },
                    range: Range {
                        min: 0.0,
                        max: 10.0,
                        default: d,
                        step: Some(0.1),
                    },
                    unit: "Generic".to_owned(),
                    init: d,
                    accent: ACCENT_AMBER,
                });
            }
            ir::EffectKind::AmpStack(_) => {
                let out = f64::from(fx.output).clamp(0.0, 2.0);
                amp_knobs.push(FxKnobSpec {
                    label: "Amp Out".to_owned(),
                    scope: ir::Scope::Instrument,
                    addr: ir::ParamAddr::EffectParam {
                        insert,
                        param: ir::EffectParam::Output,
                    },
                    range: Range {
                        min: 0.0,
                        max: 2.0,
                        default: out,
                        step: Some(0.01),
                    },
                    unit: "LinearGain".to_owned(),
                    init: out,
                    accent: ACCENT_AMBER,
                });
            }
            ir::EffectKind::Cabinet(_) => {
                let out = f64::from(fx.output).clamp(0.0, 2.0);
                amp_knobs.push(FxKnobSpec {
                    label: "Cab Out".to_owned(),
                    scope: ir::Scope::Instrument,
                    addr: ir::ParamAddr::EffectParam {
                        insert,
                        param: ir::EffectParam::Output,
                    },
                    range: Range {
                        min: 0.0,
                        max: 2.0,
                        default: out,
                        step: Some(0.01),
                    },
                    unit: "LinearGain".to_owned(),
                    init: out,
                    accent: ACCENT_AMBER,
                });
            }
            ir::EffectKind::Compressor(c) => {
                let thr = round1(f64::from(c.threshold_db).clamp(-40.0, 0.0));
                knobs.push(FxKnobSpec {
                    label: "Comp Thr".to_owned(),
                    scope: ir::Scope::Instrument,
                    addr: ir::ParamAddr::EffectParam {
                        insert,
                        param: ir::EffectParam::CompressorThreshold,
                    },
                    range: Range {
                        min: -40.0,
                        max: 0.0,
                        default: thr,
                        step: Some(0.5),
                    },
                    unit: "Decibels".to_owned(),
                    init: thr,
                    accent: ACCENT_TEAL,
                });
            }
            ir::EffectKind::Eq(bands) => {
                // When no Amp/Cab fills the row (dry/acoustic load), expose 3–4 musical EQ bands;
                // leave room for Space/Reverb send so acoustic presets fit in one crisp 4-knob row!
                let band_limit = if !has_amp && !has_cab {
                    if has_delay || has_reverb {
                        3usize
                    } else {
                        4usize
                    }
                } else {
                    1usize
                };
                let band_names = ["Low", "Mid", "High", "Air"];
                for (b_idx, band) in bands.iter().take(band_limit).enumerate() {
                    let g = round1(f64::from(band.gain_db).clamp(-12.0, 12.0));
                    let label = if band_limit >= 3 {
                        band_names.get(b_idx).copied().unwrap_or("EQ").to_owned()
                    } else if band.hz >= 1000.0 {
                        format!("EQ {:.1}k", band.hz / 1000.0)
                    } else {
                        format!("EQ {}Hz", band.hz.round() as i32)
                    };
                    knobs.push(FxKnobSpec {
                        label,
                        scope: ir::Scope::Instrument,
                        addr: ir::ParamAddr::EffectParam {
                            insert,
                            param: ir::EffectParam::BellGain(b_idx as u8),
                        },
                        range: Range {
                            min: -12.0,
                            max: 12.0,
                            default: g,
                            step: Some(0.5),
                        },
                        unit: "Decibels".to_owned(),
                        init: g,
                        accent: ACCENT_TEAL,
                    });
                }
            }
            ir::EffectKind::Delay(d) => {
                let delay_ms = match d.time {
                    ir::DelayTime::Ms(ms) => f64::from(ms),
                    ir::DelayTime::Beats(b) => f64::from(b) * 500.0,
                }
                .clamp(10.0, 1500.0)
                .round();
                knobs.push(FxKnobSpec {
                    label: "Delay".to_owned(),
                    scope: ir::Scope::Instrument,
                    addr: ir::ParamAddr::EffectParam {
                        insert,
                        param: ir::EffectParam::DelayMs,
                    },
                    range: Range {
                        min: 10.0,
                        max: 1500.0,
                        default: delay_ms,
                        step: Some(1.0),
                    },
                    unit: "MilliSeconds".to_owned(),
                    init: delay_ms,
                    accent: ACCENT_TEAL,
                });
            }
            ir::EffectKind::Reverb(r) => {
                let secs = round1(f64::from(r.seconds).clamp(0.2, 8.0));
                knobs.push(FxKnobSpec {
                    label: "Reverb".to_owned(),
                    scope: ir::Scope::Instrument,
                    addr: ir::ParamAddr::EffectParam {
                        insert,
                        param: ir::EffectParam::ReverbSeconds,
                    },
                    range: Range {
                        min: 0.2,
                        max: 8.0,
                        default: secs,
                        step: Some(0.05),
                    },
                    unit: "Seconds".to_owned(),
                    init: secs,
                    accent: ACCENT_TEAL,
                });
            }
            ir::EffectKind::Stereo { .. } if stereo_slot == Some(slot_idx) => {
                // Already exposed as the live Width slider in Guitar Mechanics.
            }
            ir::EffectKind::Stereo { width, .. } => {
                let w = round1(f64::from(*width).clamp(0.0, 2.0));
                knobs.push(FxKnobSpec {
                    label: "Width".to_owned(),
                    scope: ir::Scope::Instrument,
                    addr: ir::ParamAddr::EffectParam {
                        insert,
                        param: ir::EffectParam::StereoWidth,
                    },
                    range: Range {
                        min: 0.0,
                        max: 2.0,
                        default: w,
                        step: Some(0.05),
                    },
                    unit: "Generic".to_owned(),
                    init: w,
                    accent: ACCENT_TEAL,
                });
            }
            ir::EffectKind::Sends(_) => {
                let label = match (has_delay, has_reverb) {
                    (true, true) => "Space",
                    (true, false) => "Delay Ret",
                    (false, true) => "Rev Ret",
                    _ => "FX Send",
                };
                let out = f64::from(fx.output).clamp(0.0, 2.0);
                knobs.push(FxKnobSpec {
                    label: label.to_owned(),
                    scope: ir::Scope::Instrument,
                    addr: ir::ParamAddr::EffectParam {
                        insert,
                        param: ir::EffectParam::Output,
                    },
                    range: Range {
                        min: 0.0,
                        max: 2.0,
                        default: out,
                        step: Some(0.02),
                    },
                    unit: "LinearGain".to_owned(),
                    init: out,
                    accent: ACCENT_TEAL,
                });
            }
            _ => {
                let out = f64::from(fx.output).clamp(0.0, 2.0);
                knobs.push(FxKnobSpec {
                    label: format!("FX {}", insert + 1),
                    scope: ir::Scope::Instrument,
                    addr: ir::ParamAddr::EffectParam {
                        insert,
                        param: ir::EffectParam::Output,
                    },
                    range: Range {
                        min: 0.0,
                        max: 2.0,
                        default: out,
                        step: Some(0.01),
                    },
                    unit: "LinearGain".to_owned(),
                    init: out,
                    accent: ACCENT_TEAL,
                });
            }
        }
    }

    // Even if a bare synthetic instrument has zero inserts/sends, NEVER show a dead
    // placeholder box: surface live Instrument Tone / Pitch / Output trim controls!
    if knobs.is_empty() {
        let trim = round1(f64::from(inst.output.volume_db).clamp(-24.0, 6.0));
        knobs.push(FxKnobSpec {
            label: "Tune".to_owned(),
            scope: ir::Scope::Instrument,
            addr: ir::ParamAddr::Pitch,
            range: Range {
                min: -12.0,
                max: 12.0,
                default: 0.0,
                step: Some(0.1),
            },
            unit: "Semitones".to_owned(),
            init: 0.0,
            accent: ACCENT_AMBER,
        });
        knobs.push(FxKnobSpec {
            label: "Trim".to_owned(),
            scope: ir::Scope::Instrument,
            addr: ir::ParamAddr::Volume,
            range: Range {
                min: -24.0,
                max: 6.0,
                default: trim,
                step: Some(0.1),
            },
            unit: "Decibels".to_owned(),
            init: trim,
            accent: ACCENT_TEAL,
        });
    }

    ToneFxPlan {
        has_amp,
        has_cab,
        has_comp,
        has_eq,
        has_delay,
        has_reverb,
        amp_knobs,
        knobs,
    }
}

/// Tab 2 (`FX`, initially hidden in Original view): Full-width Tone / EQ / Delay / Reverb Rack.
fn build_tone_fx_panel(
    iface: &mut Interface,
    page: PageRef,
    plan: &ToneFxPlan,
    y: f64,
    h: f64,
    styles: FaceStyles,
) {
    let start_idx = iface.widgets.len();
    let card = Rect {
        x: PAD,
        y,
        width: INNER_W,
        height: h,
    };
    let header_title = if plan.has_amp || plan.has_cab {
        "TONE · AMP / CAB / FX"
    } else if plan.has_eq || plan.has_delay || plan.has_reverb {
        "TONE · EQ & SPACE FX"
    } else {
        "TONE · DIRECT SIGNAL"
    };
    make_section_panel(iface, page, "ample_fx", card, header_title, styles);

    // Compact 6-badge signal-chain status strip (`AMP`, `CAB`, `CMP`, `EQ`, `DLY`, `REV`).
    let inner_x = card.x + 16.0;
    let inner_w = card.width - 32.0;
    let badges = [
        ("AMP", plan.has_amp, ACCENT_AMBER),
        ("CAB", plan.has_cab, ACCENT_AMBER),
        ("CMP", plan.has_comp, ACCENT_TEAL),
        ("EQ", plan.has_eq, ACCENT_TEAL),
        ("DLY", plan.has_delay, ACCENT_TEAL),
        ("REV", plan.has_reverb, ACCENT_TEAL),
    ];
    let b_gap = 8.0;
    let b_w = (inner_w - b_gap * ((badges.len() - 1) as f64)) / (badges.len() as f64);
    for (idx, (tag, active, accent)) in badges.iter().enumerate() {
        let bx = inner_x + (idx as f64) * (b_w + b_gap);
        let br = Rect {
            x: bx,
            y: card.y + 34.0,
            width: b_w,
            height: 22.0,
        };
        iface.widgets.push(make_plane(
            &format!("ample_fx_badge_bg_{idx}"),
            page,
            br,
            if *active { CONTROL } else { WELL },
            Some(if *active { *accent } else { SEAM }),
        ));
        iface.widgets.push(make_label(
            &format!("ample_fx_badge_{idx}"),
            page,
            br,
            *tag,
            if *active { INK_PRIMARY } else { INK_MUTED },
            if *active {
                styles.chip
            } else {
                styles.chip_dim
            },
        ));
    }

    // Generous full-width FX knobs across up to 8 per row!
    let per_row = 8usize;
    let gap = 10.0;
    let slot_w = ((inner_w - gap * ((per_row - 1) as f64)) / (per_row as f64)).min(96.0);
    let knob_h = 78.0;
    let row_gap = 8.0;
    let rows = plan.knobs.len().max(1).div_ceil(per_row);
    let block_h = (rows as f64) * knob_h + ((rows.saturating_sub(1)) as f64) * row_gap;
    let body_top = card.y + 64.0;
    let avail_h = (card.y + card.height - body_top - 8.0).max(block_h);
    let start_y = body_top + ((avail_h - block_h) * 0.5).max(0.0);

    for (row_idx, chunk) in plan.knobs.chunks(per_row).enumerate() {
        let count = chunk.len();
        let row_w = (count as f64) * slot_w + ((count.saturating_sub(1)) as f64) * gap;
        let row_x = inner_x + ((inner_w - row_w) * 0.5).max(0.0);
        let row_y = start_y + (row_idx as f64) * (knob_h + row_gap);
        for (col_idx, spec) in chunk.iter().enumerate() {
            let idx = row_idx * per_row + col_idx;
            let x = row_x + (col_idx as f64) * (slot_w + gap);
            let mut knob = Widget::new(
                format!("ample_fx_slot_{idx}"),
                page,
                Rect {
                    x,
                    y: row_y,
                    width: slot_w,
                    height: knob_h,
                },
                Kind::Knob {
                    range: spec.range,
                    display: Display {
                        ratio: 1.0,
                        unit: spec.unit.clone(),
                        format: ValueFormat::CompactTrimmed,
                    },
                },
            );
            knob.text.clone_from(&spec.label);
            knob.initial_value = spec.init;
            knob.binding = Binding::Param(ParamBinding::with_map(
                spec.scope,
                spec.addr,
                ParamMap::Direct,
            ));
            knob.colors = Colors {
                background: Some(WELL),
                outline: Some(SEAM),
                on: Some(spec.accent),
                ..Colors::default()
            };
            iface.widgets.push(knob);
        }
    }

    for w in iface.widgets.iter_mut().skip(start_idx) {
        w.hidden = true;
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
            iface.keybed.push((k, ACCENT_TEAL));
        }
    }
    for k in unpitched {
        if !ks_set.contains(&k) && !iface.keybed.iter().any(|(n, _)| *n == k) {
            iface.keybed.push((k, ACCENT_FX_GREEN));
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
                ir::Bus::new("Pick (AGMPk)"),
                {
                    let mut b = ir::Bus::new("Finger (AGMFg)");
                    b.muted = true;
                    b
                },
                {
                    let mut b = ir::Bus::new("Strum (AGMSt)");
                    b.muted = true;
                    b
                },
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
                4 * 6 + 1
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
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        };

        inst.groups.push(ir::Group {
            name: "AGMPk:Sus1".to_owned(),
            keytrack: 1.0,
            bus: 1,
            start: vec![(ir::Join::And, ir::StartRule::Keyswitch { range: 24..=24 })],
            zones: vec![test_zone(40..=64, 60)],
            ..ir::Group::DEFAULT
        });
        inst.groups.push(ir::Group {
            name: "AGMPk:PM1".to_owned(),
            keytrack: 1.0,
            bus: 1,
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

        let page_h = ui_iface.pages[0].size.height;

        // Visible interactive widgets must never overlap each other and must stay within page bounds.
        let interactive: Vec<&Widget> = ui_iface
            .widgets
            .iter()
            .filter(|w| !w.hidden && !matches!(w.kind, Kind::Panel | Kind::Label | Kind::Canvas(_)))
            .collect();
        for w in &interactive {
            assert!(
                w.rect.x >= 0.0
                    && w.rect.y >= 0.0
                    && w.rect.x + w.rect.width <= PAGE_W
                    && w.rect.y + w.rect.height <= page_h,
                "widget {} out of page bounds ({PAGE_W}x{page_h}): {:?}",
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

        // Top Ample mode tabs (`Main` / `Amp` / `FX` / `Mechanics`) are emitted and visible.
        for tab in [
            "ample_tab_main",
            "ample_tab_amp",
            "ample_tab_fx",
            "ample_tab_mechanics",
        ] {
            let t = ui_iface.widgets.iter().find(|w| w.name == tab).expect(tab);
            assert!(!t.hidden, "tab {tab} must be visible");
        }

        // Header Master & Pan knobs are properly proportioned (`>= 64 px` tall for dial + readout).
        for knob_name in ["ample_master_vol", "ample_master_pan"] {
            let k = ui_iface
                .widgets
                .iter()
                .find(|w| w.name == knob_name)
                .expect(knob_name);
            assert!(
                k.rect.height >= 64.0 && k.rect.width >= 64.0,
                "{knob_name} must not be squished: {:?}",
                k.rect
            );
        }

        // Radio-exclusive keyswitch buttons (`momentary: false`) match distinct keyswitches in IR.
        let ks_buttons: Vec<(u8, f64)> = ui_iface
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("ample_ks_"))
            .filter_map(|w| match (&w.kind, &w.binding) {
                (Kind::Button { momentary: false }, Binding::Note { key, .. }) => {
                    Some((*key, w.initial_value))
                }
                _ => None,
            })
            .collect();
        assert_eq!(ks_buttons, vec![(24, 1.0), (26, 0.0)]);

        // Clickable fretboard audition cells are momentary `Binding::Note` (6 strings * 23 frets = 138).
        let fret_hits = ui_iface
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("ample_fret_s"))
            .filter(|w| {
                matches!(w.kind, Kind::Button { momentary: true })
                    && matches!(w.binding, Binding::Note { .. })
            })
            .count();
        assert_eq!(fret_hits, 6 * 23);

        // Playing mode switcher buttons (Finger / Pick / Strum) emitted for AGM.
        let mode_btns: Vec<&str> = ui_iface
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("ample_play_mode_"))
            .map(|w| w.name.as_str())
            .collect();
        assert_eq!(
            mode_btns,
            vec![
                "ample_play_mode_fg",
                "ample_play_mode_pk",
                "ample_play_mode_st"
            ]
        );

        // Active unmuted mic perspective knobs match active buses (0 and 1).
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

        // Clickable Capo bar exposes frets 0..=12.
        let capo_bar_count = ui_iface
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("ample_capo_bar_") && !w.name.ends_with("_bg"))
            .count();
        assert_eq!(capo_bar_count, 13);

        // Semantic keybed covers keyswitches (amber), pitched range (teal), and FX (green).
        assert!(ui_iface.keybed.contains(&(24, ACCENT_AMBER)));
        assert!(ui_iface.keybed.contains(&(26, ACCENT_AMBER)));
        assert!(ui_iface.keybed.contains(&(40, ACCENT_TEAL)));
        assert!(ui_iface.keybed.contains(&(64, ACCENT_TEAL)));
        assert!(ui_iface.keybed.contains(&(84, ACCENT_FX_GREEN)));
        assert!(ui_iface.key_names.contains(&(24, "Sustain".to_owned())));
        assert!(ui_iface.key_names.contains(&(26, "Palm Mute".to_owned())));
    }

    #[test]
    fn nine_string_fretboard_custom_tuning_and_dry_fx_strip_never_dead() {
        let mut inst = ir::Instrument {
            name: "Ample Metal Hellrazer".to_owned(),
            default_keyswitch: Some(12),
            buses: vec![ir::Bus::new("Bridge (AMHBg)")],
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
                9 + 1
            ],
            ..ir::Instrument::DEFAULT
        };
        // Simulate Wind.amhstate Drop-A on String 7 (Str 7 Tuner = -2: B1=35 -> A1=33).
        let mut overrides = BTreeMap::new();
        overrides.insert("str_7_tuner".to_owned(), "-2".to_owned());

        let mut ui_iface = interface(&inst, &overrides);
        ui_iface
            .validate()
            .expect("9-string Ample UI must validate");

        // All 9 string nut labels present, with String 7 showing A0 (MIDI 33, C3=60 convention)!
        let str7_label = ui_iface
            .widgets
            .iter()
            .find(|w| w.name == "ample_str_label_7")
            .expect("missing string 7 label");
        assert_eq!(str7_label.text, "A0");
        let str9_label = ui_iface
            .widgets
            .iter()
            .find(|w| w.name == "ample_str_label_9")
            .expect("missing string 9 label");
        assert_eq!(str9_label.text, "C#0");

        // 9 strings × 23 clickable fret audition cells = 207 hit buttons.
        let fret_hits = ui_iface
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("ample_fret_s"))
            .count();
        assert_eq!(fret_hits, 9 * 23);

        // Even with ZERO inserts, Tone/FX strip has active controls (zero dead placeholder box).
        assert!(
            ui_iface
                .widgets
                .iter()
                .all(|w| !w.text.contains("Load an .acpf")),
            "dead placeholder text must never appear"
        );
        let fx_controls = ui_iface
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("ample_fx_slot_"))
            .count();
        assert!(
            fx_controls >= 2,
            "dry Tone/FX strip must remain interactive"
        );

        // Live active notes paint extra note dots on the 9-string fretboard canvas.
        let fb_before = ui_iface
            .widgets
            .iter()
            .find(|w| w.name == "ample_fretboard")
            .map(|w| match &w.kind {
                Kind::Canvas(p) => p.len(),
                _ => 0,
            })
            .unwrap();
        assert!(update_fretboard(&mut ui_iface, &[25, 33, 64]).is_some());
        let fb_after = ui_iface
            .widgets
            .iter()
            .find(|w| w.name == "ample_fretboard")
            .map(|w| match &w.kind {
                Kind::Canvas(p) => p.len(),
                _ => 0,
            })
            .unwrap();
        assert!(fb_after > fb_before);

        // Also ensure zero visible interactive overlaps on 9-string layout!
        let interactive: Vec<&Widget> = ui_iface
            .widgets
            .iter()
            .filter(|w| !w.hidden && !matches!(w.kind, Kind::Panel | Kind::Label | Kind::Canvas(_)))
            .collect();
        for (i, a) in interactive.iter().enumerate() {
            for b in interactive.iter().skip(i + 1) {
                assert!(
                    !rects_overlap(a.rect, b.rect),
                    "9-string interactive widgets overlap: {} ({:?}) vs {} ({:?})",
                    a.name,
                    a.rect,
                    b.name,
                    b.rect
                );
            }
        }
        let _ = &mut inst;
    }

    #[test]
    fn ample_supports_over_12_keyswitches_continuous_capo_0_to_12_and_over_4_fx() {
        let mut inst = synthetic_ample_instrument();
        inst.groups.clear();
        for i in 0..15u8 {
            inst.groups.push(ir::Group {
                name: format!("AGMPk:Art{i}"),
                keytrack: 1.0,
                bus: 0,
                start: vec![(
                    ir::Join::And,
                    ir::StartRule::Keyswitch {
                        range: (12 + i)..=(12 + i),
                    },
                )],
                ..ir::Group::DEFAULT
            });
        }
        let base_fx = inst.inserts[1].clone();
        inst.inserts = vec![base_fx; 6];

        let mut overrides = BTreeMap::new();
        overrides.insert("capo".to_owned(), "9".to_owned());
        let ui_iface = interface(&inst, &overrides);
        ui_iface.validate().expect("Ample UI must validate");

        let ks_count = ui_iface
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("ample_ks_"))
            .count();
        assert_eq!(ks_count, 15, "all 15 keyswitches must be emitted");

        let fx_count = ui_iface
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("ample_fx_slot_"))
            .count();
        assert_eq!(fx_count, 6, "all 6 FX slots must be emitted");

        let capo_menu = ui_iface
            .widgets
            .iter()
            .find(|w| w.name == "ample_capo")
            .expect("ample_capo menu");
        let Kind::Menu { items } = &capo_menu.kind else {
            panic!("ample_capo must be Kind::Menu");
        };
        assert_eq!(items.len(), 13);
        assert_eq!(capo_menu.rebuild_values.len(), 13);
        assert_eq!(capo_menu.value, Some(ui::Value::Integer(9)));
    }

    #[test]
    fn original_view_all_four_tabs_have_zero_overlaps_and_distinct_controls() {
        let inst = synthetic_ample_instrument();
        let ui_iface = interface(&inst, &BTreeMap::new());
        ui_iface
            .validate()
            .expect("Ample Original UI must validate");

        // Verify persistent Original elements (4 top tabs, fretboard canvas, bottom keyswitches).
        for tab_name in [
            "ample_tab_main",
            "ample_tab_amp",
            "ample_tab_fx",
            "ample_tab_mechanics",
        ] {
            let tab = ui_iface
                .widgets
                .iter()
                .find(|w| w.name == tab_name)
                .unwrap_or_else(|| panic!("missing tab {tab_name}"));
            assert!(!tab.hidden);
        }
        let fb = ui_iface
            .widgets
            .iter()
            .find(|w| w.name == "ample_fretboard")
            .expect("missing fretboard");
        let ks = ui_iface
            .widgets
            .iter()
            .find(|w| w.name.starts_with("ample_ks_"))
            .expect("missing keyswitch");
        assert!(
            ks.rect.y > fb.rect.y + fb.rect.height,
            "keyswitch bar must sit below fretboard in Original view"
        );

        // Simulate each of the 4 tabs active and prove zero interactive overlaps on EVERY tab!
        type TabPred = (&'static str, fn(&str) -> bool);
        let tab_prefixes: &[TabPred] = &[
            ("Main", |n| {
                n.starts_with("ample_main_")
                    || n.starts_with("ample_mics")
                    || n.starts_with("ample_play_mode_")
                    || n.starts_with("ample_sound_mode_")
                    || n.starts_with("ample_bus_vol_")
                    || n.starts_with("ample_bus_pan_")
                    || n.starts_with("ample_width_")
            }),
            ("Amp", |n| n.starts_with("ample_amp_")),
            ("FX", |n| n.starts_with("ample_fx_")),
            ("Mechanics", |n| {
                n.starts_with("ample_mech_")
                    || (n.starts_with("ample_capo_") && !n.starts_with("ample_capo_bar_"))
                    || n == "ample_capo"
                    || n == "ample_fret_pos"
                    || n.starts_with("ample_attack_mode_")
                    || n.starts_with("ample_play_style_")
                    || n == "ample_rel_gain"
                    || n == "ample_fr_gain"
                    || n == "ample_res_gain"
            }),
        ];

        for &(active_name, active_pred) in tab_prefixes {
            let interactive: Vec<&Widget> = ui_iface
                .widgets
                .iter()
                .filter(|w| !matches!(w.kind, Kind::Panel | Kind::Label | Kind::Canvas(_)))
                .filter(|w| {
                    let is_any_tab = tab_prefixes.iter().any(|(_, p)| p(&w.name));
                    !is_any_tab || active_pred(&w.name)
                })
                .collect();
            assert!(
                interactive.iter().any(|w| active_pred(&w.name)),
                "tab {active_name} must expose interactive controls"
            );
            for (i, a) in interactive.iter().enumerate() {
                for b in interactive.iter().skip(i + 1) {
                    assert!(
                        !rects_overlap(a.rect, b.rect),
                        "tab {active_name} interactive overlap: {} ({:?}) vs {} ({:?})",
                        a.name,
                        a.rect,
                        b.name,
                        b.rect
                    );
                }
            }
        }
    }
}
