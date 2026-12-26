//! A part's `Play` stage on `Plane::Stage`: left-packed `Macros` and wrapping `Articulations`
//! pills, a 2-column `Sound` card (compact `Amp Envelope` with horizontal `A H D S R` fields beside
//! `Filter & Amp`), an ordered `Signal Chain` (`GROUP → BUS → MAIN [+]`) backed by the searchable
//! `ui::effect_picker`, and a 1-line `Mapping` summary.

use std::collections::BTreeSet;

use kontra_design::ui::{
    self, EffectKind, ParamKind, PickerState, Plane, PressTone, SwitchKind, TextSize, TextTone,
};
use kontra_design::{
    CONTROL, Icon, KnobSize, SPACE, TIGHT, ZoneBox, a11y_role, activated, note_name, part_color,
    pointer_local, sound_graph,
};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorPillar, EditorRack, EditorSnapshot,
};
use morf::prelude::*;
use morf_kit::container::{group, strip, strip_nowrap};
use morf_kit::{AxisScale, Face, ScalarValue, Taper, Tokens, Tone, Type, dot, label};

use super::part::articulations;
use super::{Action, Part, PartTab, View};

/// A group's sound as the engine plays it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub envelope: Option<Envelope>,
    pub filters: Vec<Filter>,
    pub mods: Vec<(String, String, String)>,
    pub effects: Vec<String>,
}

/// Times in seconds, sustain 0..=1; decay and release fall 60 dB.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Envelope {
    pub attack: f64,
    pub hold: f64,
    pub decay: f64,
    pub sustain: f64,
    pub release: f64,
}

/// A filter or EQ band at `hz`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Filter {
    pub pass: Pass,
    pub hz: f64,
    pub q: f64,
    pub gain_db: f64,
    pub poles: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pass {
    #[default]
    Low,
    High,
    Band,
    Notch,
    Peak,
    LowShelf,
    HighShelf,
}

/// A value of a group's sound: an envelope stage, or filter `n`'s parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Param {
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    Hz(usize),
    Q(usize),
    Gain(usize),
}

/// Compact graph height (`4 * CONTROL = 96 px`) so curves stay legible without a black void.
const GRAPH: f32 = CONTROL * 4.0;
/// Maximum number of machined dials in the Macros deck; additional macros fall back to bars.
const DIALS: usize = 8;
/// Maximum slots per rack before `+` disables cleanly.
const MAX_FX_SLOTS: u8 = 8;
/// Floor in dB for Sustain level readout / drag.
const SUSTAIN_FLOOR_DB: f64 = -60.0;
/// Opacity of a disabled `+` button when all 8 slots are occupied.
const DISABLED_OPACITY: f32 = 0.42;

const ENVELOPE: usize = 0;
const RESPONSE: usize = 1;

const PASS_OPTIONS: [(&str, Pass); 7] = [
    ("Low-pass", Pass::Low),
    ("High-pass", Pass::High),
    ("Band-pass", Pass::Band),
    ("Notch", Pass::Notch),
    ("Bell", Pass::Peak),
    ("Low shelf", Pass::LowShelf),
    ("High shelf", Pass::HighShelf),
];

/// Fallback catalog when `EditorSnapshot::available_effects` is empty.
const DEFAULT_PLAY_EFFECTS: [EffectKind<'static>; 24] = [
    EffectKind {
        name: "LP Filter",
        family: "Filter",
    },
    EffectKind {
        name: "HP Filter",
        family: "Filter",
    },
    EffectKind {
        name: "BP Filter",
        family: "Filter",
    },
    EffectKind {
        name: "Formant",
        family: "Filter",
    },
    EffectKind {
        name: "Solid EQ",
        family: "EQ",
    },
    EffectKind {
        name: "Console EQ",
        family: "EQ",
    },
    EffectKind {
        name: "Compressor",
        family: "Dynamics",
    },
    EffectKind {
        name: "Multiband Comp",
        family: "Dynamics",
    },
    EffectKind {
        name: "Limiter",
        family: "Dynamics",
    },
    EffectKind {
        name: "Transient",
        family: "Dynamics",
    },
    EffectKind {
        name: "Gate",
        family: "Dynamics",
    },
    EffectKind {
        name: "Tape Saturator",
        family: "Saturation",
    },
    EffectKind {
        name: "Tube Amp",
        family: "Saturation",
    },
    EffectKind {
        name: "Overdrive",
        family: "Saturation",
    },
    EffectKind {
        name: "Clipper",
        family: "Saturation",
    },
    EffectKind {
        name: "Lo-Fi",
        family: "Saturation",
    },
    EffectKind {
        name: "Chorus",
        family: "Modulation",
    },
    EffectKind {
        name: "Phaser",
        family: "Modulation",
    },
    EffectKind {
        name: "Flanger",
        family: "Modulation",
    },
    EffectKind {
        name: "Tremolo",
        family: "Modulation",
    },
    EffectKind {
        name: "Delay",
        family: "Space",
    },
    EffectKind {
        name: "Convolution Reverb",
        family: "Space",
    },
    EffectKind {
        name: "Gain",
        family: "Utility",
    },
    EffectKind {
        name: "Stereo Modeler",
        family: "Utility",
    },
];

/// Which stage in the ordered Signal Chain the `+` picker targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PlayFxStage {
    #[default]
    Group,
    Bus,
    Main,
}

impl PlayFxStage {
    const fn label(self) -> &'static str {
        match self {
            Self::Group => "Group",
            Self::Bus => "Bus",
            Self::Main => "Main",
        }
    }
}

/// Per-part transient state for the Play stage, kept in `ui.local`.
#[derive(Default)]
struct PlayUiState {
    picker: PickerState,
    picker_stage: PlayFxStage,
    selected_fx: Option<(EditorRack, u8)>,
    manage_articulations: bool,
}

/// Geist Mono glyph for signal arrows (`→` is only bundled in Geist Mono).
fn mono(t: &Tokens, s: &str) -> El {
    label(t, s)
        .ty(Type::Caption)
        .face(Face::Mono)
        .tone(Tone::Dim)
        .el()
        .lines(1)
        .shrink(0)
}

fn effect_family(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.contains("filter")
        || lower.contains("formant")
        || lower.contains("wah")
        || lower.contains("comb")
        || lower.contains("ladder")
        || lower.contains("spectral")
        || lower.starts_with("lp ")
        || lower.starts_with("hp ")
        || lower.starts_with("bp ")
    {
        "Filter"
    } else if lower.contains("eq") || lower.contains("shelf") || lower.contains("channel strip") {
        "EQ"
    } else if lower.contains("comp")
        || lower.contains("limit")
        || lower.contains("gate")
        || lower.contains("transient")
    {
        "Dynamics"
    } else if lower.contains("sat")
        || lower.contains("tube")
        || lower.contains("amp")
        || lower.contains("overdrive")
        || lower.contains("drive")
        || lower.contains("fuzz")
        || lower.contains("clip")
        || lower.contains("shaper")
        || lower.contains("lo-fi")
        || lower.contains("crush")
        || lower.contains("cabinet")
        || lower.contains("preamp")
        || lower.contains("chainsaw")
    {
        "Saturation"
    } else if lower.contains("chorus")
        || lower.contains("flang")
        || lower.contains("phas")
        || lower.contains("vibrato")
        || lower.contains("tremolo")
        || lower.contains("rotary")
        || lower.contains("ring mod")
        || lower.contains("detune")
        || lower.contains("beat")
        || lower.contains("reverse")
        || lower.contains("pitch stretch")
    {
        "Modulation"
    } else if lower.contains("reverb")
        || lower.contains("delay")
        || lower.contains("convolution")
        || lower.contains("echo")
    {
        "Space"
    } else {
        "Utility"
    }
}

fn effect_catalog(snap: Option<&EditorSnapshot>) -> Vec<EffectKind<'_>> {
    if let Some(ed) = snap
        && !ed.available_effects.is_empty()
    {
        return ed
            .available_effects
            .iter()
            .map(|name| EffectKind {
                name: name.as_str(),
                family: effect_family(name),
            })
            .collect();
    }
    DEFAULT_PLAY_EFFECTS.to_vec()
}

fn sustain_to_db(linear: f64) -> f64 {
    if linear <= 1e-3 {
        SUSTAIN_FLOOR_DB
    } else {
        (20.0 * linear.log10()).clamp(SUSTAIN_FLOOR_DB, 0.0)
    }
}

