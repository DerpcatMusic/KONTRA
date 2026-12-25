//! A part's `Play` stage on `Plane::Stage`: `Keyswitches`, `Macros`, `Envelope`, `Filter`,
//! `Effects`, `Zones`, and `Info` modules on `Plane::Panel` separated by crisp 1 px seams, with
//! vertical left `ui::rail` param-box rails beside `Plane::Well` curves and a `Plane::Well`
//! zones canvas.

use std::collections::BTreeSet;

use kontra_design::ui::{self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{
    CONTROL, HAIR, Icon, KnobSize, SPACE, ZoneBox, a11y_role, mapping_grid, part_color,
    pointer_local, sound_graph,
};
use kontra_protocol::edit::{EditOp, EditScope, EditorRack};
use morf::prelude::*;
use morf_kit::container::strip_nowrap;
use morf_kit::{AxisScale, ScalarValue, Taper, Tokens, Tone, dot};

use super::editor::{columns, grid};
use super::part::articulations;
use super::{Action, Part, View};
use crate::keyboard::note_name;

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

/// Graph height: the five boxes of the envelope's rail, each with its hairline.
const GRAPH: f32 = (CONTROL + HAIR) * 5.;

const ENVELOPE: usize = 0;
const RESPONSE: usize = 1;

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

    /// What a rail beside the graph calls it: the stages by their letter, the rest in full.
    fn shown(self) -> &'static str {
        match self {
            Self::Attack => "A",
            Self::Hold => "H",
            Self::Decay => "D",
            Self::Sustain => "S",
            Self::Release => "R",
            Self::Hz(_) | Self::Q(_) | Self::Gain(_) => self.label(),
        }
    }

    fn text(self, v: f64) -> String {
        match self {
            Self::Sustain => format!("{:.0}%", v * 100.),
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

/// The most macros that get a machined dial; the rest are bars.
const DIALS: usize = 8;

fn dial_row(t: &Tokens, dials: impl IntoIterator<Item = El>) -> El {
    let shares = dials
        .into_iter()
        .map(|d| row![d].justify(Justify::Center).flex(1.0).min_w(0));
    row(shares)
        .align(Align::Center)
        .pad((t.space.s, t.space.s))
        .shrink(0)
}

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
    let mut rows = vec![ui::head(
        t,
        Plane::Panel,
        ui::text(t, "Macros", TextSize::Caption, TextTone::Secondary),
        row([]),
    )];
    let mut dial_rows = Vec::new();
    let mut dials = dials.into_iter().peekable();
    while dials.peek().is_some() {
        dial_rows.push(dial_row(t, dials.by_ref().take(DIALS / 2)));
    }
    if !dial_rows.is_empty() {
        rows.push(col(dial_rows).align(Align::Stretch).shrink(0));
    }
    if !bars.is_empty() {
        rows.push(grid(t, bars, 2));
    }
    Some(ui::region(t, Plane::Panel, ui::down(t, rows)))
}

/// The effects this group plays through, and quick inserts.
fn effects_panel(
    ui: &mut Ui,
    t: &Tokens,
    p: &Part,
    s: &Sound,
    n: usize,
    g: usize,
    out: &mut Vec<Action>,
) -> El {
    let cell = |kind: &str, rack: &str, bypassed: bool| {
        strip_nowrap(
            t,
            [
                dot(
                    t,
                    if bypassed {
                        Tone::Hairline
                    } else {
                        Tone::Success
                    },
                ),
                ui::text(
                    t,
                    kind,
                    TextSize::Caption,
                    if bypassed {
                        TextTone::Secondary
                    } else {
                        TextTone::Primary
                    },
                ),
                spacer(),
                ui::text(t, rack, TextSize::Caption, TextTone::Secondary).shrink(0),
            ],
        )
        .pad((SPACE, 0.))
    };
    let mut cells: Vec<El> = Vec::new();
    let mut next_slot: u8 = 0;
    let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    for fx in p.editor.iter().flat_map(|ed| &ed.effects) {
        if fx.empty || fx.kind.is_empty() {
            continue;
        }
        let rack = match fx.rack {
            EditorRack::Group(of) if of == g => {
                next_slot = next_slot.max(fx.slot.saturating_add(1));
                "Group"
            }
            EditorRack::Group(_) => continue,
            EditorRack::Inserts => "Insert",
            EditorRack::Sends => "Send",
            EditorRack::Main => "Main",
            EditorRack::Bus(_) => "Bus",
        };
        if seen.insert((fx.kind.as_str(), rack)) {
            cells.push(cell(&fx.kind, rack, fx.bypassed));
        }
    }
    if cells.is_empty() {
        next_slot = u8::try_from(s.effects.len()).unwrap_or(u8::MAX);
        cells.extend(s.effects.iter().map(|kind| cell(kind, "Group", false)));
    }

    let scope = EditScope::Group {
        part: u8::try_from(n).unwrap_or(0),
        group: g,
    };
    let quick = [
        ("filter", "+ Filter", "LP Filter"),
        ("eq", "+ EQ", "Solid EQ"),
        ("reverb", "+ Reverb", "Convolution Reverb"),
    ]
    .map(|(slug, name, kind)| {
        let btn = ui::press(
            ui,
            t,
            format!("part-{n}-stage-add-fx-{slug}"),
            None,
            name,
            PressTone::Quiet,
        );
        if btn.changed {
            out.push(Action::Edit {
                part: n,
                tx_id: 0,
                op: EditOp::InsertEffect {
                    scope,
                    slot: next_slot.min(7),
                    effect_kind: kind.to_owned(),
                },
            });
        }
        btn.el
    });
    let head = ui::head(
        t,
        Plane::Panel,
        ui::text(t, "Effects", TextSize::Caption, TextTone::Secondary),
        ui::across(t, quick),
    );
    let mut sections = vec![head];
    if !cells.is_empty() {
        sections.push(grid(t, cells, 3));
    }
    ui::region(t, Plane::Panel, ui::down(t, sections))
}

pub(super) fn view(ui: &mut Ui, p: &mut Part, n: usize, v: &mut View, out: &mut Vec<Action>) -> El {
    let t = kontra_design::kit();
    let keys = (!p.articulations.is_empty()).then(|| articulations(ui, &t, p, n, v, out));
    let macros = macro_performance_deck(ui, &t, p, n, out);
    let perform: Vec<El> = keys.into_iter().chain(macros).collect();
    let mut bands: Vec<El> = Vec::new();
    if !perform.is_empty() {
        bands.push(columns(&t, perform));
    }
    if !p.sounds.is_empty() {
        bands.extend(group_sound(ui, &t, p, n, v, out));
    }
    if !p.info.is_empty() {
        let facts = p
            .info
            .iter()
            .map(|(name, value)| {
                strip_nowrap(
                    &t,
                    [
                        ui::text(&t, name, TextSize::Caption, TextTone::Secondary).shrink(0),
                        spacer(),
                        ui::text(&t, value, TextSize::Caption, TextTone::Secondary)
                            .tip(value.clone()),
                    ],
                )
                .pad((SPACE, 0.0))
                .h(CONTROL)
            })
            .collect();
        let info_panel = ui::region(
            &t,
            Plane::Panel,
            ui::down(
                &t,
                [
                    ui::head(
                        &t,
                        Plane::Panel,
                        ui::text(&t, "Info", TextSize::Caption, TextTone::Secondary),
                        row([]),
                    ),
                    grid(&t, facts, 2),
                ],
            ),
        );
        bands.push(info_panel);
    }
    ui::region(&t, Plane::Stage, ui::down(&t, bands)).w(Len::Pct(100.))
}

/// The picked group's envelope, filter, effects and zones.
fn group_sound(
    ui: &mut Ui,
    t: &Tokens,
    p: &mut Part,
    n: usize,
    v: &mut View,
    out: &mut Vec<Action>,
) -> Vec<El> {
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
    let group_line = ui::head(
        t,
        Plane::Panel,
        strip_nowrap(
            t,
            [
                prev.el,
                ui::num(t, format!("{}/{count}", g + 1), "00/00"),
                next.el,
                ui::text(t, name, TextSize::Body, TextTone::Primary),
            ],
        ),
        ui::across(
            t,
            [
                all.el.tip("Edits set every group"),
                one.el.tip("Edits set this group alone"),
            ],
        ),
    );

    let mut edits = Vec::new();
    let tint = part_color(g);
    let sound = p.sounds.get(g).cloned().unwrap_or_default();
    let envelope = envelope_panel(ui, t, &sound, n, v, tint, &mut edits);
    let mut graphs = vec![envelope];
    if !sound.filters.is_empty() {
        graphs.push(response_panel(ui, t, &sound, n, v, tint, &mut edits));
    }
    let effects = effects_panel(ui, t, p, &sound, n, g, out);
    let range = if v.sound_one { g..g + 1 } else { 0..count };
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

    let (note, map) = zones(ui, p, g, tint);
    let zones_panel = ui::region(
        t,
        Plane::Panel,
        ui::down(
            t,
            [
                ui::head(
                    t,
                    Plane::Panel,
                    ui::text(t, "Zones", TextSize::Caption, TextTone::Secondary),
                    ui::num(t, note, "000  C-2-G8"),
                ),
                ui::region(t, Plane::Well, map),
            ],
        ),
    );

    vec![group_line, columns(t, graphs), effects, zones_panel]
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

/// The vertical left rail of `ParamKind::Box` controls for `cells`, edits pushed to `edits`.
fn param_boxes(
    ui: &mut Ui,
    t: &Tokens,
    prefix: &str,
    cells: Vec<(Param, f64)>,
    edits: &mut Vec<(Param, f64)>,
) -> (f32, El) {
    let named = cells.iter().any(|(p, _)| p.shown().len() > 1);
    let boxes: Vec<El> = cells
        .into_iter()
        .map(|(p, v)| {
            let id = format!("{prefix}-{}", p.label());
            let (shown, full) = (p.shown(), p.label());
            match p {
                Param::Sustain => {
                    let mut val = v;
                    let r = ui::param(
                        ui,
                        t,
                        ParamKind::Box,
                        &mut ScalarValue::new(id, &mut val, 0.0..=1.0)
                            .label(shown)
                            .description(full)
                            .default(1.0)
                            .format_with(move |x| p.text(x))
                            .parse(|s| leading_number(s).map(|n| n / 100.0))
                            .widest_text("100%"),
                        None,
                    );
                    if r.changed {
                        edits.push((p, val));
                    }
                    r.el
                }
                Param::Gain(_) => {
                    let mut val = v;
                    let r = ui::param(
                        ui,
                        t,
                        ParamKind::Box,
                        &mut ScalarValue::new(id, &mut val, -24.0..=18.0)
                            .label(shown)
                            .description(full)
                            .default(0.0)
                            .unit(" dB")
                            .format_with(move |x| p.text(x))
                            .widest_text("-24.0 dB"),
                        None,
                    );
                    if r.changed {
                        edits.push((p, val));
                    }
                    r.el
                }
                Param::Q(_) => {
                    let mut val = v;
                    let r = ui::param(
                        ui,
                        t,
                        ParamKind::Box,
                        &mut ScalarValue::new(id, &mut val, 0.3..=30.0)
                            .label(shown)
                            .description(full)
                            .default(0.7)
                            .taper(Taper::Log)
                            .format_with(move |x| p.text(x))
                            .widest_text("30.00"),
                        None,
                    );
                    if r.changed {
                        edits.push((p, val));
                    }
                    r.el
                }
                Param::Hz(_) => {
                    let mut val = v;
                    let r = ui::param(
                        ui,
                        t,
                        ParamKind::Box,
                        &mut ScalarValue::new(id, &mut val, 20.0..=20_000.0)
                            .label(shown)
                            .description(full)
                            .default(1000.0)
                            .taper(Taper::Log)
                            .format_with(move |x| p.text(x))
                            .parse(leading_number)
                            .widest_text("20.00 kHz"),
                        None,
                    );
                    if r.changed {
                        edits.push((p, val));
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
            }
        })
        .collect();
    let width = if named { CONTROL * 6.0 } else { CONTROL * 4.5 };
    (width, ui::down(t, boxes))
}

fn envelope_panel(
    ui: &mut Ui,
    t: &Tokens,
    s: &Sound,
    n: usize,
    v: &mut View,
    tint: Color,
    edits: &mut Vec<(Param, f64)>,
) -> El {
    let Some(e) = s.envelope else {
        return ui::head(
            t,
            Plane::Panel,
            ui::text(t, "Envelope", TextSize::Caption, TextTone::Secondary),
            ui::text(t, "None", TextSize::Caption, TextTone::Secondary),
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
        "Envelope",
        "Drag a handle",
        &line_pts,
        &handles,
        focus,
        tint,
        &[],
        &[],
        false,
    );
    let cells = vec![
        (Param::Attack, e.attack),
        (Param::Hold, e.hold),
        (Param::Decay, e.decay),
        (Param::Sustain, e.sustain),
        (Param::Release, e.release),
    ];
    let (rail_w, rail_boxes) = param_boxes(ui, t, &id, cells, edits);
    let head = ui::head(
        t,
        Plane::Panel,
        ui::text(t, "Envelope", TextSize::Caption, TextTone::Secondary),
        row([]),
    );
    ui::region(
        t,
        Plane::Panel,
        ui::down(t, [head, ui::rail(t, rail_w, rail_boxes, graph)]),
    )
}

#[allow(clippy::too_many_arguments)]
fn response_panel(
    ui: &mut Ui,
    t: &Tokens,
    s: &Sound,
    n: usize,
    v: &mut View,
    tint: Color,
    edits: &mut Vec<(Param, f64)>,
) -> El {
    let id = format!("part-{n}-response");
    let handles = response_handles(&s.filters);
    if let Some((i, at, _)) = drag(ui, &id, RESPONSE, &handles, 0., v) {
        edits.extend(response_edit(&s.filters, i, at));
    }
    let line_pts = response(&s.filters);
    let focus = v.sound_focus.get(RESPONSE).copied().unwrap_or(0);
    let shown = match s.filters.get(focus) {
        Some(f) if is_band(f) => vec![
            (Param::Hz(focus), f.hz),
            (Param::Gain(focus), f.gain_db),
            (Param::Q(focus), f.q),
        ],
        Some(f) => vec![(Param::Hz(focus), f.hz), (Param::Q(focus), f.q)],
        None => Vec::new(),
    };
    let what = s.filters.get(focus).map_or_else(String::new, |f| {
        format!("{} {}/{}", kind(f), focus + 1, s.filters.len())
    });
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
    let (rail_w, rail_boxes) = param_boxes(ui, t, &id, shown, edits);
    let head = ui::head(
        t,
        Plane::Panel,
        ui::text(t, "Filter", TextSize::Caption, TextTone::Secondary),
        ui::text(t, what, TextSize::Caption, TextTone::Secondary),
    );
    ui::region(
        t,
        Plane::Panel,
        ui::down(t, [head, ui::rail(t, rail_w, rail_boxes, graph)]),
    )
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

/// The group's key and velocity map, and the keys it spans.
fn zones(ui: &mut Ui, p: &Part, g: usize, tint: Color) -> (String, El) {
    let boxes: Vec<ZoneBox> = if let Some(ed) = p.editor.as_ref()
        && !ed.zones.is_empty()
    {
        let group_boxes: Vec<ZoneBox> = ed
            .zones
            .iter()
            .filter(|z| z.group == g)
            .map(|z| ZoneBox {
                index: z.index,
                key_lo: z.key_lo,
                key_hi: z.key_hi,
                vel_lo: z.vel_lo,
                vel_hi: z.vel_hi,
            })
            .collect();
        if group_boxes.is_empty() {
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
            group_boxes
        }
    } else {
        p.zones
            .iter()
            .enumerate()
            .filter(|(_, z)| z.group == g)
            .map(|(i, z)| ZoneBox {
                index: i,
                key_lo: z.keys.0,
                key_hi: z.keys.1,
                vel_lo: z.velocities.0,
                vel_hi: z.velocities.1,
            })
            .collect()
    };
    let (map, _) = mapping_grid(
        ui,
        &format!("sound-zones-{g}"),
        &boxes,
        None,
        tint,
        CONTROL * 4.,
    );
    let lo = boxes.iter().map(|b| b.key_lo).min();
    let hi = boxes.iter().map(|b| b.key_hi).max();
    let note = lo.zip(hi).map_or_else(
        || "0".to_owned(),
        |(lo, hi)| format!("{}  {}-{}", boxes.len(), note_name(lo), note_name(hi)),
    );
    (note, map)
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
    fn koda_performance_stage_renders_keyswitches_macros_and_quick_fx_insert() {
        use kontra_protocol::edit::{EditorMacro, EditorSnapshot};
        use morf::prelude::{Button, Buttons, Input, PointerInput, Size, Vec2};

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

        // The rack's part header carries the name and mix; the stage does not repeat them.
        assert!(ui.rect("part-0-stage-bar").is_none());
        assert!(ui.rect("part-0-art-1").is_some());
        assert!(ui.rect("part-0-stage-macro-0").is_some());
        assert!(ui.rect("part-0-stage-add-fx-filter").is_some());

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
            "clicking keyswitch card must emit Action::Articulation(0, 1)"
        );

        // Clicking + Filter emits real EditOp::InsertEffect
        let fx_rect = ui
            .rect("part-0-stage-add-fx-filter")
            .expect("quick filter rect");
        let fx_pt = Vec2::new(fx_rect.x + fx_rect.w * 0.5, fx_rect.y + fx_rect.h * 0.5);
        let mut fx_acts = Vec::new();
        for (down, pressed, released) in [
            (Buttons::PRIMARY, Some(Button::Primary), None),
            (Buttons::default(), None, Some(Button::Primary)),
        ] {
            ui.begin_frame(
                Input {
                    pointer: PointerInput {
                        pos: Some(fx_pt),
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
        assert!(
            fx_acts.iter().any(|a| matches!(
                a,
                Action::Edit {
                    part: 0,
                    op: EditOp::InsertEffect { effect_kind, .. },
                    ..
                } if effect_kind == "LP Filter"
            )),
            "clicking + Filter must emit EditOp::InsertEffect"
        );
    }
}
