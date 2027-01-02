//! The editor of one effect: a plot of what it does, with the points that move it, over the few
//! values it is about. The FX tab, the Play page and the mixer's popup all draw this one.
//!
//! Every curve is computed from physical values (`EditorParam::phys`) and the effect's own shape
//! (`EditorEffectSlot::shape`). An effect without a curve that is known gets its values only.

use std::f64::consts::SQRT_2;
use std::sync::Arc;

use kontra_design::ui::{self, ParamKind, Plane, PressTone, TextSize, TextTone};
use kontra_design::{CONTROL, SPACE, TEXT, TIGHT, a11y_button, place_at};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBandShape, EditorEffectSlot, EditorFilterShape, EditorParam,
    EditorPass, EditorRack, EditorShape, EditorTaper,
};
use morf::prelude::*;
use morf_kit::behavior::{Cx, DragPoint, Edit, Point as At, Span, Target};
use morf_kit::{Face, ScalarValue, Tokens, Tone, Type, label};
use morf_kit_data::{axis, guide_line, shade};
use morf_kit_data::{db_axis, db_axis_grid, freq_axis, freq_axis_grid};

use super::modulation::plot;
use super::widgets::{drag_tx_id, is_spoken};

/// Canonical family order of the effect pickers.
pub(in crate::app) const EFFECT_FAMILIES: [&str; 7] = [
    "Filter",
    "EQ",
    "Dynamics",
    "Drive",
    "Modulation",
    "Space",
    "Utility",
];

/// The words that place an effect, first match first. `gater` stands before `gate`, and an EQ is the
/// word alone: a frequency shifter has the letters too.
const FAMILY_WORDS: [(&str, &[&str]); 7] = [
    ("Modulation", &["gater", "freq shift", "beat", "ring mod"]),
    (
        "Filter",
        &[
            "filter", "formant", "ladder", "svf", "wah", "spectral", "notch", "pole",
        ],
    ),
    (
        "Dynamics",
        &[
            "compressor",
            "comp",
            "limit",
            "gate",
            "transient",
            "maxim",
            "strip",
            "expand",
            "de-ess",
        ],
    ),
    (
        "Space",
        &[
            "reverb",
            "convol",
            "delay",
            "echo",
            "grain",
            "room",
            "hall",
            "plate",
            "spring",
            #[cfg(feature = "compat")]
            "replika",
            #[cfg(feature = "compat")]
            "raum",
            #[cfg(feature = "compat")]
            "psyche",
            #[cfg(feature = "compat")]
            "flair",
        ],
    ),
    (
        "Drive",
        &[
            "drive",
            "satur",
            "tape",
            "dist",
            "bite",
            "clip",
            "shaper",
            "tube",
            "amp",
            "fuzz",
            "cabinet",
            "chainsaw",
            "lo-fi",
            "lofi",
            "crush",
            #[cfg(feature = "compat")]
            "skream",
            #[cfg(feature = "compat")]
            "twang",
            #[cfg(feature = "compat")]
            "van51",
            #[cfg(feature = "compat")]
            "jump",
            #[cfg(feature = "compat")]
            "hot solo",
        ],
    ),
    (
        "Modulation",
        &[
            "chorus", "flang", "phas", "rotar", "vibrat", "tremol", "detun", "ensemble", "comb",
            "auto-pan",
        ],
    ),
    ("Utility", &[]),
];

/// The one family an effect stands under in every picker.
#[must_use]
pub(in crate::app) fn effect_family(kind: &str) -> &'static str {
    if kind
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w.eq_ignore_ascii_case("eq"))
    {
        return "EQ";
    }
    if let (Some(prefix), Some(&b' ')) = (kind.as_bytes().get(..2), kind.as_bytes().get(2))
        && (prefix.eq_ignore_ascii_case(b"lp")
            || prefix.eq_ignore_ascii_case(b"hp")
            || prefix.eq_ignore_ascii_case(b"bp"))
    {
        return "Filter";
    }
    // "Combo Reverb" is a reverb and "Comb" is not a compressor.
    if kind.eq_ignore_ascii_case("comb") {
        return "Modulation";
    }
    if super::widgets::contains_ascii_ci(kind, "reverb") {
        return "Space";
    }
    FAMILY_WORDS
        .iter()
        .find(|(_, words)| {
            words
                .iter()
                .any(|w| super::widgets::contains_ascii_ci(kind, w))
        })
        .map_or("Utility", |(family, _)| family)
}

/// Where an effect's editor stands.
pub(in crate::app) struct FxFace<'a> {
    /// The parameters are `{id}-p-{n}`, the points `{id}-n-{name}`.
    pub(in crate::app) id: &'a str,
    pub(in crate::app) plot_id: &'a str,
    pub(in crate::app) plot_h: f32,
}

/// What a hand did to the effect in this frame, as one step of undo.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct FxEdit {
    key: u16,
    /// `(parameter, normalized value)`.
    pub(in crate::app) values: Vec<(u16, f32)>,
}

impl FxEdit {
    pub(in crate::app) fn op(self, scope: EditScope, slot: u8) -> EditOp {
        match *self.values {
            [(param, value)] => EditOp::SetEffectParam {
                scope,
                slot,
                param,
                value,
            },
            _ => EditOp::SetEffectParams {
                scope,
                slot,
                values: self.values,
            },
        }
    }

    /// The same for all edits of one gesture on one effect, so that they undo together.
    pub(in crate::app) fn tx(&self, part: usize, fx: &EditorEffectSlot) -> u64 {
        let rack = match fx.rack {
            EditorRack::Inserts => 0,
            EditorRack::Sends => 1,
            EditorRack::Main => 2,
            EditorRack::Bus(n) => 3 + 2 * n,
            EditorRack::Group(n) => 4 + 2 * n,
        };
        drag_tx_id(
            part,
            20,
            rack * 8 + usize::from(fx.slot),
            usize::from(self.key),
        )
    }
}

/// Dresses the control of a parameter, e.g. with its modulation socket.
pub(in crate::app) type Dress<'a> = dyn FnMut(&mut Ui, &EditorParam, El) -> El + 'a;

/// Leaves a control as it is.
pub(in crate::app) fn plain(_: &mut Ui, _: &EditorParam, el: El) -> El {
    el
}

/// What the editor of one effect keeps between frames.
#[derive(Default, Clone, Copy)]
struct FxLocal {
    band: usize,
    more: bool,
    /// Counts the drags on the plot, so that two of them are two steps of undo.
    gesture: u8,
}

/// Keys of the edits that no parameter owns.
const NODE_KEY: u16 = 0x80;
const WHEEL_KEY: u16 = 0x40;