fn db_to_sustain(db: f64) -> f64 {
    if db <= SUSTAIN_FLOOR_DB + 0.05 {
        0.0
    } else {
        10.0_f64.powf(db.clamp(SUSTAIN_FLOOR_DB, 0.0) / 20.0)
    }
}

fn format_sustain_db(db: f64) -> String {
    if db <= SUSTAIN_FLOOR_DB + 0.05 {
        "-\u{221e} dB".to_owned()
    } else {
        format!("{db:.1} dB")
    }
}

fn format_pan(pan: f64) -> String {
    let pct = (pan * 100.0).round() as i32;
    if pct.abs() <= 1 {
        "C".to_owned()
    } else if pct < 0 {
        format!("L{}", -pct)
    } else {
        format!("R{pct}")
    }
}

fn is_level_param(name: &str, readout: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    readout.trim().ends_with("dB")
        && (lower.contains("vol")
            || lower.contains("level")
            || lower.contains("output")
            || lower.contains("thresh")
            || lower.contains("ceil")
            || lower.contains("input")
            || lower.contains("sustain"))
}

fn is_spoken_param(name: &str, readout: &str) -> bool {
    if name.rsplit(' ').next() == Some("Q") {
        return true;
    }
    let unit = readout.trim_start_matches(|c: char| !c.is_alphabetic() && c != '\u{b0}');
    matches!(
        unit,
        "ms" | "s" | "Hz" | "kHz" | "st" | "ct" | "x" | "\u{b0}"
    )
}

impl Param {
    fn slot(self, s: &mut Sound) -> Option<&mut f64> {
        let e = s.envelope.as_mut();
        match self {
            Self::Attack => e.map(|e| &mut e.attack),
            Self::Hold => e.map(|e| &mut e.hold),
            Self::Decay => e.map(|e| &mut e.decay),
            Self::Sustain => e.map(|e| &mut e.sustain),
            Self::Release => e.map(|e| &mut e.release),
            Self::Hz(n) => s.filters.get_mut(n).map(|f| &mut f.hz),
            Self::Q(n) => s.filters.get_mut(n).map(|f| &mut f.q),
            Self::Gain(n) => s.filters.get_mut(n).map(|f| &mut f.gain_db),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Attack => "Attack",
            Self::Hold => "Hold",
            Self::Decay => "Decay",
            Self::Sustain => "Sustain",
            Self::Release => "Release",
            Self::Hz(_) => "Frequency",
            Self::Q(_) => "Q",
            Self::Gain(_) => "Gain",
        }
    }

    fn shown(self) -> &'static str {
        match self {
            Self::Attack => "A",
            Self::Hold => "H",
            Self::Decay => "D",
            Self::Sustain => "S",
            Self::Release => "R",
            Self::Hz(_) => "Cutoff",
            Self::Q(_) => "Reso",
            Self::Gain(_) => "Gain",
        }
    }

    fn text(self, v: f64) -> String {
        match self {
            Self::Sustain => format_sustain_db(sustain_to_db(v)),
            Self::Hz(_) if v >= 1000. => format!("{:.2} kHz", v / 1000.),
            Self::Hz(_) => format!("{v:.0} Hz"),
            Self::Q(_) => format!("{v:.2}"),
            Self::Gain(_) => format!("{v:+.1} dB"),
            _ if v >= 1. => format!("{v:.2} s"),
            _ => format!("{:.0} ms", v * 1000.),
        }
    }
}

fn leading_number(text: &str) -> Option<f64> {
    let text = text.trim();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(end);
    let scale = match unit.trim() {
        "s" | "k" | "kHz" => 1000.0,
        _ => 1.0,
    };
    number.parse::<f64>().ok().map(|n| n * scale)
}

fn span(e: &Envelope) -> f64 {
    ((e.attack + e.hold + e.decay + e.release) * 1.25).max(0.01)
}

fn corners(e: &Envelope, span: f64) -> [[f64; 2]; 5] {
    let a = e.attack;
    let h = a + e.hold;
    let d = h + e.decay;
    let off = d + span / 5.;
    [
        [a, 1.],
        [h, 1.],
        [d, e.sustain],
        [off, e.sustain],
        [off + e.release, 0.],
    ]
}

fn envelope_handles(e: &Envelope, span: f64) -> Vec<[f64; 2]> {
    let c = corners(e, span);
    [0, 1, 2, 4]
        .iter()
        .filter_map(|&i| c.get(i))
        .map(|&[t, l]| [t / span, l])
        .collect()
}

fn envelope_edit(e: &Envelope, span: f64, i: usize, [t, l]: [f64; 2]) -> Vec<(Param, f64)> {
    let c = corners(e, span);
    let from = |k: usize| c.get(k).map_or(0., |p| p[0]);
    match i {
        0 => vec![(Param::Attack, t.max(0.))],
        1 => vec![(Param::Hold, (t - from(0)).max(0.))],
        2 => vec![
            (Param::Decay, (t - from(1)).max(0.)),
            (Param::Sustain, l.clamp(0., 1.)),
        ],
        _ => vec![(Param::Release, (t - from(3)).max(0.001))],
    }
}

fn envelope_line(e: &Envelope, span: f64) -> Vec<[f64; 2]> {
    let [a, h, d, off, end] = corners(e, span).map(|p| p[0] / span);
    let s = e.sustain;
    let mut line = vec![[0., 0.], [a, 1.], [h, 1.]];
    let fall = |from: f64, to: f64, x0: f64, x1: f64, line: &mut Vec<[f64; 2]>| {
        for k in 1..=24 {
            let u = f64::from(k) / 24.;
            line.push([x0 + u * (x1 - x0), to + (from - to) * 10f64.powf(-3. * u)]);
        }
    };
    fall(1., s, h, d, &mut line);
    line.push([off, s]);
    fall(s, 0., off, end, &mut line);
    line
}

/// The level axis of the filter plot, dB.
const LEVEL: AxisScale = AxisScale::linear(-36., 18.);

fn gain(f: &Filter, hz: f64) -> f64 {
    let (w, q) = (hz / f.hz.max(1.), f.q.max(0.1));
    let two = |a: f64, b: f64, c: f64| (c - a * w * w).hypot(b * w);
    let resonant = two(1., 1. / q, 1.);
    let gentle = if f.poles >= 4 {
        two(1., std::f64::consts::SQRT_2, 1.)
    } else {
        1.
    };
    let out = 10f64.powf(f.gain_db / 20.);
    let a = 10f64.powf(f.gain_db / 40.);
    let b = a.sqrt() / q;
    match f.pass {
        Pass::Low if f.poles <= 1 => out / 1f64.hypot(w),
        Pass::High if f.poles <= 1 => out * w / 1f64.hypot(w),
        Pass::Low => out / resonant / gentle,
        Pass::High => out * (w * w / resonant) * if f.poles >= 4 { w * w / gentle } else { 1. },
        Pass::Band => out * (w / resonant) * if f.poles >= 4 { w / gentle } else { 1. },
        Pass::Notch => out * (1. - w * w).abs() / resonant,
        Pass::Peak => two(1., a / q, 1.) / two(1., 1. / (a * q), 1.),
        Pass::LowShelf => a * two(1., b, a) / two(a, b, 1.),
        Pass::HighShelf => a * two(a, b, 1.) / two(1., b, a),
    }
}

fn is_band(f: &Filter) -> bool {
    matches!(f.pass, Pass::Peak | Pass::LowShelf | Pass::HighShelf)
}

fn response(filters: &[Filter]) -> Vec<[f64; 2]> {
    (0..=160)
        .map(|k| {
            let x = f64::from(k) / 160.;
            let g: f64 = filters
                .iter()
                .map(|f| gain(f, AxisScale::AUDIO.value(x)))
                .product();
            [x, LEVEL.place_in(20. * g.max(1e-6).log10())]
        })
        .collect()
}

fn response_handles(filters: &[Filter]) -> Vec<[f64; 2]> {
    filters
        .iter()
        .map(|f| {
            let db = if is_band(f) {
                f.gain_db
            } else {
                20. * f.q.max(0.1).log10()
            };
            [AxisScale::AUDIO.place(f.hz.max(1.)), LEVEL.place_in(db)]
        })
        .collect()
}

