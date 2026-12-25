//! A part's sound: a group's amplitude envelope and filter/EQ response with
//! draggable handles, plus its zones, modulation, and effects below.

use kontra_design::{ZoneBox, a11y_role, mapping_grid, pointer_local, sound_graph};
use morf::prelude::*;
use morf_kit::AxisScale;

use super::{Action, Part, View};
use crate::keyboard::note_name;
use crate::kit::{
    self, Icon, dim, dim_body, hhair, hstrip, htight, icon_button, latch, section, txt, vgroup,
    vhair, vtight,
};
use crate::theme::{CONTROL, SPACE, TEXT, part_color};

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

/// What shows under the graphs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lower {
    #[default]
    Zones,
    Modulation,
    Effects,
}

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

    fn text(self, v: f64) -> String {
        match self {
            Self::Sustain => format!("{:.0} %", v * 100.),
            Self::Hz(_) if v >= 1000. => format!("{:.2} kHz", v / 1000.),
            Self::Hz(_) => format!("{v:.0} Hz"),
            Self::Q(_) => format!("{v:.2}"),
            Self::Gain(_) => format!("{v:+.1} dB"),
            _ if v >= 1. => format!("{v:.2} s"),
            _ => format!("{:.0} ms", v * 1000.),
        }
    }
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