/// The narrowest a parameter gets inside compact horizontal FX chain devices.
const CELL_W: f32 = CONTROL * 5.0;
const CURVE_SAMPLES: usize = 240;
const HZ: (f64, f64) = (20.0, 20_000.0);
const EQ_DB: f64 = 24.0;
/// The filter plot reaches from the EQ's top to twice as far down.
const FILTER_FLOOR: f64 = -48.0;
/// How much one notch of the wheel moves a band's Q.
const Q_NOTCH: f32 = 0.03;

/// The editor of `fx`, and what was done to it.
pub(in crate::app) fn effect_editor(
    ui: &mut Ui,
    t: &Tokens,
    face: &FxFace<'_>,
    fx: &EditorEffectSlot,
    dress: &mut Dress<'_>,
) -> (El, Vec<FxEdit>) {
    let local_id = format!("{}-fx-local", face.id);
    let mut cx = Editor {
        local: *ui.local::<FxLocal>(local_id.as_str()),
        ui,
        t,
        face,
        fx,
        dress,
        edits: Vec::new(),
    };
    let picture = cx.picture();
    let values = cx.values();
    let (local, edits) = (cx.local, cx.edits);
    *ui.local::<FxLocal>(local_id.as_str()) = local;
    let el = match picture {
        Some(picture) => ui::down(t, [ui::region(t, Plane::Well, picture).shrink(0), values]),
        None => values,
    };
    (el, edits)
}

struct Editor<'a, 'b> {
    ui: &'a mut Ui,
    t: &'a Tokens,
    face: &'a FxFace<'a>,
    fx: &'a EditorEffectSlot,
    dress: &'a mut Dress<'b>,
    local: FxLocal,
    edits: Vec<FxEdit>,
}

/// A point on a plot: `at` counts from the left and from the bottom, each `0..=1`.
struct Node<'n> {
    name: &'n str,
    mark: &'n str,
    tip: String,
    at: (f64, f64),
    lit: bool,
    /// What a double click puts back.
    reset: Vec<(u16, f32)>,
}