fn response_edit(filters: &[Filter], i: usize, [x, y]: [f64; 2]) -> Vec<(Param, f64)> {
    let Some(f) = filters.get(i) else {
        return Vec::new();
    };
    let up = if is_band(f) {
        (Param::Gain(i), LEVEL.value(y).clamp(-24., 18.))
    } else {
        (
            Param::Q(i),
            10f64.powf(LEVEL.value(y) / 20.).clamp(0.3, 30.),
        )
    };
    vec![(Param::Hz(i), AxisScale::AUDIO.value_in(x)), up]
}

fn sound_macro_tx_id(part: usize, macro_idx: usize) -> u64 {
    ((part as u64 + 1) << 48) | (21u64 << 32) | ((macro_idx as u64) & 0xFFFF)
}

fn fx_param_tx_id(part: usize, slot: u8, param: u16) -> u64 {
    ((part as u64 + 1) << 48) | (22u64 << 32) | (u64::from(slot) << 16) | u64::from(param)
}

fn group_mix_tx_id(part: usize, group: usize) -> u64 {
    ((part as u64 + 1) << 48) | (23u64 << 32) | ((group as u64) & 0xFFFF)
}

/// Left-packed performance macros deck (only rendered when non-empty).
fn macro_performance_deck(
    ui: &mut Ui,
    t: &Tokens,
    p: &mut Part,
    n: usize,
    out: &mut Vec<Action>,
) -> Option<El> {
    let macros = p.editor.as_ref().map(|e| e.macros.clone())?;
    if macros.is_empty() {
        return None;
    }
    let (mut dials, mut bars) = (Vec::new(), Vec::new());
    for (i, m) in macros.iter().enumerate() {
        let mut value = f64::from(m.value);
        let resp = {
            let mut sv = ScalarValue::new(
                Id::from(format!("part-{n}-stage-macro-{}", m.index)),
                &mut value,
                0.0..=1.0,
            )
            .label(m.name.clone())
            .default(f64::from(m.default_value))
            .format(|v| format!("{:.0}%", v * 100.0))
            .parse(|s| leading_number(s).map(|n| n / 100.0))
            .widest_text("100%");
            if i < DIALS {
                ui::dial(ui, t, KnobSize::Hero, &mut sv, None)
            } else {
                ui::param(ui, t, ParamKind::Bar, &mut sv, None)
            }
        };
        if i < DIALS { &mut dials } else { &mut bars }.push(resp.el);
        if resp.changed {
            let next = value as f32;
            if let Some(ed) = p.editor.as_mut()
                && let Some(slot) = ed.macros.iter_mut().find(|item| item.index == m.index)
            {
                slot.value = next;
            }
            out.push(Action::Edit {
                part: n,
                tx_id: sound_macro_tx_id(n, m.index),
                op: EditOp::SetMacroValue {
                    macro_index: m.index,
                    value: next,
                },
            });
        }
    }
    let mut parts_body: Vec<El> = Vec::new();
    if !dials.is_empty() {
        parts_body.push(
            strip(t, dials)
                .justify(Justify::Start)
                .pad((SPACE, SPACE))
                .shrink(0),
        );
    }
    if !bars.is_empty() {
        parts_body.push(ui::fields(t, CONTROL * 6.0, bars));
    }
    let count = ui::num(t, format!("{}", macros.len()), "00");
    Some(ui::section(t, "Macros", count, ui::down(t, parts_body)))
}

/// Clean horizontal pill strip of keyswitches/articulations (with an optional Manage toggle for
/// drag-reorder and default-keyswitch assignment).
fn articulation_strip(
    ui: &mut Ui,
    t: &Tokens,
    p: &mut Part,
    n: usize,
    v: &mut View,
    state: &mut PlayUiState,
    out: &mut Vec<Action>,
) -> Option<El> {
    if p.articulations.is_empty() {
        return None;
    }
    let manage = ui::switch(
        ui,
        t,
        format!("part-{n}-play-art-manage"),
        SwitchKind::Plain,
        "Manage",
        &mut state.manage_articulations,
        true,
    );
    if state.manage_articulations {
        return Some(ui::down(
            t,
            [
                ui::head(
                    t,
                    Plane::Panel,
                    ui::text(t, "Articulations", TextSize::Body, TextTone::Primary),
                    manage.el,
                ),
                articulations(ui, t, p, n, v, out),
            ],
        ));
    }

    let mut picked = None;
    let mut pills: Vec<El> = Vec::with_capacity(p.articulations.len());
    for (a, (name, key)) in p.articulations.iter().enumerate() {
        let id = format!("part-{n}-art-{a}");
        let selected = a == p.articulation;
        if activated(ui, &id) {
            picked = Some(a);
        }
        let mut inner = vec![ui::text(
            t,
            name,
            TextSize::Caption,
            if selected {
                TextTone::Primary
            } else {
                TextTone::Secondary
            },
        )];
        if !v.keys_hidden
            && let Some(ks) = key
        {
            inner.push(ui::num(t, note_name(*ks), "C#-2"));
        }
        let pill_body = strip_nowrap(t, inner).pad((SPACE, 0.0)).h(CONTROL);
        let plane = if selected {
            Plane::Control
        } else {
            Plane::Well
        };
        let pill = ui::region(t, plane, pill_body)
            .shrink(0)
            .cursor(Cursor::Pointer)
            .control(A11y::new(name.as_str(), "button"))
            .tip(name.clone())
            .id(&id);
        pills.push(if selected { ui::framed(t, pill) } else { pill });
    }
    if let Some(a) = picked {
        p.articulation = a;
        out.push(Action::Articulation(n, a));
    }

    let pill_strip = col([ui::fields(t, CONTROL * 6.0, pills)])
        .align(Align::Stretch)
        .max_h(CONTROL * 3.0)
        .scroll_y()
        .id(format!("part-{n}-articulations-list"));
    let count = ui::num(t, format!("{}", p.articulations.len()), "00");
    Some(ui::section(
        t,
        "Articulations",
        strip_nowrap(t, [count, manage.el]),
        pill_strip,
    ))
}