pub(super) fn view(ui: &mut Ui, p: &mut Part, n: usize, v: &mut View, out: &mut Vec<Action>) -> El {
    if p.sounds.is_empty() {
        return vgroup([
            section("Sound"),
            dim_body("This instrument has no groups to edit."),
        ])
        .align(Align::Start)
        .pad(SPACE);
    }
    let count = p.sounds.len();
    let g = v.sound_group.min(count - 1);
    let prev = icon_button(
        ui,
        format!("part-{n}-sound-prev"),
        Icon::Left,
        "Previous group",
        false,
    );
    let next = icon_button(
        ui,
        format!("part-{n}-sound-next"),
        Icon::Right,
        "Next group",
        false,
    );
    let g = if prev.changed {
        (g + count - 1) % count
    } else if next.changed {
        (g + 1) % count
    } else {
        g
    };
    v.sound_group = g;
    let all = latch(
        ui,
        format!("part-{n}-sound-all"),
        "All groups",
        "Edits set every group",
        !v.sound_one,
    );
    let one = latch(
        ui,
        format!("part-{n}-sound-one"),
        "This group",
        "Edits set this group alone",
        v.sound_one,
    );
    if all.changed || one.changed {
        v.sound_one = one.changed;
    }
    let name = p
        .groups
        .get(g)
        .cloned()
        .unwrap_or_else(|| format!("Group {}", g + 1));
    let toolbar = kit::strip(vec![
        htight([prev.el, txt(name).lines(1).min_w(0).w(TEXT * 14.), next.el]),
        hhair([all.el, one.el]),
        spacer(),
        dim(format!("Group {} of {count}", g + 1)),
    ]);

    let mut edits = Vec::new();
    let tint = part_color(g);
    let sound = p.sounds.get(g).cloned().unwrap_or_default();
    let envelope = envelope_panel(ui, &sound, n, v, tint, &mut edits);
    let response = response_panel(ui, &sound, n, v, tint, &mut edits);
    let range = if v.sound_one { g..g + 1 } else { 0..count };
    for (param, value) in edits {
        for t in range.clone() {
            if let Some(slot) = p.sounds.get_mut(t).and_then(|s| param.slot(s)) {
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
    vgroup([
        toolbar,
        hstrip([envelope.flex(1).min_w(0), response.flex(1).min_w(0)]).align(Align::Start),
        lower(ui, p, n, g, v, tint),
    ])
    .w(Len::Pct(100.))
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
        TEXT * 14.0,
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

fn readouts(cells: Vec<(Param, f64)>) -> El {
    hstrip(cells.into_iter().map(|(p, v)| {
        vhair([section(p.label()), txt(p.text(v)).reserve("00.00 kHz")]).align(Align::Start)
    }))
}

fn envelope_panel(
    ui: &mut Ui,
    s: &Sound,
    n: usize,
    v: &mut View,
    tint: Color,
    edits: &mut Vec<(Param, f64)>,
) -> El {
    let Some(e) = s.envelope else {
        return vgroup([
            section("Envelope"),
            dim("No volume envelope: notes start and stop at once."),
        ])
        .align(Align::Start);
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
    let line = envelope_line(&e, span);
    let focus = v.sound_focus.get(ENVELOPE).copied().unwrap_or(0);
    vtight([
        row![section("Envelope"), spacer()],
        curve_graph(
            ui,
            &id,
            "Envelope",
            "Drag a handle to shape the envelope",
            &line,
            &handles,
            focus,
            tint,
            &[],
            &[],
            false,
        ),
        readouts(vec![
            (Param::Attack, e.attack),
            (Param::Hold, e.hold),
            (Param::Decay, e.decay),
            (Param::Sustain, e.sustain),
            (Param::Release, e.release),
        ]),
    ])
}

fn response_panel(
    ui: &mut Ui,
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
    let line = response(&s.filters);
    let flat = s.filters.is_empty();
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
    let what = s.filters.get(focus).map_or_else(
        || "No filter or EQ · flat".to_owned(),
        |f| format!("{} {} of {}", kind(f), focus + 1, s.filters.len()),
    );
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
    vtight([
        row![section("Filter · EQ"), spacer(), dim(what)],
        curve_graph(
            ui,
            &id,
            "Filter · EQ",
            "Drag a handle: across for frequency, up for gain or resonance",
            &line,
            &handles,
            focus,
            if flat {
                kontra_design::palette(kontra_design::LookSet::Kontra).secondary
            } else {
                tint
            },
            &gx,
            &gy,
            true,
        ),
        row![
            dim("20 Hz"),
            spacer(),
            dim("1 kHz"),
            spacer(),
            dim("20 kHz")
        ],
        readouts(shown),
    ])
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

fn lower(ui: &mut Ui, p: &Part, n: usize, g: usize, v: &mut View, tint: Color) -> El {
    const TABS: [(Lower, &str, &str); 3] = [
        (Lower::Zones, "Zones", "The group's zones"),
        (Lower::Modulation, "Modulation", "What modulates the group"),
        (Lower::Effects, "Effects", "The group's effects"),
    ];
    let latches: Vec<_> = TABS
        .iter()
        .map(|&(which, label, name)| {
            let r = latch(
                ui,
                format!("part-{n}-sound-{which:?}"),
                label,
                name,
                v.sound_lower == which,
            );
            if r.changed {
                v.sound_lower = which;
            }
            r.el
        })
        .collect();
    let sound = p.sounds.get(g);
    let lines = |rows: Vec<String>, empty: &str| {
        if rows.is_empty() {
            return dim(empty);
        }
        vtight(rows.into_iter().map(|r| txt(r).lines(1).min_w(0))).align(Align::Start)
    };
    let body = match v.sound_lower {
        Lower::Zones => zones(ui, p, g, tint),
        Lower::Modulation => lines(
            sound
                .map(|s| {
                    s.mods
                        .iter()
                        .map(|(a, b, c)| format!("{a} to {b} · {c}"))
                        .collect()
                })
                .unwrap_or_default(),
            "Nothing modulates this group.",
        ),
        Lower::Effects => lines(
            sound
                .map(|s| {
                    s.effects
                        .iter()
                        .enumerate()
                        .map(|(i, e)| format!("{} · {e}", i + 1))
                        .collect()
                })
                .unwrap_or_default(),
            "This group has no effects.",
        ),
    };
    vgroup([hhair(latches), body])
}

fn zones(ui: &mut Ui, p: &Part, g: usize, tint: Color) -> El {
    let boxes: Vec<ZoneBox> = p
        .zones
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
        .collect();
    let (map, _) = mapping_grid(
        ui,
        &format!("sound-zones-{g}"),
        &boxes,
        None,
        tint,
        CONTROL * 2.0,
    );
    vtight([map, row![dim(note_name(0)), spacer(), dim(note_name(127))]])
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
}