impl<'a> Editor<'a, '_> {
    fn find(&self, name: &str) -> Option<&'a EditorParam> {
        self.fx.params.iter().find(|p| p.name == name)
    }

    fn by_id(&self, id: u16) -> Option<&'a EditorParam> {
        self.fx.params.iter().find(|p| p.id == id)
    }

    fn ink(&self) -> Color {
        self.t.tone(if self.fx.bypassed {
            Tone::Dim
        } else {
            Tone::Accent
        })
    }

    fn quiet(&self) -> Color {
        self.t.tone(Tone::Dim)
    }

    /// `layers` over each other as the plot, its numbers along the bottom.
    fn screen(&self, layers: Vec<El>, x: Vec<(f32, String)>, y: Vec<(f32, String)>) -> El {
        // A number stands on its line, not across it, and the top line has no room for one. The
        // points keep their own size.
        let room = self.t.size.line / self.face.plot_h;
        let y = y.into_iter().filter(|(at, _)| *at >= room).collect();
        let levels = row([axis(self.t, y, true)]).full().pass_through();
        let levels = place_at(levels, 0.0, -self.t.size.line * 0.5);
        let plot = stack(layers.into_iter().chain(std::iter::once(levels)))
            .w(Len::Fill)
            .h(self.face.plot_h)
            .shrink(0)
            .id(self.face.plot_id);
        let feet = row([axis(self.t, x, false)])
            .w(Len::Fill)
            .shrink(0)
            .pass_through();
        col([plot, feet]).align(Align::Stretch)
    }

    /// Runs and draws a point. Returns whether the hand took it.
    fn node(
        &mut self,
        node: Node<'_>,
        moved: impl Fn(At) -> Vec<(u16, f32)>,
        layers: &mut Vec<El>,
    ) -> bool {
        let id = format!("{}-n-{}", self.face.id, node.name);
        let mut at = At::new(node.at.0.clamp(0.0, 1.0), node.at.1.clamp(0.0, 1.0));
        let drag = Cx::new(self.ui).run(
            Target::new(id.as_str()).area(self.face.plot_id),
            &DragPoint::new(Span::UNIT, Span::UNIT),
            &mut at,
        );
        let taken = drag.out.iter().any(|e| matches!(e, Edit::Begin { .. }));
        if taken {
            self.local.gesture = self.local.gesture.wrapping_add(1);
        }
        let key = NODE_KEY | (u16::from(self.local.gesture) << 8);
        if self.ui.double_click(id.as_str()) {
            self.push(key, node.reset);
        } else if drag.changed() {
            self.push(key, moved(at));
        }
        if let Some(area) = self.ui.rect(self.face.plot_id) {
            let ground = if node.lit { Tone::Ink } else { Tone::Dim };
            let mark = label(self.t, node.mark)
                .ty(Type::Micro)
                .face(Face::Mono)
                .tone(Tone::Canvas)
                .el()
                .lines(1);
            let disc = morf_kit::dot(self.t, ground).size(NODE, NODE);
            let body = stack([disc.centered(), mark.centered()])
                .w(CONTROL)
                .h(CONTROL * 3.0)
                .pass_through();
            // The page scrolls under the wheel, unless something nearer takes it: the point is a
            // small scroller that returns to its middle.
            self.ui.set_scroll_y(id.as_str(), CONTROL);
            // A point at the edge of the range stays whole.
            let inside = |at: f32, room: f32| {
                let least = NODE / 2.0;
                at.clamp(least, (room - least).max(least))
            };
            let x = inside(at.x as f32 * area.w, area.w);
            let y = inside((1.0 - at.y as f32) * area.h, area.h);
            let hit = col([body])
                .w(CONTROL)
                .h(CONTROL)
                .scroll_y()
                .no_scrollbar()
                .cursor(Cursor::Move)
                .control(a11y_button(node.tip.as_str()))
                .tip(node.tip)
                .id(id.as_str());
            layers.push(place_at(hit, x - CONTROL / 2.0, y - CONTROL / 2.0));
        }
        taken
    }

    fn push(&mut self, key: u16, values: Vec<(u16, f32)>) {
        if !values.is_empty() {
            self.edits.push(FxEdit { key, values });
        }
    }

    // ---- The plots ------------------------------------------------------------------------------

    fn picture(&mut self) -> Option<El> {
        match (&self.fx.shape, self.fx.kind.as_str()) {
            (EditorShape::Eq(bands), kind) => self.eq(*bands, kind == "Console EQ"),
            (EditorShape::Filter(shape), _) => self.filter(*shape),
            (EditorShape::Transfer(curve), _) => Some(self.drive(&Arc::clone(curve))),
            (_, "Compressor" | "Channel Strip") => self.compressor(),
            (_, "Limiter") => self.limiter(),
            (_, "Gate") => self.gate(),
            (_, "Multiband Comp") => self.multiband(),
            (_, "Transient") => self.transient(),
            (_, "Reverb") => self.reverb(),
            (_, "Delay") => self.delay(["Time", "Time"], ["Feedback", "Feedback"]),
            (_, "Dual Delay") => self.delay(["Time L", "Time R"], ["FB L", "FB R"]),
            (_, "Stereo") => self.stereo(),
            _ => None,
        }
    }

    /// The bands of an EQ, `(frequency, gain, Q)`. A console EQ has no Q.
    fn bands(
        &self,
        console: bool,
    ) -> Option<Vec<(&'a EditorParam, &'a EditorParam, Option<&'a EditorParam>)>> {
        (0..4u16)
            .map(|b| {
                let n = if console { 2 } else { 3 };
                let q = if console {
                    None
                } else {
                    Some(self.by_id(b * n + 2)?)
                };
                Some((self.by_id(b * n)?, self.by_id(b * n + 1)?, q))
            })
            .collect()
    }

    fn eq(&mut self, shapes: [EditorBandShape; 4], console: bool) -> Option<El> {
        let bands = self.bands(console)?;
        let passes: Vec<&'a EditorParam> = if console {
            [8, 9].into_iter().filter_map(|id| self.by_id(id)).collect()
        } else {
            Vec::new()
        };
        let one = |b: usize, hz: f64| {
            let (Some((f, g, q)), Some(shape)) = (bands.get(b), shapes.get(b)) else {
                return 0.0;
            };
            shape.response_db(f.phys, q.as_ref().map_or(1.0, |q| q.phys), g.phys, hz)
        };
        let pass = |i: usize, hz: f64| {
            passes
                .get(i)
                .filter(|p| pass_is_on(i, p))
                .map_or(0.0, |p| pass_db(i, p.phys, hz))
        };
        let count = bands.len() + passes.len();
        self.local.band = self.local.band.min(count.saturating_sub(1));
        let lit = self.local.band;
        let own = |hz: f64| {
            if lit < bands.len() {
                one(lit, hz)
            } else {
                pass(lit - bands.len(), hz)
            }
        };
        let sum = |hz: f64| (0..4).map(|b| one(b, hz)).sum::<f64>() + pass(0, hz) + pass(1, hz);
        let y = |db: f64| db_y(db, EQ_DB, -EQ_DB);
        let mut layers = vec![
            plot(self.t, self.ink())
                .curve(over_hz(|hz| y(sum(hz))))
                .own(over_hz(|hz| y(own(hz))), self.quiet())
                .grid(
                    db_axis_grid(EQ_DB, -EQ_DB, 12.0),
                    freq_axis_grid(HZ.0, HZ.1),
                )
                .zero(0.5)
                .el(),
        ];
        for (b, ((f, g, q), shape)) in bands.iter().zip(shapes).enumerate() {
            let mark = (b + 1).to_string();
            let name = format!("band-{b}");
            let level = if shape.has_gain() {
                f64::from(g.phys)
            } else {
                0.0
            };
            let node = Node {
                name: &name,
                mark: &mark,
                tip: format!("{mark} \u{b7} {}", shape.label()),
                at: (hz_x(f.phys), 1.0 - y(level)),
                lit: lit == b,
                reset: vec![(g.id, g.default_norm)],
            };
            let moved = |at: At| {
                let mut values = vec![(f.id, f.taper.norm(x_hz(at.x)))];
                if shape.has_gain() {
                    values.push((g.id, g.taper.norm(((2.0 * at.y - 1.0) * EQ_DB) as f32)));
                }
                values
            };
            if self.node(node, moved, &mut layers) {
                self.local.band = b;
            }
            if let Some(q) = q {
                let node_id = format!("{}-n-{name}", self.face.id);
                // The node uses an inner `.scroll_y()` wheel trap so the outer FX page stays
                // still, which marks `wheel_consumed_by_scroll`; read raw `wheel()` when hovered.
                let turned = if self.ui.hovered(node_id.as_str()) {
                    self.ui.wheel().y
                } else {
                    0.0
                };
                if turned != 0.0 {
                    self.local.band = b;
                    let notches = turned / morf_kit::behavior::Event::WHEEL_NOTCH;
                    let norm = (q.norm - notches * Q_NOTCH).clamp(0.0, 1.0);
                    self.push(WHEEL_KEY + q.id, vec![(q.id, norm)]);
                }
            }
        }
        for (i, p) in passes.iter().enumerate() {
            let (mark, name) = if i == 0 { ("H", "hp") } else { ("L", "lp") };
            let at = if pass_is_on(i, p) {
                hz_x(p.phys)
            } else {
                i as f64
            };
            let node = Node {
                name,
                mark,
                tip: format!("{} \u{b7} {}", pass_name(i), pass_reading(i, p)),
                at: (at, 0.5),
                lit: lit == bands.len() + i,
                reset: vec![(p.id, p.default_norm)],
            };
            let moved = |at: At| {
                let edge = if i == 0 { at.x <= 0.0 } else { at.x >= 1.0 };
                let norm = if edge {
                    i as f32
                } else {
                    p.taper.norm(x_hz(at.x))
                };
                vec![(p.id, norm)]
            };
            if self.node(node, moved, &mut layers) {
                self.local.band = bands.len() + i;
            }
        }
        Some(self.screen(
            layers,
            freq_axis(HZ.0, HZ.1),
            inner(db_axis(EQ_DB, -EQ_DB, 12.0)),
        ))
    }

    fn filter(&mut self, shape: EditorFilterShape) -> Option<El> {
        let (cut, res) = (self.find("Cutoff")?, self.find("Resonance"));
        let q = res.as_ref().map_or(1.0, |r| r.phys);
        let y = |db: f64| db_y(db, EQ_DB, FILTER_FLOOR);
        let response = over_hz(|hz| y(shape.response_db(cut.phys, q, hz)));
        let mut layers = vec![
            plot(self.t, self.ink())
                .curve(response)
                .grid(
                    db_axis_grid(EQ_DB, FILTER_FLOOR, 12.0),
                    freq_axis_grid(HZ.0, HZ.1),
                )
                .zero(y(0.0) as f32)
                .el(),
        ];
        // The resonance runs over the upper part of the plot, which the peak itself takes.
        let node = Node {
            name: "cut",
            mark: "",
            tip: format!(
                "{} \u{b7} {} dB/oct",
                shape.pass.label(),
                6 * u32::from(shape.poles())
            ),
            at: (
                hz_x(cut.phys),
                res.as_ref().map_or(0.5, |r| f64::from(r.norm)),
            ),
            lit: true,
            reset: std::iter::once(&cut)
                .chain(&res)
                .map(|p| (p.id, p.default_norm))
                .collect(),
        };
        let moved = |at: At| {
            let mut values = vec![(cut.id, cut.taper.norm(x_hz(at.x)))];
            values.extend(res.as_ref().map(|r| (r.id, at.y as f32)));
            values
        };
        self.node(node, moved, &mut layers);
        Some(self.screen(
            layers,
            freq_axis(HZ.0, HZ.1),
            inner(db_axis(EQ_DB, FILTER_FLOOR, 24.0)),
        ))
    }

    /// Level out over level in, both from `floor` to 0 dB.
    fn transfer(&self, floor: f64, out: impl Fn(f64) -> f64) -> El {
        let y = |db: f64| db_y(db, 0.0, floor);
        let curve = samples(|x| y(out(floor * (1.0 - x))));
        let grid = db_axis_grid(0.0, floor, 12.0);
        let across = grid.iter().map(|g| 1.0 - g).collect();
        plot(self.t, self.ink())
            .curve(curve)
            .own(vec![(0.0, 1.0), (1.0, 0.0)], self.t.tone(Tone::Hairline))
            .grid(grid, across)
            .zero(1.0)
            .el()
    }

    fn levels(&self, floor: f64, layers: Vec<El>) -> El {
        let y = db_axis(0.0, floor, 12.0);
        let x = y.iter().map(|(at, s)| (1.0 - at, s.clone())).collect();
        self.screen(layers, x, inner(y))
    }

    fn compressor(&mut self) -> Option<El> {
        const FLOOR: f64 = -60.0;
        let (thr, ratio) = (self.find("Threshold")?, self.find("Ratio")?);
        let knee = self.find("Knee").map_or(0.0, |k| f64::from(k.phys));
        let makeup = self.find("Makeup").map_or(0.0, |m| f64::from(m.phys));
        let (th, r) = (f64::from(thr.phys), f64::from(ratio.phys));
        let out = |x: f64| compressed(x, th, r, knee);
        let mut layers = vec![self.transfer(FLOOR, |x| out(x) + makeup)];
        let up = |db: f64| 1.0 - db_y(db, 0.0, FLOOR);
        let node = Node {
            name: "thr",
            mark: "T",
            tip: "Threshold".to_owned(),
            at: (up(th), up(out(th) + makeup)),
            lit: true,
            reset: vec![(thr.id, thr.default_norm)],
        };
        let moved = |at: At| vec![(thr.id, thr.taper.norm((FLOOR * (1.0 - at.x)) as f32))];
        self.node(node, moved, &mut layers);
        let node = Node {
            name: "ratio",
            mark: "R",
            tip: "Ratio".to_owned(),
            at: (1.0, up(out(0.0) + makeup)),
            lit: true,
            reset: vec![(ratio.id, ratio.default_norm)],
        };
        let moved = |at: At| {
            let over = (FLOOR * (1.0 - at.y) - makeup - th).max(1e-3);
            vec![(ratio.id, ratio.taper.norm((-th / over).max(1.0) as f32))]
        };
        if th < -1e-3 {
            self.node(node, moved, &mut layers);
        }
        Some(self.levels(FLOOR, layers))
    }

    fn limiter(&mut self) -> Option<El> {
        const FLOOR: f64 = -36.0;
        let ceiling = self.find("Ceiling")?;
        let drive = self.find("Input").map_or(0.0, |i| f64::from(i.phys));
        let top = f64::from(ceiling.phys);
        let mut layers = vec![self.transfer(FLOOR, |x| (x + drive).min(top))];
        let node = Node {
            name: "ceiling",
            mark: "",
            tip: "Ceiling".to_owned(),
            at: (1.0, 1.0 - db_y(top, 0.0, FLOOR)),
            lit: true,
            reset: vec![(ceiling.id, ceiling.default_norm)],
        };
        let moved = |at: At| {
            let db = (FLOOR * (1.0 - at.y)) as f32;
            vec![(ceiling.id, ceiling.taper.norm(db))]
        };
        self.node(node, moved, &mut layers);
        Some(self.levels(FLOOR, layers))
    }

    fn gate(&mut self) -> Option<El> {
        const FLOOR: f64 = -90.0;
        let (thr, range) = (self.find("Threshold")?, self.find("Range")?);
        let (th, cut) = (f64::from(thr.phys), f64::from(range.phys));
        let mut layers =
            vec![self.transfer(FLOOR, |x| if x < th { (x + cut).max(FLOOR) } else { x })];
        let up = |db: f64| 1.0 - db_y(db, 0.0, FLOOR);
        let node = Node {
            name: "thr",
            mark: "",
            tip: "Threshold and range".to_owned(),
            at: (up(th), up(th + cut)),
            lit: true,
            reset: vec![(thr.id, thr.default_norm), (range.id, range.default_norm)],
        };
        let moved = |at: At| {
            let to = FLOOR * (1.0 - at.x);
            let cut = (FLOOR * (1.0 - at.y) - to).min(0.0);
            vec![
                (thr.id, thr.taper.norm(to as f32)),
                (range.id, range.taper.norm(cut as f32)),
            ]
        };
        self.node(node, moved, &mut layers);
        Some(self.levels(FLOOR, layers))
    }

    fn multiband(&mut self) -> Option<El> {
        const TOP: f64 = 18.0;
        const FLOOR: f64 = -60.0;
        let cuts = [self.find("Low Xover")?, self.find("High Xover")?];
        let edges = [0.0, hz_x(cuts[0].phys), hz_x(cuts[1].phys), 1.0];
        let y = |db: f64| db_y(db, TOP, FLOOR);
        let read = |s: &Self, b: &str, what: &str| {
            s.find(&format!("{b} {what}"))
                .map_or(0.0, |p| f64::from(p.phys))
        };
        let bands = MULTIBAND.map(|b| (read(self, b, "Thr"), read(self, b, "Gain")));
        self.local.band = self.local.band.min(2);
        // A press between the crossovers takes the band there.
        if self.ui.clicked(self.face.plot_id)
            && let (Some(area), Some(p)) = (self.ui.rect(self.face.plot_id), self.ui.last_pointer())
        {
            let x = f64::from((p.x - area.x) / area.w.max(1.0));
            self.local.band = usize::from(x > edges[1]) + usize::from(x > edges[2]);
        }
        let lit = self.local.band;
        let gains = edges
            .windows(2)
            .zip(&bands)
            .flat_map(|(e, b)| e.iter().map(|&x| (x, y(b.1))).collect::<Vec<_>>())
            .collect();
        let mut layers = vec![
            plot(self.t, self.ink())
                .fill_gradient(Color::TRANSPARENT, Color::TRANSPARENT)
                .curve(gains)
                .grid(db_axis_grid(TOP, FLOOR, 12.0), freq_axis_grid(HZ.0, HZ.1))
                .zero(y(0.0) as f32)
                .el(),
        ];
        let hair = self.t.stroke.hairline;
        for (b, (e, band)) in edges.windows(2).zip(&bands).enumerate() {
            let &[lo, hi] = e else { continue };
            if b == lit {
                let ground: Arc<[(f32, f32)]> = Arc::new([(lo as f32, 0.0), (hi as f32, 0.0)]);
                layers.push(shade(self.t, ground, 1.0, Tone::Ink, LIT_BAND));
            }
            let at = y(band.0) as f32;
            let line: Arc<[(f32, f32)]> = Arc::new([(lo as f32, at), (hi as f32, at)]);
            layers.push(guide_line(line, self.quiet(), hair, true));
        }
        for (i, cut) in cuts.iter().enumerate() {
            let x = hz_x(cut.phys);
            let line: Arc<[(f32, f32)]> = Arc::new([(x as f32, 0.0), (x as f32, 1.0)]);
            layers.push(guide_line(line, self.quiet(), hair, false));
            let node = Node {
                name: if i == 0 { "low" } else { "high" },
                mark: "",
                tip: cut.name.clone(),
                at: (x, 0.5),
                lit: true,
                reset: vec![(cut.id, cut.default_norm)],
            };
            let moved = |at: At| vec![(cut.id, cut.taper.norm(x_hz(at.x)))];
            self.node(node, moved, &mut layers);
        }
        Some(self.screen(
            layers,
            freq_axis(HZ.0, HZ.1),
            inner(db_axis(TOP, FLOOR, 12.0)),
        ))
    }

    /// A struck note, and the same with its attack and its tail raised or lowered.
    fn transient(&mut self) -> Option<El> {
        let (attack, sustain) = (self.find("Attack")?, self.find("Sustain")?);
        let (a, s) = (f64::from(attack.phys), f64::from(sustain.phys));
        let note = |x: f64| {
            if x < 0.05 {
                x / 0.05
            } else {
                (-(x - 0.05) * 3.0).exp()
            }
        };
        let front = |x: f64| (-((x - 0.05) / 0.08).powi(2)).exp();
        let shaped =
            move |x: f64| note(x) * (1.0 + a * 0.6 * front(x) + s * 0.6 * (1.0 - front(x)));
        let y = |v: f64| 1.0 - (v / 1.7).clamp(0.0, 1.0);
        let layers = vec![
            plot(self.t, self.ink())
                .curve(samples(|x| y(shaped(x))))
                .own(samples(|x| y(note(x))), self.quiet())
                .zero(1.0)
                .el(),
        ];
        Some(self.screen(layers, Vec::new(), Vec::new()))
    }

    fn reverb(&mut self) -> Option<El> {
        let decay = self.find("Decay")?;
        let pre = self.find("Pre-Delay");
        let gap = pre.as_ref().map_or(0.0, |p| f64::from(p.phys));
        let end = gap + f64::from(decay.phys);
        let longest = f64::from(decay.taper.range().1)
            + pre.as_ref().map_or(0.0, |p| f64::from(p.taper.range().1));
        let time = TimeScale { longest };
        let y = |x: f64| {
            let ms = time.ms(x);
            if ms < gap {
                1.0
            } else {
                ((ms - gap) / (end - gap).max(1e-3)).clamp(0.0, 1.0)
            }
        };
        let mut layers = vec![
            plot(self.t, self.ink())
                .curve(samples(y))
                .grid(vec![1.0 / 3.0, 2.0 / 3.0], time.grid())
                .zero(1.0)
                .el(),
        ];
        let node = Node {
            name: "decay",
            mark: "",
            tip: "Decay".to_owned(),
            at: (time.x(end), 0.0),
            lit: true,
            reset: vec![(decay.id, decay.default_norm)],
        };
        let moved = |at: At| {
            let ms = (time.ms(at.x) - gap).max(0.0) as f32;
            vec![(decay.id, decay.taper.norm(ms))]
        };
        self.node(node, moved, &mut layers);
        if let Some(pre) = &pre {
            let node = Node {
                name: "pre",
                mark: "",
                tip: "Pre-delay".to_owned(),
                at: (time.x(gap), 1.0),
                lit: true,
                reset: vec![(pre.id, pre.default_norm)],
            };
            let moved = |at: At| vec![(pre.id, pre.taper.norm(time.ms(at.x) as f32))];
            self.node(node, moved, &mut layers);
        }
        let levels = [(0.0, "0"), (1.0 / 3.0, "-20"), (2.0 / 3.0, "-40")];
        Some(self.screen(layers, time.ticks(), named(&levels)))
    }

    /// The first echoes. The left side of a dual delay stands up and the right one hangs down.
    fn delay(&mut self, times: [&str; 2], feeds: [&str; 2]) -> Option<El> {
        let dual = times[0] != times[1];
        let sides = if dual { 2 } else { 1 };
        let mut taps = Vec::new();
        for (time, feed) in times.into_iter().zip(feeds).take(sides) {
            taps.push((self.find(time)?, self.find(feed)?));
        }
        let longest = taps
            .first()
            .map_or(1.0, |(t, _)| f64::from(t.taper.range().1))
            * 4.0;
        let time = TimeScale { longest };
        // The height of level 1 on side `s`, `0` at the bottom.
        let up = |s: usize, level: f64| match (dual, s) {
            (false, _) => level,
            (true, 0) => 0.5 + level * 0.5,
            (true, _) => 0.5 - level * 0.5,
        };
        let mut layers = vec![
            plot(self.t, self.ink())
                .grid(Vec::new(), time.grid())
                .zero(if dual { 0.5 } else { 1.0 })
                .el(),
        ];
        for (s, (at, feed)) in taps.iter().enumerate() {
            let (ms, fb) = (f64::from(at.phys), f64::from(feed.phys).clamp(0.0, 1.0));
            let mut level = 1.0;
            for n in 1..=16 {
                if level < 0.01 || ms * f64::from(n) > longest {
                    break;
                }
                let x = time.x(ms * f64::from(n)) as f32;
                let (foot, head) = (1.0 - up(s, 0.0) as f32, 1.0 - up(s, level) as f32);
                let line: Arc<[(f32, f32)]> = Arc::new([(x, foot), (x, head)]);
                layers.push(guide_line(line, self.ink(), self.t.stroke.bold, false));
                level *= fb;
            }
        }
        for (s, (at, feed)) in taps.iter().enumerate() {
            let ms = f64::from(at.phys);
            let (time_name, feed_name, side) = if s == 0 {
                ("time", "feedback", "")
            } else {
                ("time-r", "feedback-r", " right")
            };
            let node = Node {
                name: time_name,
                mark: "T",
                tip: format!("Time{side}"),
                at: (time.x(ms), up(s, 1.0)),
                lit: true,
                reset: vec![(at.id, at.default_norm)],
            };
            let moved = |p: At| vec![(at.id, at.taper.norm(time.ms(p.x) as f32))];
            self.node(node, moved, &mut layers);
            let node = Node {
                name: feed_name,
                mark: "F",
                tip: format!("Feedback{side}"),
                at: (time.x(ms * 2.0), up(s, f64::from(feed.phys))),
                lit: true,
                reset: vec![(feed.id, feed.default_norm)],
            };
            let moved = |p: At| {
                let level = if dual { (2.0 * p.y - 1.0).abs() } else { p.y };
                vec![(feed.id, feed.taper.norm(level as f32))]
            };
            self.node(node, moved, &mut layers);
        }
        Some(self.screen(layers, time.ticks(), Vec::new()))
    }

    /// The sound stage from the listener at the bottom: where the image stands and how wide it is.
    fn stereo(&mut self) -> Option<El> {
        let (width, pan) = (self.find("Width")?, self.find("Pan")?);
        let widest = f64::from(width.taper.range().1).max(1e-3);
        let share = f64::from(width.phys) / widest;
        let mid = 0.5 + f64::from(pan.phys) * 0.5;
        let edge = |side: f64| (mid + side * share * 0.5).clamp(0.0, 1.0) as f32;
        let fan: Arc<[(f32, f32)]> = Arc::new([
            (0.5, 1.0),
            (edge(-1.0), FAN_TOP),
            (edge(1.0), FAN_TOP),
            (0.5, 1.0),
        ]);
        let mut layers = vec![
            plot(self.t, self.ink())
                .grid(Vec::new(), vec![0.25, 0.5, 0.75])
                .zero(1.0)
                .el(),
            shade(self.t, Arc::clone(&fan), 1.0, Tone::Ink, LIT_BAND),
            guide_line(fan, self.ink(), self.t.stroke.regular, false),
        ];
        let node = Node {
            name: "image",
            mark: "",
            tip: "Pan and width".to_owned(),
            at: (mid, share),
            lit: true,
            reset: vec![(width.id, width.default_norm), (pan.id, pan.default_norm)],
        };
        let moved = |at: At| {
            vec![
                (width.id, width.taper.norm((at.y * widest) as f32)),
                (pan.id, pan.taper.norm((2.0 * at.x - 1.0) as f32)),
            ]
        };
        self.node(node, moved, &mut layers);
        Some(self.screen(
            layers,
            named(&[(0.0, "L"), (0.5, "C"), (1.0, "R")]),
            Vec::new(),
        ))
    }

    fn drive(&self, curve: &[f32]) -> El {
        let last = curve.len().saturating_sub(1).max(1) as f64;
        let pts = curve
            .iter()
            .enumerate()
            .map(|(i, &v)| (i as f64 / last, 1.0 - f64::from(v.clamp(0.0, 1.0))))
            .collect();
        let quarters = vec![0.25, 0.5, 0.75];
        let layer = plot(self.t, self.ink())
            .curve(pts)
            .own(vec![(0.0, 1.0), (1.0, 0.0)], self.t.tone(Tone::Hairline))
            .grid(quarters.clone(), quarters)
            .zero(1.0)
            .el();
        self.screen(vec![layer], Vec::new(), Vec::new())
    }

    // ---- The values -----------------------------------------------------------------------------

    fn cell(&mut self, p: &EditorParam, name: &str) -> El {
        let (el, norm) = param_cell(self.ui, self.t, self.face.id, p, name);
        if let Some(norm) = norm {
            self.push(p.id, vec![(p.id, norm)]);
        }
        (self.dress)(self.ui, p, el)
    }

    /// The few values the effect is about, the others behind `More`.
    fn values(&mut self) -> El {
        let mut cells = match (&self.fx.shape, self.fx.kind.as_str()) {
            (EditorShape::Eq(bands), kind) => {
                let bands = *bands;
                self.eq_values(bands, kind == "Console EQ")
            }
            (_, "Multiband Comp") => self.multiband_values(),
            _ => None,
        };
        if let Some(cells) = cells.take() {
            return self.fields(cells);
        }
        let key = keys(self.fx);
        let mut cells: Vec<El> = Vec::with_capacity(self.fx.params.len() + 1);
        let mut has_rest = false;
        for p in &self.fx.params {
            if key.contains(&p.id) {
                cells.push(self.cell(p, &p.name));
            } else {
                has_rest = true;
            }
        }
        if has_rest {
            if self.local.more {
                for p in &self.fx.params {
                    if !key.contains(&p.id) {
                        cells.push(self.cell(p, &p.name));
                    }
                }
            }
            cells.push(self.more());
        }
        self.fields(cells)
    }

    fn fields(&self, cells: Vec<El>) -> El {
        let el = if cells.is_empty() {
            row([ui::text(
                self.t,
                "Nothing to set",
                TextSize::Caption,
                TextTone::Secondary,
            )])
            .align(Align::Center)
            .pad(SPACE)
        } else {
            ui::fields(self.t, CELL_W, cells)
        };
        el.shrink(0).id(format!("{}-values", self.face.id))
    }

    fn more(&mut self) -> El {
        let name = if self.local.more { "Less" } else { "More" };
        let id = format!("{}-more", self.face.id);
        let press = ui::press(self.ui, self.t, id, None, name, PressTone::Quiet);
        if press.changed {
            self.local.more = !self.local.more;
        }
        press.el
    }

    fn heading(&self, s: String) -> El {
        row([ui::text(self.t, s, TextSize::Body, TextTone::Primary)])
            .align(Align::Center)
            .h(CONTROL)
            .id(format!("{}-band", self.face.id))
    }

    /// The selected band alone, then the output.
    fn eq_values(&mut self, shapes: [EditorBandShape; 4], console: bool) -> Option<Vec<El>> {
        let bands = self.bands(console)?;
        let lit = self.local.band;
        let mut cells = Vec::new();
        if let (Some((f, g, q)), Some(shape)) = (bands.get(lit), shapes.get(lit)) {
            cells.push(self.heading(format!("{} \u{b7} {}", lit + 1, shape.label())));
            cells.push(self.cell(f, "Freq"));
            if shape.has_gain() {
                cells.push(self.cell(g, "Gain"));
            }
            if let Some(q) = q {
                cells.push(self.cell(q, "Q"));
            }
        } else {
            let pass = lit.saturating_sub(bands.len()).min(1);
            let p = self.by_id(if pass == 0 { 8 } else { 9 })?;
            cells.push(self.heading(pass_name(pass).to_owned()));
            let reading = EditorParam {
                display: pass_reading(pass, p),
                ..p.clone()
            };
            cells.push(self.cell(&reading, "Freq"));
        }
        if let Some(out) = self.find("Output") {
            cells.push(self.cell(out, "Out"));
        }
        Some(cells)
    }

    fn multiband_values(&mut self) -> Option<Vec<El>> {
        let band = *MULTIBAND.get(self.local.band)?;
        let thr = self.find(&format!("{band} Thr"))?;
        let gain = self.find(&format!("{band} Gain"))?;
        let mut cells = vec![self.heading(format!("{band} band"))];
        cells.push(self.cell(thr, "Threshold"));
        cells.push(self.cell(gain, "Gain"));
        if self.local.more {
            for p in &self.fx.params {
                if !p.name.ends_with(" Thr") && !p.name.ends_with(" Gain") || p.name == "Up Thr" {
                    cells.push(self.cell(p, &p.name));
                }
            }
        }
        cells.push(self.more());
        Some(cells)
    }
}