/// Ordered Signal Chain: `GROUP [chips...] → BUS (<name>) [chips...] → MAIN [chips...] [+]`
/// backed by `ui::effect_picker`. Tracks effects strictly by `(rack, slot)` (never dedupes by kind)
/// and disables `+` when all 8 slots of the target stage are full.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn signal_chain_section(
    ui: &mut Ui,
    t: &Tokens,
    p: &Part,
    s: &Sound,
    n: usize,
    g: usize,
    state: &mut PlayUiState,
    out: &mut Vec<Action>,
) -> (El, El) {
    let part_u8 = u8::try_from(n).unwrap_or(0);
    let bus_idx = p
        .editor
        .as_ref()
        .and_then(|ed| ed.groups.iter().find(|grp| grp.index == g))
        .map_or(0, |grp| grp.bus);
    let bus_name = p
        .editor
        .as_ref()
        .and_then(|ed| ed.buses.iter().find(|b| b.index == bus_idx))
        .map_or("Main", |b| b.name.as_str());

    // Collect effects by stage WITHOUT deduping by kind: each `(rack, slot)` is distinct.
    let mut group_fx: Vec<&EditorEffectSlot> = Vec::new();
    let mut bus_fx: Vec<&EditorEffectSlot> = Vec::new();
    let mut main_fx: Vec<&EditorEffectSlot> = Vec::new();
    if let Some(ed) = p.editor.as_ref() {
        for fx in &ed.effects {
            if fx.empty || fx.kind.is_empty() {
                continue;
            }
            match fx.rack {
                EditorRack::Group(of) if of == g => group_fx.push(fx),
                EditorRack::Bus(of) if of == bus_idx => bus_fx.push(fx),
                EditorRack::Inserts | EditorRack::Sends | EditorRack::Main => main_fx.push(fx),
                EditorRack::Group(_) | EditorRack::Bus(_) => {}
            }
        }
    }
    group_fx.sort_by_key(|fx| fx.slot);
    bus_fx.sort_by_key(|fx| fx.slot);
    main_fx.sort_by_key(|fx| fx.slot);

    let fallback_group_fx: Vec<&str> = if p.editor.is_none() {
        s.effects.iter().map(String::as_str).collect()
    } else {
        Vec::new()
    };

    // Determine target rack, scope, and first free slot in `0..8` for the `+` button.
    let (target_rack, target_scope) = match state.picker_stage {
        PlayFxStage::Group => (
            EditorRack::Group(g),
            EditScope::Group {
                part: part_u8,
                group: g,
            },
        ),
        PlayFxStage::Bus => (
            EditorRack::Bus(bus_idx),
            EditScope::Rack {
                part: part_u8,
                rack: EditorRack::Bus(bus_idx),
            },
        ),
        PlayFxStage::Main => (
            EditorRack::Main,
            EditScope::Rack {
                part: part_u8,
                rack: EditorRack::Main,
            },
        ),
    };
    let occupied_slots: BTreeSet<u8> = match state.picker_stage {
        PlayFxStage::Group => {
            if p.editor.is_some() {
                group_fx.iter().map(|fx| fx.slot).collect()
            } else {
                (0..u8::try_from(fallback_group_fx.len()).unwrap_or(MAX_FX_SLOTS)).collect()
            }
        }
        PlayFxStage::Bus => bus_fx.iter().map(|fx| fx.slot).collect(),
        PlayFxStage::Main => main_fx
            .iter()
            .filter(|fx| fx.rack == EditorRack::Main)
            .map(|fx| fx.slot)
            .collect(),
    };
    let next_free_slot: Option<u8> = (0..MAX_FX_SLOTS).find(|s| !occupied_slots.contains(s));
    let can_add = next_free_slot.is_some();

    let add_id = format!("part-{n}-play-fx-add");
    let add_el = if can_add {
        let btn = ui::press(
            ui,
            t,
            &add_id,
            Some(Icon::Plus),
            &format!("Add effect to {}", state.picker_stage.label()),
            PressTone::Primary,
        );
        if btn.changed {
            state.picker.show();
        }
        btn.el
    } else {
        let mut dummy = false;
        ui::switch(ui, t, &add_id, SwitchKind::Plain, "+", &mut dummy, false)
            .el
            .opacity(DISABLED_OPACITY)
            .tip(format!(
                "All {MAX_FX_SLOTS} slots in {} are full — remove an effect to add another",
                state.picker_stage.label()
            ))
    };

    let catalog = effect_catalog(p.editor.as_ref());
    let (picker_el, picked_idx) = ui::effect_picker(ui, t, &add_id, &mut state.picker, &catalog);
    if let (Some(idx), Some(slot)) = (picked_idx, next_free_slot)
        && let Some(kind) = catalog.get(idx)
    {
        out.push(Action::Edit {
            part: n,
            tx_id: 0,
            op: EditOp::InsertEffect {
                scope: target_scope,
                slot,
                effect_kind: kind.name.to_owned(),
            },
        });
        state.selected_fx = Some((target_rack, slot));
    }

    // Build one ordered stage block: clickable stage badge + its active effect chips.
    let mut stage_block = |stage: PlayFxStage,
                           title: String,
                           slug: &str,
                           fx_slots: &[&EditorEffectSlot],
                           fallback: &[&str]| {
        let stage_id = format!("part-{n}-play-stage-{slug}");
        let active_stage = state.picker_stage == stage;
        if activated(ui, &stage_id) {
            state.picker_stage = stage;
        }
        let stage_lbl = ui::region(
            t,
            if active_stage {
                Plane::Control
            } else {
                Plane::Panel
            },
            row![ui::text(
                t,
                &title,
                TextSize::Caption,
                if active_stage {
                    TextTone::Primary
                } else {
                    TextTone::Secondary
                }
            )]
            .align(Align::Center)
            .pad((SPACE, 0.0))
            .h(CONTROL),
        )
        .shrink(0)
        .cursor(Cursor::Pointer)
        .control(A11y::new(format!("Target {title} stage"), "button"))
        .tip(format!("Click to target {title} when clicking +"))
        .id(&stage_id);
        let stage_lbl = if active_stage {
            ui::framed(t, stage_lbl)
        } else {
            stage_lbl
        };

        let mut items = vec![stage_lbl];
        for fx in fx_slots {
            let chip_id = format!("part-{n}-play-fx-{slug}-{}", fx.slot);
            let is_sel = state.selected_fx == Some((fx.rack, fx.slot));
            if activated(ui, &chip_id) {
                state.selected_fx = if is_sel {
                    None
                } else {
                    Some((fx.rack, fx.slot))
                };
            }
            let chip_inner = strip_nowrap(
                t,
                [
                    dot(
                        t,
                        if fx.bypassed {
                            Tone::Hairline
                        } else {
                            Tone::Success
                        },
                    ),
                    ui::text(
                        t,
                        &fx.kind,
                        TextSize::Caption,
                        if fx.bypassed {
                            TextTone::Secondary
                        } else {
                            TextTone::Primary
                        },
                    ),
                ],
            )
            .pad((SPACE, 0.0))
            .h(CONTROL);
            let chip = ui::region(
                t,
                if is_sel { Plane::Control } else { Plane::Well },
                chip_inner,
            )
            .shrink(0)
            .cursor(Cursor::Pointer)
            .control(A11y::new(
                format!("{} slot {}", fx.kind, fx.slot + 1),
                "button",
            ))
            .tip(format!(
                "Slot {}: {} — click to inspect",
                fx.slot + 1,
                fx.kind
            ))
            .id(&chip_id);
            items.push(if is_sel { ui::framed(t, chip) } else { chip });
        }
        if fx_slots.is_empty() && !fallback.is_empty() {
            for (slot_i, kind_name) in fallback.iter().enumerate() {
                let chip_id = format!("part-{n}-play-fx-{slug}-{slot_i}");
                let chip = ui::region(
                    t,
                    Plane::Well,
                    strip_nowrap(
                        t,
                        [
                            dot(t, Tone::Success),
                            ui::text(t, *kind_name, TextSize::Caption, TextTone::Primary),
                        ],
                    )
                    .pad((SPACE, 0.0))
                    .h(CONTROL),
                )
                .shrink(0)
                .id(&chip_id);
                items.push(chip);
            }
        }
        if fx_slots.is_empty() && fallback.is_empty() {
            items.push(
                ui::text(t, "Empty", TextSize::Caption, TextTone::Secondary)
                    .pad((TIGHT, 0.0))
                    .shrink(0),
            );
        }
        strip(t, items).justify(Justify::Start)
    };

    let group_lane = stage_block(
        PlayFxStage::Group,
        "GROUP".to_owned(),
        "grp",
        &group_fx,
        &fallback_group_fx,
    );
    let bus_lane = stage_block(
        PlayFxStage::Bus,
        format!("BUS ({bus_name})"),
        "bus",
        &bus_fx,
        &[],
    );
    let main_lane = stage_block(PlayFxStage::Main, "MAIN".to_owned(), "main", &main_fx, &[]);

    let flow_row = strip(
        t,
        [
            group_lane,
            mono(t, "→"),
            bus_lane,
            mono(t, "→"),
            main_lane,
            add_el,
        ],
    )
    .justify(Justify::Start)
    .pad(SPACE);

    let mut body_rows = vec![flow_row];

    // If an active effect chip is selected, expand its compact inline parameter drawer.
    if let Some((sel_rack, sel_slot)) = state.selected_fx
        && let Some(fx) = p.editor.as_ref().and_then(|ed| {
            ed.effects
                .iter()
                .find(|e| e.rack == sel_rack && e.slot == sel_slot && !e.empty)
        })
    {
        let fx_scope = match fx.rack {
            EditorRack::Group(grp) => EditScope::Group {
                part: part_u8,
                group: grp,
            },
            other => EditScope::Rack {
                part: part_u8,
                rack: other,
            },
        };
        let mut bypassed = fx.bypassed;
        let byp = ui::switch(
            ui,
            t,
            format!("part-{n}-play-fx-sel-byp"),
            SwitchKind::Plain,
            if fx.bypassed { "Bypassed" } else { "Active" },
            &mut bypassed,
            true,
        );
        if byp.changed {
            out.push(Action::Edit {
                part: n,
                tx_id: 0,
                op: EditOp::SetEffectBypass {
                    scope: fx_scope,
                    slot: fx.slot,
                    bypassed,
                },
            });
        }
        let rem = ui::press(
            ui,
            t,
            format!("part-{n}-play-fx-sel-remove"),
            Some(Icon::Close),
            "Remove effect",
            PressTone::Danger,
        );
        if rem.changed {
            out.push(Action::Edit {
                part: n,
                tx_id: 0,
                op: EditOp::RemoveEffect {
                    scope: fx_scope,
                    slot: fx.slot,
                },
            });
            state.selected_fx = None;
        }
        let rack_tag = match fx.rack {
            EditorRack::Group(_) => "Group",
            EditorRack::Bus(_) => bus_name,
            EditorRack::Inserts | EditorRack::Sends | EditorRack::Main => "Main",
        };
        let drawer_head = ui::head(
            t,
            Plane::Panel,
            strip_nowrap(
                t,
                [
                    ui::text(t, &fx.kind, TextSize::Body, TextTone::Primary),
                    ui::text(
                        t,
                        format!("{rack_tag} · Slot {}", fx.slot + 1),
                        TextSize::Caption,
                        TextTone::Secondary,
                    ),
                ],
            ),
            ui::across(t, [byp.el, rem.el]),
        );
        let drawer_body = if fx.params.is_empty() {
            row![ui::text(
                t,
                "No inline parameters \u{2014} open Edit / FX for full controls",
                TextSize::Caption,
                TextTone::Secondary,
            )]
            .pad(SPACE)
        } else {
            let mut param_cells = Vec::with_capacity(fx.params.len());
            for pm in &fx.params {
                let readout = if pm.display.is_empty() {
                    format!("{:.0}%", pm.norm * 100.0)
                } else {
                    pm.display.clone()
                };
                let shown = readout.clone();
                let mut val = f64::from(pm.norm);
                let kind = if is_level_param(&pm.name, &readout) {
                    ParamKind::Level
                } else if is_spoken_param(&pm.name, &readout) {
                    ParamKind::Box
                } else {
                    ParamKind::Bar
                };
                let resp = {
                    let mut sv = ScalarValue::new(
                        format!("part-{n}-play-fx-s-{}-p-{}", fx.slot, pm.id),
                        &mut val,
                        0.0..=1.0,
                    )
                    .label(pm.name.clone())
                    .default(f64::from(pm.default_norm))
                    .format_with(move |_| shown.clone())
                    .no_parse();
                    ui::param(ui, t, kind, &mut sv, None)
                };
                if resp.changed {
                    out.push(Action::Edit {
                        part: n,
                        tx_id: fx_param_tx_id(n, fx.slot, pm.id),
                        op: EditOp::SetEffectParam {
                            scope: fx_scope,
                            slot: fx.slot,
                            param: pm.id,
                            value: val as f32,
                        },
                    });
                }
                param_cells.push(resp.el);
            }
            ui::fields(t, CONTROL * 6.0, param_cells)
        };
        body_rows.push(ui::down(t, [drawer_head, drawer_body]));
    }

    let stage_hint = ui::text(
        t,
        format!("Adding to {}", state.picker_stage.label()),
        TextSize::Caption,
        TextTone::Secondary,
    );
    let section = ui::section(t, "Signal Chain", stage_hint, ui::down(t, body_rows));
    (section, picker_el)
}

pub(super) fn view(ui: &mut Ui, p: &mut Part, n: usize, v: &mut View, out: &mut Vec<Action>) -> El {
    let t = kontra_design::kit();
    let state_id = format!("part-{n}-play-ui-state");
    let mut state = std::mem::take(ui.local::<PlayUiState>(state_id.as_str()));

    let mut bands: Vec<El> = Vec::new();
    let mut overlays: Vec<El> = Vec::new();

    // 1. Performance Macros (only if non-empty) + Articulations pill strip (only if non-empty)
    if let Some(macros) = macro_performance_deck(ui, &t, p, n, out) {
        bands.push(macros);
    }
    if let Some(arts) = articulation_strip(ui, &t, p, n, v, &mut state, out) {
        bands.push(arts);
    }

    // 2. Sound card + Ordered Signal Chain + 1-line Mapping Summary
    if !p.sounds.is_empty() {
        let (sound_bands, fx_picker_el) = group_sound(ui, &t, p, n, v, &mut state, out);
        bands.extend(sound_bands);
        overlays.push(fx_picker_el);
    }

    // 3. Compact Info facts (only if non-empty)
    if !p.info.is_empty() {
        let facts: Vec<El> = p
            .info
            .iter()
            .map(|(name, value)| {
                ui::region(
                    &t,
                    Plane::Well,
                    strip_nowrap(
                        &t,
                        [
                            ui::text(&t, name, TextSize::Caption, TextTone::Secondary).shrink(0),
                            spacer(),
                            ui::text(&t, value, TextSize::Caption, TextTone::Primary)
                                .tip(value.clone()),
                        ],
                    )
                    .pad((SPACE, 0.0))
                    .h(CONTROL),
                )
            })
            .collect();
        bands.push(ui::section(
            &t,
            "Info",
            row([]),
            ui::fields(&t, CONTROL * 18.0, facts),
        ));
    }

    *ui.local::<PlayUiState>(state_id.as_str()) = state;

    let stage = ui::region(&t, Plane::Stage, group(&t, bands).pad(SPACE)).w(Len::Pct(100.));
    if overlays.is_empty() {
        stage
    } else {
        stack([stage].into_iter().chain(overlays)).w(Len::Pct(100.))
    }
}

/// The picked group's Sound card (Envelope + Filter & Amp), Signal Chain, and 1-line Mapping bar.
#[allow(clippy::too_many_lines)]
fn group_sound(
    ui: &mut Ui,
    t: &Tokens,
    p: &mut Part,
    n: usize,
    v: &mut View,
    state: &mut PlayUiState,
    out: &mut Vec<Action>,
) -> (Vec<El>, El) {
    let count = p.sounds.len();
    let g = v.sound_group.min(count - 1);
    let prev = ui::press(
        ui,
        t,
        format!("part-{n}-sound-prev"),
        Some(Icon::Left),
        "Previous group",
        PressTone::Quiet,
    );
    let next = ui::press(
        ui,
        t,
        format!("part-{n}-sound-next"),
        Some(Icon::Right),
        "Next group",
        PressTone::Quiet,
    );
    let g = if prev.changed {
        (g + count - 1) % count
    } else if next.changed {
        (g + 1) % count
    } else {
        g
    };
    v.sound_group = g;

    let mut is_all = !v.sound_one;
    let all = ui::switch(
        ui,
        t,
        format!("part-{n}-sound-all"),
        SwitchKind::Plain,
        "All",
        &mut is_all,
        true,
    );
    let mut is_one = v.sound_one;
    let one = ui::switch(
        ui,
        t,
        format!("part-{n}-sound-one"),
        SwitchKind::Plain,
        "One",
        &mut is_one,
        true,
    );
    if all.changed || one.changed {
        v.sound_one = one.changed;
    }
    let name = p
        .groups
        .get(g)
        .cloned()
        .unwrap_or_else(|| format!("Group {}", g + 1));

    let group_end = if count > 1 {
        strip_nowrap(
            t,
            [
                prev.el,
                ui::num(t, format!("{}/{count}", g + 1), "00/00"),
                next.el,
                ui::text(t, &name, TextSize::Caption, TextTone::Secondary),
                ui::across(
                    t,
                    [
                        all.el.tip("Edits set every group"),
                        one.el.tip("Edits set this group alone"),
                    ],
                ),
            ],
        )
    } else {
        ui::text(t, &name, TextSize::Caption, TextTone::Secondary)
    };

    let mut edits = Vec::new();
    let mut pass_edit: Option<(usize, Pass)> = None;
    let tint = part_color(g);
    let sound = p.sounds.get(g).cloned().unwrap_or_default();

    let env_col = envelope_column(ui, t, &sound, n, v, tint, &mut edits);
    let filter_amp_col = filter_and_amp_column(
        ui,
        t,
        p,
        &sound,
        n,
        g,
        v,
        tint,
        &mut edits,
        &mut pass_edit,
        out,
    );

    let sound_body = strip(
        t,
        [
            env_col.grow(1.0).shrink(1.0).basis(CONTROL * 16.0).min_w(0),
            filter_amp_col
                .grow(1.0)
                .shrink(1.0)
                .basis(CONTROL * 16.0)
                .min_w(0),
        ],
    )
    .align(Align::Stretch)
    .pad(SPACE);
    let sound_card = ui::section(t, "Sound", group_end, sound_body);

    let (signal_chain, picker_el) = signal_chain_section(ui, t, p, &sound, n, g, state, out);

    // Apply Sound curve/param edits across target group range.
    let range = if v.sound_one { g..g + 1 } else { 0..count };
    if let Some((fi, new_pass)) = pass_edit {
        for target in range.clone() {
            if let Some(f) = p.sounds.get_mut(target).and_then(|s| s.filters.get_mut(fi)) {
                f.pass = new_pass;
            }
        }
    }
    for (param, value) in edits {
        for target in range.clone() {
            if let Some(slot) = p.sounds.get_mut(target).and_then(|s| param.slot(s)) {
                *slot = value;
            }
        }
        out.push(Action::Sound {
            part: n,
            group: v.sound_one.then_some(g),
            param,
            value,
        });
    }

    let mapping_bar = mapping_summary_bar(ui, t, p, n, g, v);
    (vec![sound_card, signal_chain, mapping_bar], picker_el)
}