/// The disc of a point.
const NODE: f32 = TEXT + TIGHT / 2.0;
/// How strongly the selected part of a plot is lit.
const LIT_BAND: f32 = 0.06;
const FAN_TOP: f32 = 0.12;
const MULTIBAND: [&str; 3] = ["Low", "Mid", "High"];

/// The values an effect is about, at most four, by their names; the first four where none is named.
const KEYS: [&str; 26] = [
    "Threshold",
    "Ratio",
    "Range",
    "Input",
    "Ceiling",
    "Cutoff",
    "Resonance",
    "Decay",
    "Pre-Delay",
    "Time",
    "Time L",
    "Time R",
    "Feedback",
    "FB L",
    "FB R",
    "Rate",
    "Depth",
    "Attack",
    "Sustain",
    "Width",
    "Pan",
    "Drive",
    "Tone",
    "Makeup",
    "Mix",
    "Wet",
];

fn keys(fx: &EditorEffectSlot) -> Vec<u16> {
    const MOST: usize = 4;
    if fx.params.len() <= MOST {
        return fx.params.iter().map(|p| p.id).collect();
    }
    let dynamics = fx
        .params
        .iter()
        .any(|p| p.name == "Ratio" || p.name == "Range");
    let mut out: Vec<u16> = KEYS
        .iter()
        // The attack is what a transient shaper is about, and a detail of a compressor.
        .filter(|&&k| !(dynamics && k == "Attack"))
        .filter_map(|k| fx.params.iter().find(|p| p.name == *k))
        .map(|p| p.id)
        .take(MOST)
        .collect();
    if out.len() < 2 {
        out = fx.params.iter().take(MOST).map(|p| p.id).collect();
    }
    out
}