fn drag(
    ui: &mut Ui,
    id: &str,
    which: usize,
    handles: &[[f64; 2]],
    axis: f64,
    v: &mut View,
) -> Option<(usize, [f64; 2], f64)> {
    let rect = ui.rect(id)?;
    let at = pointer_local(ui, id).map(|(x, y)| (f64::from(x), f64::from(y)));
    let held_now = ui.active(id);
    if held_now
        && v.sound_grab.is_none()
        && let Some((px, py)) = at
        && rect.w > 1.0
        && rect.h > 1.0
    {
        let hit = handles
            .iter()
            .enumerate()
            .map(|(i, h)| {
                (
                    i,
                    (h[0] * f64::from(rect.w) - px).hypot((1.0 - h[1]) * f64::from(rect.h) - py),
                )
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = hit {
            v.sound_grab = Some((which, i, axis));
            if let Some(slot) = v.sound_focus.get_mut(which) {
                *slot = i;
            }
        }
    }
    let held = v.sound_grab.filter(|g| g.0 == which);
    if !held_now {
        v.sound_grab = v.sound_grab.filter(|g| g.0 != which);
    }
    let (_, i, axis) = held?;
    let (px, py) = at?;
    let pad = f64::from(SPACE);
    let nx = ((px - pad) / (f64::from(rect.w) - 2.0 * pad).max(1.0)).clamp(0.0, 1.0);
    let ny = (1.0 - (py - pad) / (f64::from(rect.h) - 2.0 * pad).max(1.0)).clamp(0.0, 1.0);
    Some((i, [nx, ny], axis))
}

#[allow(clippy::too_many_arguments)]
fn curve_graph(
    ui: &Ui,
    id: &str,
    title: &str,
    hint: &str,
    line: &[[f64; 2]],
    handles: &[[f64; 2]],
    focus: usize,
    tint: Color,
    grid_x: &[f32],
    grid_y: &[f32],
    close_to_floor: bool,
) -> El {
    let pts: Vec<(f32, f32)> = line.iter().map(|p| (p[0] as f32, p[1] as f32)).collect();
    let hpts: Vec<(f32, f32)> = handles.iter().map(|p| (p[0] as f32, p[1] as f32)).collect();
    sound_graph(
        ui,
        id,
        GRAPH,
        &pts,
        &hpts,
        focus,
        tint,
        grid_x,
        grid_y,
        close_to_floor,
    )
    .cursor(Cursor::Grab)
    .a11y(a11y_role(format!("{title} graph"), "group", None))
    .tip(hint.to_owned())
}

fn envelope_param_cell(
    ui: &mut Ui,
    t: &Tokens,
    prefix: &str,
    p: Param,
    v: f64,
    edits: &mut Vec<(Param, f64)>,
) -> El {
    let id = format!("{prefix}-{}", p.label());
    let (shown, full) = (p.shown(), p.label());
    match p {
        Param::Sustain => {
            let mut db = sustain_to_db(v);
            let r = ui::param(
                ui,
                t,
                ParamKind::Level,
                &mut ScalarValue::new(id, &mut db, SUSTAIN_FLOOR_DB..=0.0)
                    .label(shown)
                    .description(full)
                    .default(0.0)
                    .unit(" dB")
                    .format(format_sustain_db)
                    .parse(leading_number)
                    .widest_text("-60.0 dB"),
                None,
            );
            if r.changed {
                edits.push((p, db_to_sustain(db)));
            }
            r.el
        }
        Param::Attack | Param::Hold | Param::Decay | Param::Release => {
            let mut ms = v * 1000.0;
            let r = ui::param(
                ui,
                t,
                ParamKind::Box,
                &mut ScalarValue::new(id, &mut ms, 0.0..=10_000.0)
                    .label(shown)
                    .description(full)
                    .default(0.0)
                    .taper(Taper::CubeRoot)
                    .format_with(move |m| p.text(m / 1000.0))
                    .parse(leading_number)
                    .widest_text("10.00 s"),
                None,
            );
            if r.changed {
                edits.push((p, ms / 1000.0));
            }
            r.el
        }
        Param::Hz(_) | Param::Q(_) | Param::Gain(_) => row([]),
    }
}

/// Compact Amp Envelope plot (`Plane::Well`) with a single clean horizontal row of `A | H | D | S | R`
/// fields (`ui::fields`) directly beneath it.
fn envelope_column(
    ui: &mut Ui,
    t: &Tokens,
    s: &Sound,
    n: usize,
    v: &mut View,
    tint: Color,
    edits: &mut Vec<(Param, f64)>,
) -> El {
    let Some(e) = s.envelope else {
        return ui::region(
            t,
            Plane::Panel,
            ui::head(
                t,
                Plane::Panel,
                ui::text(t, "Amp Envelope", TextSize::Caption, TextTone::Secondary),
                ui::text(t, "None", TextSize::Caption, TextTone::Secondary),
            ),
        );
    };
    let id = format!("part-{n}-envelope");
    let span = v
        .sound_grab
        .filter(|g| g.0 == ENVELOPE)
        .map_or_else(|| span(&e), |g| g.2);
    let handles = envelope_handles(&e, span);
    if let Some((i, at, span)) = drag(ui, &id, ENVELOPE, &handles, span, v) {
        edits.extend(envelope_edit(&e, span, i, [at[0] * span, at[1]]));
    }
    let line_pts = envelope_line(&e, span);
    let focus = v.sound_focus.get(ENVELOPE).copied().unwrap_or(0);
    let graph = curve_graph(
        ui,
        &id,
        "Amp Envelope",
        "Drag a handle to shape Attack, Hold, Decay, Sustain, or Release",
        &line_pts,
        &handles,
        focus,
        tint,
        &[],
        &[],
        false,
    );
    let cells = [
        (Param::Attack, e.attack),
        (Param::Hold, e.hold),
        (Param::Decay, e.decay),
        (Param::Sustain, e.sustain),
        (Param::Release, e.release),
    ]
    .into_iter()
    .map(|(p, val)| envelope_param_cell(ui, t, &id, p, val, edits))
    .collect();

    let head = ui::head(
        t,
        Plane::Panel,
        ui::text(t, "Amp Envelope", TextSize::Caption, TextTone::Secondary),
        row([]),
    );
    ui::region(
        t,
        Plane::Panel,
        ui::down(
            t,
            [
                head,
                ui::region(t, Plane::Well, graph),
                ui::fields(t, CONTROL * 3.0, cells),
            ],
        ),
    )
}

/// Filter response curve (when present) + breathable `Filter & Amp` fields (`Cutoff`, `Resonance`,
/// `Filter Type`, `Volume` as `Level`, `Pan` as `Bar`, `Tune` as `Box`).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn filter_and_amp_column(
    ui: &mut Ui,
    t: &Tokens,
    p: &mut Part,
    s: &Sound,
    n: usize,
    g: usize,
    v: &mut View,
    tint: Color,
    edits: &mut Vec<(Param, f64)>,
    pass_edit: &mut Option<(usize, Pass)>,
    out: &mut Vec<Action>,
) -> El {
    let mut rows: Vec<El> = Vec::new();
    let mut field_cells: Vec<El> = Vec::new();
    let mut subtitle = String::new();

    if !s.filters.is_empty() {
        let id = format!("part-{n}-response");
        let handles = response_handles(&s.filters);
        if let Some((i, at, _)) = drag(ui, &id, RESPONSE, &handles, 0., v) {
            edits.extend(response_edit(&s.filters, i, at));
        }
        let line_pts = response(&s.filters);
        let focus = v
            .sound_focus
            .get(RESPONSE)
            .copied()
            .unwrap_or(0)
            .min(s.filters.len().saturating_sub(1));
        if let Some(f) = s.filters.get(focus) {
            subtitle = if s.filters.len() > 1 {
                format!("{} {}/{}", kind(f), focus + 1, s.filters.len())
            } else {
                kind(f)
            };
        }
        let gx = [
            AxisScale::AUDIO.place(100.) as f32,
            AxisScale::AUDIO.place(1000.) as f32,
            AxisScale::AUDIO.place(10_000.) as f32,
        ];
        let gy = [
            LEVEL.place_in(-24.) as f32,
            LEVEL.place_in(-12.) as f32,
            LEVEL.place_in(0.) as f32,
            LEVEL.place_in(12.) as f32,
        ];
        let graph = curve_graph(
            ui,
            &id,
            "Filter",
            "Drag a handle: across for frequency, up for gain or resonance",
            &line_pts,
            &handles,
            focus,
            tint,
            &gx,
            &gy,
            true,
        );
        rows.push(ui::region(t, Plane::Well, graph));

        if let Some(f) = s.filters.get(focus) {
            let mut hz = f.hz;
            let hz_r = ui::param(
                ui,
                t,
                ParamKind::Box,
                &mut ScalarValue::new(format!("{id}-Frequency"), &mut hz, 20.0..=20_000.0)
                    .label("Cutoff")
                    .description("Frequency")
                    .default(1000.0)
                    .taper(Taper::Log)
                    .format_with(|x| Param::Hz(0).text(x))
                    .parse(leading_number)
                    .widest_text("20.00 kHz"),
                None,
            );
            if hz_r.changed {
                edits.push((Param::Hz(focus), hz));
            }
            field_cells.push(hz_r.el);

            let mut q = f.q;
            let q_r = ui::param(
                ui,
                t,
                ParamKind::Box,
                &mut ScalarValue::new(format!("{id}-Q"), &mut q, 0.3..=30.0)
                    .label("Resonance")
                    .description("Q")
                    .default(0.7)
                    .taper(Taper::Log)
                    .format_with(|x| Param::Q(0).text(x))
                    .widest_text("30.00"),
                None,
            );
            if q_r.changed {
                edits.push((Param::Q(focus), q));
            }
            field_cells.push(q_r.el);

            if is_band(f) {
                let mut db = f.gain_db;
                let g_r = ui::param(
                    ui,
                    t,
                    ParamKind::Bar,
                    &mut ScalarValue::new(format!("{id}-Gain"), &mut db, -24.0..=18.0)
                        .label("Gain")
                        .description("Band Gain")
                        .default(0.0)
                        .bipolar(true)
                        .unit(" dB")
                        .format_with(|x| Param::Gain(0).text(x))
                        .widest_text("-24.0 dB"),
                    None,
                );
                if g_r.changed {
                    edits.push((Param::Gain(focus), db));
                }
                field_cells.push(g_r.el);
            }

            let labels: Vec<&str> = PASS_OPTIONS.iter().map(|&(name, _)| name).collect();
            let mut pass_idx = PASS_OPTIONS
                .iter()
                .position(|&(_, pass)| pass == f.pass)
                .unwrap_or(0);
            let pick = ui::pick(
                ui,
                t,
                &format!("part-{n}-play-filter-type"),
                "Filter Type",
                &mut pass_idx,
                &labels,
            );
            if pick.changed
                && let Some(&(_, next_pass)) = PASS_OPTIONS.get(pass_idx)
            {
                *pass_edit = Some((focus, next_pass));
            }
            field_cells.push(pick.el);
        }
    }

    // Amp: Volume (`ParamKind::Level`), Pan (`ParamKind::Bar`), Tune (`ParamKind::Box`)
    let group_mix = p
        .editor
        .as_ref()
        .and_then(|ed| ed.groups.iter().find(|grp| grp.index == g))
        .map(|grp| {
            (
                f64::from(grp.volume_db),
                f64::from(grp.pan),
                f64::from(grp.tune_semitones),
            )
        });
    let (mut vol, mut pan, mut tune) = group_mix.unwrap_or((p.volume, p.pan, p.tune));

    let vol_r = ui::param(
        ui,
        t,
        ParamKind::Level,
        &mut ScalarValue::new(format!("part-{n}-play-vol"), &mut vol, -60.0..=12.0)
            .label("Volume")
            .default(0.0)
            .unit(" dB")
            .format(|v| format!("{v:+.1} dB"))
            .widest_text("-60.0 dB"),
        None,
    );
    let pan_r = ui::param(
        ui,
        t,
        ParamKind::Bar,
        &mut ScalarValue::new(format!("part-{n}-play-pan"), &mut pan, -1.0..=1.0)
            .label("Pan")
            .default(0.0)
            .bipolar(true)
            .format(format_pan)
            .no_parse()
            .widest_text("L100"),
        None,
    );
    let tune_r = ui::param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(format!("part-{n}-play-tune"), &mut tune, -24.0..=24.0)
            .label("Tune")
            .default(0.0)
            .unit(" st")
            .format(|v| format!("{v:+.1} st"))
            .widest_text("-24.0 st"),
        None,
    );

    if vol_r.changed || pan_r.changed || tune_r.changed {
        if group_mix.is_some() {
            if let Some(ed) = p.editor.as_mut()
                && let Some(grp) = ed.groups.iter_mut().find(|grp| grp.index == g)
            {
                grp.volume_db = vol as f32;
                grp.pan = pan as f32;
                grp.tune_semitones = tune as f32;
            }
            out.push(Action::Edit {
                part: n,
                tx_id: group_mix_tx_id(n, g),
                op: EditOp::SetGroupGainPanTune {
                    group: g,
                    volume_db: vol as f32,
                    pan: pan as f32,
                    tune_semitones: tune as f32,
                },
            });
        } else {
            if vol_r.changed {
                p.volume = vol;
                out.push(Action::Volume(n, vol));
            }
            if pan_r.changed {
                p.pan = pan;
                out.push(Action::Pan(n, pan));
            }
            if tune_r.changed {
                p.tune = tune;
                out.push(Action::Tune(n, tune));
            }
        }
    }

    let amp_cells = vec![vol_r.el, pan_r.el, tune_r.el];

    let head = ui::head(
        t,
        Plane::Panel,
        ui::text(t, "Filter & Amp", TextSize::Caption, TextTone::Secondary),
        ui::text(t, subtitle, TextSize::Caption, TextTone::Secondary),
    );
    let mut stack_rows = vec![head];
    stack_rows.extend(rows);
    if !field_cells.is_empty() {
        stack_rows.push(ui::fields(t, CONTROL * 5.0, field_cells));
    }
    stack_rows.push(ui::fields(t, CONTROL * 5.0, amp_cells));
    ui::region(t, Plane::Panel, ui::down(t, stack_rows))
}