/// One parameter as the control its reading asks for. Returns its new normalized value.
pub(in crate::app) fn param_cell(
    ui: &mut Ui,
    t: &Tokens,
    id: &str,
    p: &EditorParam,
    name: &str,
) -> (El, Option<f32>) {
    let readout = if p.display.is_empty() {
        format!("{:.0}%", p.norm * 100.0)
    } else {
        p.display.clone()
    };
    let kind = param_kind(&p.name, &readout);
    let bipolar = kind == ParamKind::Bar && p.taper.range().0 < 0.0;
    let mut val = f64::from(p.norm);
    let parseable = p.taper != EditorTaper::Unit || p.display.ends_with('%');
    let taper = p.taper;
    let fallback_unit = parseable.then(|| split_unit(&p.display));
    let changed = {
        let mut sv = ScalarValue::new(format!("{id}-p-{}", p.id), &mut val, 0.0..=1.0)
            .label(name.to_owned())
            .default(f64::from(p.default_norm))
            .bipolar(bipolar)
            .format_with(move |_| readout.clone());
        sv = if let Some(unit) = fallback_unit {
            sv.parse_with(move |s| typed_norm(taper, &unit, s))
        } else {
            sv.no_parse()
        };
        ui::param(ui, t, kind, &mut sv, None)
    };
    (changed.el, changed.changed.then_some(val as f32))
}

fn split_num_unit(s: &str) -> (&str, &str) {
    let s = s.trim();
    let end = s
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
        .unwrap_or(s.len());
    s.split_at_checked(end)
        .map_or((s, ""), |(n, u)| (n, u.trim()))
}

fn split_unit(display: &str) -> String {
    split_num_unit(display).1.to_ascii_lowercase()
}

/// The normalized value of what was typed into `p`: a number in the unit shown, or with its own.
fn typed_norm(taper: EditorTaper, fallback_unit: &str, s: &str) -> Option<f64> {
    let (number, unit) = split_num_unit(s);
    let unit = if unit.is_empty() { fallback_unit } else { unit };
    let scale = if unit.eq_ignore_ascii_case("k")
        || unit.eq_ignore_ascii_case("khz")
        || unit.eq_ignore_ascii_case("s")
    {
        1000.0
    } else if unit == "%" {
        0.01
    } else {
        1.0
    };
    let phys = number.parse::<f32>().ok()? * scale;
    Some(f64::from(taper.norm(phys)))
}

/// A level in dB, a spoken value (Hz, ms, a ratio, a Q), or a share.
#[must_use]
fn param_kind(name: &str, readout: &str) -> ParamKind {
    let trimmed = readout.trim();
    if trimmed.ends_with("dB") {
        ParamKind::Level
    } else if is_spoken(name, readout) || trimmed.ends_with(":1") || name == "Resonance" {
        ParamKind::Box
    } else {
        ParamKind::Bar
    }
}