fn kind(f: &Filter) -> String {
    let pass = match f.pass {
        Pass::Low => "Low-pass",
        Pass::High => "High-pass",
        Pass::Band => "Band-pass",
        Pass::Notch => "Notch",
        Pass::Peak => return "Bell".into(),
        Pass::LowShelf => return "Low shelf".into(),
        Pass::HighShelf => return "High shelf".into(),
    };
    format!("{pass} {}-pole", f.poles.max(1))
}

/// Compact 1-line Mapping / Zone summary (`24 zones · C2–C6 · 4 groups` + `Open Map` action).
fn mapping_summary_bar(
    ui: &mut Ui,
    t: &Tokens,
    p: &mut Part,
    n: usize,
    g: usize,
    v: &mut View,
) -> El {
    let boxes: Vec<ZoneBox> = if let Some(ed) = p.editor.as_ref()
        && !ed.zones.is_empty()
    {
        ed.zones
            .iter()
            .map(|z| ZoneBox {
                index: z.index,
                key_lo: z.key_lo,
                key_hi: z.key_hi,
                vel_lo: z.vel_lo,
                vel_hi: z.vel_hi,
            })
            .collect()
    } else {
        p.zones
            .iter()
            .enumerate()
            .map(|(i, z)| ZoneBox {
                index: i,
                key_lo: z.keys.0,
                key_hi: z.keys.1,
                vel_lo: z.velocities.0,
                vel_hi: z.velocities.1,
            })
            .collect()
    };

    let group_count = p
        .editor
        .as_ref()
        .map_or(p.groups.len(), |ed| ed.groups.len())
        .max(p.sounds.len());
    let lo = boxes.iter().map(|b| b.key_lo).min();
    let hi = boxes.iter().map(|b| b.key_hi).max();
    let range_text = lo.zip(hi).map_or_else(
        || "No range".to_owned(),
        |(lo, hi)| format!("{}\u{2013}{}", note_name(lo), note_name(hi)),
    );
    let summary = format!(
        "{} {} \u{b7} {range_text} \u{b7} {group_count} {}",
        boxes.len(),
        if boxes.len() == 1 { "zone" } else { "zones" },
        if group_count == 1 { "group" } else { "groups" },
    );

    let open_map = ui::press(
        ui,
        t,
        format!("part-{n}-play-open-map"),
        None,
        "Open Map",
        PressTone::Quiet,
    );
    if open_map.changed {
        p.tab = PartTab::Editor;
        v.editor_selection.scope = EditScope::Group {
            part: u8::try_from(n).unwrap_or(0),
            group: g,
        };
        v.editor_selection.pillar = EditorPillar::Components;
    }

    ui::head(
        t,
        Plane::Panel,
        strip_nowrap(
            t,
            [
                ui::text(t, "Mapping", TextSize::Caption, TextTone::Secondary),
                ui::text(t, summary, TextSize::Caption, TextTone::Primary),
            ],
        ),
        open_map.el,
    )
    .id(format!("part-{n}-play-mapping-bar"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_land_on_the_curves_and_a_drag_reads_back_its_value() {
        let e = Envelope {
            attack: 0.1,
            hold: 0.,
            decay: 0.5,
            sustain: 0.5,
            release: 0.4,
        };
        let span = span(&e);
        let hs = envelope_handles(&e, span);
        let decay = hs.get(2).copied().unwrap_or_default();
        assert_eq!(decay[1], 0.5);
        let back = envelope_edit(&e, span, 2, [decay[0] * span, decay[1]]);
        assert!(
            back.iter()
                .any(|&(p, v)| p == Param::Decay && (v - 0.5).abs() < 1e-9)
        );
        let release = hs.get(3).copied().unwrap_or_default();
        let back = envelope_edit(&e, span, 3, [release[0] * span, 0.]);
        assert!(
            back.iter()
                .any(|&(p, v)| p == Param::Release && (v - 0.4).abs() < 1e-9)
        );

        let lp = Filter {
            pass: Pass::Low,
            hz: 1000.,
            q: std::f64::consts::FRAC_1_SQRT_2,
            gain_db: 0.,
            poles: 4,
        };
        let db = |f: &Filter, hz| 20. * gain(f, hz).log10();
        assert!(db(&lp, 50.).abs() < 0.1);
        assert!((db(&lp, 1000.) + 6.).abs() < 0.2);
        assert!((db(&lp, 8000.) - db(&lp, 4000.) + 24.).abs() < 1.);
        let bell = Filter {
            pass: Pass::Peak,
            hz: 2000.,
            q: 1.,
            gain_db: 6.,
            poles: 0,
        };
        assert!((db(&bell, 2000.) - 6.).abs() < 1e-9);
        let h = response_handles(&[lp, bell]);
        let back = response_edit(&[lp, bell], 1, h.get(1).copied().unwrap_or_default());
        assert!(
            back.iter()
                .any(|&(p, v)| p == Param::Hz(1) && (v - 2000.).abs() < 1e-6)
        );
        assert!(
            back.iter()
                .any(|&(p, v)| p == Param::Gain(1) && (v - 6.).abs() < 1e-9)
        );
    }

    #[test]
    fn play_stage_renders_keyswitches_macros_and_searchable_effect_picker() {
        use kontra_protocol::edit::{EditorMacro, EditorSnapshot};
        use morf::prelude::{
            Button, Buttons, Input, Key, KeyPress, Mods, PointerInput, Size, Vec2,
        };

        let mut part = Part {
            name: "Dolce Strings".into(),
            library: "Audio Imperia Dolce".into(),
            articulations: vec![
                ("Sustained".into(), Some(24)),
                ("Spiccato".into(), Some(26)),
            ],
            groups: vec!["1st Violins".into()],
            sounds: vec![Sound {
                envelope: Some(Envelope {
                    attack: 0.04,
                    hold: 0.01,
                    decay: 0.35,
                    sustain: 0.75,
                    release: 0.5,
                }),
                effects: vec!["LP Filter".into()],
                ..Sound::default()
            }],
            editor: Some(EditorSnapshot {
                macros: vec![EditorMacro {
                    index: 0,
                    name: "Dynamics".into(),
                    value: 0.72,
                    default_value: 0.5,
                    ..EditorMacro::default()
                }],
                ..EditorSnapshot::default()
            }),
            ..Part::default()
        };

        let mut ui = crate::ui();
        let mut v = View::default();
        let size = Size::new(1024.0, 760.0);
        let mut out = Vec::new();
        for _ in 0..3 {
            out.clear();
            ui.begin_frame(Input::default(), size, 1.0 / 60.0);
            let el = view(&mut ui, &mut part, 0, &mut v, &mut out);
            ui.end_frame(el);
        }

        // Old hardcoded quick-add buttons are gone; unified `+` button is live.
        assert!(ui.rect("part-0-stage-bar").is_none());
        assert!(ui.rect("part-0-stage-add-fx-filter").is_none());
        assert!(ui.rect("part-0-art-1").is_some());
        assert!(ui.rect("part-0-stage-macro-0").is_some());
        assert!(ui.rect("part-0-play-fx-add").is_some());

        // Clicking keyswitch 1 selects articulation 1
        let ks_rect = ui.rect("part-0-art-1").expect("keyswitch 1 rect");
        let ks_pt = Vec2::new(ks_rect.x + ks_rect.w * 0.5, ks_rect.y + ks_rect.h * 0.5);
        let mut ks_acts = Vec::new();
        for (down, pressed, released) in [
            (Buttons::PRIMARY, Some(Button::Primary), None),
            (Buttons::default(), None, Some(Button::Primary)),
        ] {
            ui.begin_frame(
                Input {
                    pointer: PointerInput {
                        pos: Some(ks_pt),
                        down,
                        pressed,
                        released,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                size,
                1.0 / 60.0,
            );
            let el = view(&mut ui, &mut part, 0, &mut v, &mut ks_acts);
            ui.end_frame(el);
        }
        assert!(
            ks_acts.contains(&Action::Articulation(0, 1)),
            "clicking keyswitch pill must emit Action::Articulation(0, 1)"
        );

        // Clicking `+` opens the searchable effect picker, typing "reverb" + Enter emits InsertEffect
        let add_rect = ui.rect("part-0-play-fx-add").expect("add fx button");
        let add_pt = Vec2::new(add_rect.x + add_rect.w * 0.5, add_rect.y + add_rect.h * 0.5);
        let mut fx_acts = Vec::new();
        for (down, pressed, released) in [
            (Buttons::PRIMARY, Some(Button::Primary), None),
            (Buttons::default(), None, Some(Button::Primary)),
        ] {
            ui.begin_frame(
                Input {
                    pointer: PointerInput {
                        pos: Some(add_pt),
                        down,
                        pressed,
                        released,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                size,
                1.0 / 60.0,
            );
            let el = view(&mut ui, &mut part, 0, &mut v, &mut fx_acts);
            ui.end_frame(el);
        }
        // Frame to settle popup + focus search entry, then type and press Enter
        for input in [
            Input::default(),
            Input {
                text: "reverb".into(),
                ..Default::default()
            },
            Input {
                keys: vec![KeyPress {
                    key: Key::Enter,
                    mods: Mods::default(),
                }],
                ..Default::default()
            },
        ] {
            ui.begin_frame(input, size, 1.0 / 60.0);
            let el = view(&mut ui, &mut part, 0, &mut v, &mut fx_acts);
            ui.end_frame(el);
        }
        assert!(
            fx_acts.iter().any(|a| matches!(
                a,
                Action::Edit {
                    part: 0,
                    op: EditOp::InsertEffect { effect_kind, slot: 0, .. },
                    ..
                } if effect_kind.to_ascii_lowercase().contains("reverb")
            )),
            "searchable effect picker must emit EditOp::InsertEffect for Reverb: {fx_acts:?}"
        );
    }
}