// ---- The maths of the plots ---------------------------------------------------------------------

fn hz_x(hz: f32) -> f64 {
    (f64::from(hz).max(1.0) / HZ.0).ln() / (HZ.1 / HZ.0).ln()
}

fn x_hz(x: f64) -> f32 {
    (HZ.0 * (HZ.1 / HZ.0).powf(x)) as f32
}

/// The height of `db` from the top, held inside.
fn db_y(db: f64, top: f64, floor: f64) -> f64 {
    ((top - db) / (top - floor)).clamp(0.0, 1.0)
}

fn samples(f: impl Fn(f64) -> f64) -> Vec<(f64, f64)> {
    (0..=CURVE_SAMPLES)
        .map(|i| i as f64 / CURVE_SAMPLES as f64)
        .map(|x| (x, f(x)))
        .collect()
}

fn over_hz(f: impl Fn(f64) -> f64) -> Vec<(f64, f64)> {
    samples(|x| f(f64::from(x_hz(x))))
}

/// The labels that do not stand on the edge.
fn inner(ticks: Vec<(f32, String)>) -> Vec<(f32, String)> {
    ticks
        .into_iter()
        .filter(|(at, _)| (0.01..0.99).contains(at))
        .collect()
}

fn named(ticks: &[(f32, &str)]) -> Vec<(f32, String)> {
    ticks.iter().map(|&(at, s)| (at, s.to_owned())).collect()
}

/// The level out of a compressor for `x` in, with a soft knee.
fn compressed(x: f64, threshold: f64, ratio: f64, knee: f64) -> f64 {
    let over = x - threshold;
    let slope = 1.0 / ratio.max(1.0) - 1.0;
    if 2.0 * over <= -knee {
        x
    } else if 2.0 * over < knee {
        x + slope * (over + knee / 2.0).powi(2) / (2.0 * knee)
    } else {
        x + slope * over
    }
}

/// A console EQ keeps its passes off at the end of their range.
fn pass_is_on(pass: usize, p: &EditorParam) -> bool {
    if pass == 0 {
        p.norm > 0.01
    } else {
        p.norm < 0.99
    }
}

fn pass_name(pass: usize) -> &'static str {
    if pass == 0 { "High pass" } else { "Low pass" }
}

fn pass_reading(pass: usize, p: &EditorParam) -> String {
    if pass_is_on(pass, p) {
        p.display.clone()
    } else {
        "Off".to_owned()
    }
}

/// The two passes of a console EQ: 18 dB per octave up from the low end, 12 dB down to the high one.
fn pass_db(pass: usize, hz: f32, at: f64) -> f64 {
    let of = |pass, stages, q: f32| {
        EditorFilterShape {
            pass,
            stages,
            damping: [1.0 / q, 1.0, 1.0],
            band_2v1: false,
        }
        .response_db(hz, q, at)
    };
    if pass == 0 {
        of(EditorPass::High, 0, 1.0) + of(EditorPass::High, 1, 1.0)
    } else {
        of(EditorPass::Low, 1, (1.0 / SQRT_2) as f32)
    }
}

/// Time along a plot, drawn wider where it is short: a pre-delay and a long tail fit one picture, and
/// the scale stands still while a point on it moves.
#[derive(Clone, Copy)]
struct TimeScale {
    longest: f64,
}

impl TimeScale {
    fn x(self, ms: f64) -> f64 {
        (ms / self.longest).clamp(0.0, 1.0).sqrt()
    }

    fn ms(self, x: f64) -> f64 {
        x * x * self.longest
    }

    fn marks(self) -> impl Iterator<Item = f64> {
        [100.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0, 20_000.0]
            .into_iter()
            .filter(move |&ms| ms < self.longest)
    }

    fn grid(self) -> Vec<f64> {
        self.marks().map(|ms| self.x(ms)).collect()
    }

    fn ticks(self) -> Vec<(f32, String)> {
        self.marks()
            .map(|ms| {
                let s = if ms < 1000.0 {
                    format!("{ms:.0} ms")
                } else {
                    format!("{:.0} s", ms / 1000.0)
                };
                (self.x(ms) as f32, s)
            })
            .collect()
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn every_engine_effect_has_one_family() {
        for (kind, family) in [
            ("EQ", "EQ"),
            ("Console EQ", "EQ"),
            #[cfg(feature = "compat")]
            ("Solid EQ", "EQ"),
            ("Freq Shift", "Modulation"),
            ("LP Filter", "Filter"),
            ("Cascade Filter", "Filter"),
            ("Auto-Wah", "Filter"),
            ("Compressor", "Dynamics"),
            ("Channel Strip", "Dynamics"),
            ("Gate", "Dynamics"),
            ("Gater", "Modulation"),
            ("Comb", "Modulation"),
            ("Combo Reverb", "Space"),
            ("Dual Delay", "Space"),
            ("Tape Saturator", "Drive"),
            ("High-Gain Amp", "Drive"),
            ("Chorus", "Modulation"),
            ("Stereo", "Utility"),
            ("Gain", "Utility"),
        ] {
            assert_eq!(effect_family(kind), family, "{kind}");
        }
    }

    #[test]
    fn a_value_is_a_level_a_spoken_number_or_a_share() {
        for (name, readout, kind) in [
            ("Makeup", "+3.0 dB", ParamKind::Level),
            ("Cutoff", "2.40 kHz", ParamKind::Box),
            ("Attack", "12 ms", ParamKind::Box),
            ("Low Q", "1.41", ParamKind::Box),
            ("Ratio", "4.0:1", ParamKind::Box),
            ("Mix", "50%", ParamKind::Bar),
            ("Pan", "C", ParamKind::Bar),
        ] {
            assert_eq!(param_kind(name, readout), kind, "{name} {readout}");
        }
    }

    #[test]
    fn typing_takes_the_unit_shown_or_its_own() {
        let cutoff = EditorParam {
            name: "Cutoff".into(),
            display: "2.40 kHz".into(),
            taper: EditorTaper::Log {
                lo: 20.0,
                hi: 20_000.0,
            },
            ..EditorParam::default()
        };
        let unit = split_unit(&cutoff.display);
        let hz = |s: &str| {
            typed_norm(cutoff.taper, &unit, s).map(|n| cutoff.taper.phys(n as f32).round())
        };
        assert_eq!(hz("1.5"), Some(1500.0));
        assert_eq!(hz("300 Hz"), Some(300.0));
        assert_eq!(hz("3k"), Some(3000.0));
        assert_eq!(hz("loud"), None);
    }

    #[test]
    fn a_compressor_is_straight_below_its_threshold_and_flat_above() {
        for knee in [0.0, 6.0] {
            assert!((compressed(-50.0, -24.0, 4.0, knee) + 50.0).abs() < 1e-9);
            assert!((compressed(0.0, -24.0, 4.0, knee) + 18.0).abs() < 1e-9);
            // No step at either end of the knee.
            for edge in [-24.0 - knee / 2.0, -24.0 + knee / 2.0] {
                let step = compressed(edge + 1e-6, -24.0, 4.0, knee)
                    - compressed(edge - 1e-6, -24.0, 4.0, knee);
                assert!(step.abs() < 1e-5, "knee {knee}: {step}");
            }
        }
    }

    #[test]
    fn at_most_four_values_show_without_more() {
        let names = [
            "Threshold",
            "Ratio",
            "Attack",
            "Release",
            "Knee",
            "Makeup",
            "Mix",
            "Output",
        ];
        let fx = EditorEffectSlot {
            kind: "Compressor".into(),
            params: names
                .iter()
                .zip(0u16..)
                .map(|(n, id)| EditorParam {
                    id,
                    name: (*n).into(),
                    ..EditorParam::default()
                })
                .collect(),
            ..EditorEffectSlot::default()
        };
        assert_eq!(keys(&fx), [0, 1, 5, 6]);
    }

    #[test]
    fn a_time_stands_where_the_hand_reads_it() {
        let scale = TimeScale { longest: 8000.0 };
        for ms in [1.0, 40.0, 750.0, 8000.0] {
            assert!((scale.ms(scale.x(ms)) - ms).abs() < 1e-6 * ms);
        }
    }
}
