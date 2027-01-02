//! The sources a modulation route reads, and the laws it moves by.

/// A sum of live sources, as a macro knob and what moves it:
/// `base + Σ amount × input × Π factors`. [`Source::Blend`] reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Blend {
    pub base: f32,
    pub terms: Vec<Term>,
}

/// One input of a [`Blend`]: its source through a table, scaled.
#[derive(Clone, Debug, PartialEq)]
pub struct Term {
    pub input: Transfer,
    pub amount: f32,
    pub factors: Vec<Factor>,
}

/// A live multiplier: `1 − depth + depth × t` (`1 + depth × t` for a
/// negative depth), `t` its source through its table.
#[derive(Clone, Debug, PartialEq)]
pub struct Factor {
    pub input: Transfer,
    pub depth: f32,
}

impl Factor {
    /// The multiplier for the table's output `t`.
    #[must_use]
    pub fn at(&self, t: f32) -> f32 {
        let d = self.depth;
        if d < 0.0 {
            1.0 + d * t
        } else {
            1.0 - d + d * t
        }
    }
}

/// A source through a transfer table: `table` holds the outputs for evenly
/// spaced inputs 0..=1, read with linear interpolation (or held, `stepped`);
/// an LFO enters as
/// `(x + 1)/2`. Its source is never itself shaped.
///
/// The output is used as is, in the domain the route that reads it consumes
/// (a pitch or sample-start route reads -1..=1, a gain 0..=1): the engine
/// converts no polarity, so a translator emits each table in its route's domain.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transfer {
    pub source: Source,
    pub table: Vec<f32>,
    /// Seconds of a one-pole after the table (0: none): the output reaches
    /// `1 − e^−1` of a step in this long. Read for an LFO source, from the
    /// LFO's own past, so it needs no state and follows the tempo.
    pub smooth_s: f32,
    /// Each point holds until the next: `x` reads point `⌊(len − 1)·x⌋`,
    /// never between two, so a 14-bit source steps where a 7-bit one would.
    pub stepped: bool,
}

/// Taps of [`Transfer::smoothed`] over five time constants.
const SMOOTH_TAPS: usize = 20;

/// Step multiplier `5 / (SMOOTH_TAPS - 1)` for [`Transfer::smoothed`].
const SMOOTH_STEP: f32 = 5.0 / (SMOOTH_TAPS - 1) as f32;

/// Normalized trapezoidal weights `end_j * exp(-5 * j / 19) / norm` for
/// [`Transfer::smoothed`]. Because `-back / smooth_s = -5 * j / 19`, the
/// weights are compile-time constants independent of `smooth_s`, eliminating
/// 20 `exp()` calls and 21 divisions per evaluation.
const SMOOTH_WEIGHTS: [f32; SMOOTH_TAPS] = [
    1.317_122_9e-1,
    2.024_735_5e-1,
    1.556_253_3e-1,
    1.196_168_2e-1,
    9.193_994e-2,
    7.066_693e-2,
    5.431_605e-2,
    4.174_843e-2,
    3.208_87e-2,
    2.466_403_5e-2,
    1.895_728_3e-2,
    1.457_095_7e-2,
    1.119_953_7e-2,
    8.608_194e-3,
    6.616_434_5e-3,
    5.085_527_4e-3,
    3.908_840_7e-3,
    3.004_415_2e-3,
    2.309_255_2e-3,
    8.874_705e-4,
];

impl Transfer {
    /// The output smoothed by [`Self::smooth_s`]: `at(back)` is the table's
    /// output `back` seconds ago, averaged under `e^(−back/τ)` (a one-pole's
    /// impulse response) over five time constants.
    #[inline]
    pub fn smoothed(&self, mut at: impl FnMut(f32) -> Option<f32>) -> Option<f32> {
        if self.smooth_s <= 0.0 {
            return at(0.0);
        }
        let dt = self.smooth_s * SMOOTH_STEP;
        let mut sum = 0.0f32;
        for (j, &w) in SMOOTH_WEIGHTS.iter().enumerate() {
            sum = w.mul_add(at(dt * j as f32)?, sum);
        }
        Some(sum)
    }
    /// The table's output for `x`, clamped to 0..=1; an empty table passes
    /// `x` through.
    #[must_use]
    pub fn apply(&self, x: f32) -> f32 {
        let Some(last) = self.table.len().checked_sub(1) else {
            return x;
        };
        let at = x.clamp(0.0, 1.0) * last as f32;
        let i = (at as usize).min(last);
        if self.stepped {
            return self.table.get(i).copied().unwrap_or(x);
        }
        let (a, b) = (
            self.table.get(i).copied().unwrap_or(x),
            self.table
                .get(i + 1)
                .or(self.table.get(i))
                .copied()
                .unwrap_or(x),
        );
        a + (b - a) * (at - i as f32)
    }
}

/// How a modulation route scales an envelope stage's duration `t` (ms) by
/// `m = 1 − (1 − x)·|intensity|` (`x` on 0..=1, inverted as `1 − x` when
/// `intensity < 0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimeScale {
    /// Linear duration scaling: `t · m^power`.
    Linear { power: u8 },
    /// Logarithmic knob scaling in `ln(t + floor_ms)`:
    /// `floor_ms · ((t + floor_ms) / floor_ms)^(m^power) − floor_ms`.
    LogKnob { floor_ms: f32, power: u8 },
}

/// How a volume modulation turns its source into gain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GainCurve {
    /// Linear in dB: `intensity ×` this many dB down at source 0.
    Decibels(f32),
    /// `(1 − (1 − x') × |intensity|)^power`, where `x' = 1 − x` when
    /// `intensity < 0`: the source pulls the gain down from unity by its
    /// depth, never boosting above unity; power 1 is linear in amplitude.
    Depth { power: u8 },
    /// [`Self::Depth`] at power 1 on `x²`; a negative intensity reads `1 − x²`.
    Squared,
    /// `1 − x × intensity`: the gain falls from unity as the source rises.
    Falling,
    /// [`Self::Depth`] at power 1 for an intensity of 0 or more, and
    /// `1 + x × intensity` below: the sign of the depth picks whether the
    /// gain falls as the source falls or as it rises.
    Signed,
}

impl GainCurve {
    /// Linear gain for source value `x` (0..=1) at `intensity`.
    #[must_use]
    pub fn gain(self, intensity: f32, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Self::Decibels(range) => 10f32.powf(-range * intensity * (1.0 - x) / 20.0),
            Self::Depth { power } => {
                let x = if intensity < 0.0 { 1.0 - x } else { x };
                (1.0 - (1.0 - x) * intensity.abs())
                    .max(0.0)
                    .powi(i32::from(power))
            }
            Self::Squared => {
                let x = if intensity < 0.0 { 1.0 - x * x } else { x * x };
                (1.0 - (1.0 - x) * intensity.abs()).max(0.0)
            }
            Self::Falling => (1.0 - x * intensity).max(0.0),
            Self::Signed if intensity < 0.0 => (1.0 + x * intensity).max(0.0),
            Self::Signed => (1.0 - (1.0 - x) * intensity).max(0.0),
        }
    }
}

/// A power of two as a sampler computes it: exactly, or as
/// `2^n·(1 + f − c·(f − f²))` for `x = n + f` (`f` in 0..1), a quadratic
/// exact at whole octaves and up to 4.6 cents flat between them for
/// `c = 0.33971`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Exp2 {
    Exact,
    Quadratic { c: f32 },
}

impl Exp2 {
    #[must_use]
    pub fn of(self, x: f64) -> f64 {
        match self {
            Self::Exact => x.exp2(),
            Self::Quadratic { c } => {
                let n = x.floor();
                let f = x - n;
                n.exp2() * (1.0 + f - f64::from(c) * (f - f * f))
            }
        }
    }
}

/// Maximum number of inline knots in a zero-allocation [`MsegCurve`].
pub const MAX_MSEG_KNOTS: usize = 32;

/// Exponential bow steepness matching `morf-kit-curve::model::SHAPE_STEEP` 1:1.
const MSEG_SHAPE_STEEP: f64 = 24.0;

/// Segment interpolation law from an [`MsegKnot`] to the next knot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MsegMode {
    /// Straight line between adjacent knots.
    Linear,
    /// Exponentially bowed curve (`SHAPE_STEEP = 24.0`) controlled by `tension`.
    #[default]
    Smooth,
    /// Half-cosine S-curve eased in phase by `tension`.
    SCurve,
    /// Holds this knot's `y` value flat until the next knot.
    Hold,
    /// Left-continuous step: holds `a.y` for `u < 1.0`, jumps to `b.y` at `u >= 1.0`.
    Step,
}

impl MsegMode {
    /// Converts a wire/UI mode code (`0=Linear, 1=Smooth, 2=SCurve, 3=Hold, 4=Step`).
    #[must_use]
    pub const fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Linear,
            2 => Self::SCurve,
            3 => Self::Hold,
            4 => Self::Step,
            _ => Self::Smooth,
        }
    }

    /// Converts this segment mode to its wire/UI code (`0..=4`).
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Linear => 0,
            Self::Smooth => 1,
            Self::SCurve => 2,
            Self::Hold => 3,
            Self::Step => 4,
        }
    }
}

/// One control point on an [`MsegCurve`].
///
/// Coordinates are normalized: `x` in `0.0..=1.0`, bipolar `y` in `-1.0..=1.0`,
/// and segment bow `tension` in `-1.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MsegKnot {
    pub x: f32,
    pub y: f32,
    pub tension: f32,
    pub mode: MsegMode,
}

impl Default for MsegKnot {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            tension: 0.0,
            mode: MsegMode::Linear,
        }
    }
}

impl MsegKnot {
    /// Constructs one MSEG curve knot.
    #[must_use]
    pub const fn new(x: f32, y: f32, tension: f32, mode: MsegMode) -> Self {
        Self {
            x,
            y,
            tension,
            mode,
        }
    }
}

#[inline]
fn sanitize_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn sanitize_bipolar(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// Exponential shaping matching `morf-kit-curve::model::shape` 1:1.
#[inline]
fn mseg_shape(u: f32, tension: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    let k = f64::from(sanitize_bipolar(tension)) * MSEG_SHAPE_STEEP;
    if k.abs() < 1e-3 {
        u
    } else {
        ((k * f64::from(u)).exp_m1() / k.exp_m1()).clamp(0.0, 1.0) as f32
    }
}

/// Half-cosine S-curve matching `morf-kit-curve::model::half_cosine` 1:1.
#[inline]
fn mseg_half_cosine(u: f32, tension: f32) -> f32 {
    0.5 - 0.5 * (std::f32::consts::PI * mseg_shape(u, tension)).cos()
}

/// Pure-data identifier for a curated MSEG shape preset (zero function pointers in IR).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MsegPresetKind {
    Sine,
    Triangle,
    SawDown,
    SawUp,
    Square,
    Pulse25,
    HalfSine,
    Trapezoid,
    SharkFin,
    RiseCurve,
    FallCurve,
    Pluck,
    DuckingPump,
    Stairs4,
    Stairs8,
    TranceGate8,
}

/// Curated MSEG preset descriptor `(category, name, kind)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MsegPresetEntry {
    pub category: &'static str,
    pub name: &'static str,
    pub kind: MsegPresetKind,
}

impl MsegPresetEntry {
    /// Materializes the preset's [`MsegCurve`].
    #[must_use]
    pub fn build(self) -> MsegCurve {
        match self.kind {
            MsegPresetKind::Sine => MsegCurve::sine(),
            MsegPresetKind::Triangle => MsegCurve::triangle(),
            MsegPresetKind::SawDown => MsegCurve::saw(),
            MsegPresetKind::SawUp => MsegCurve::ramp(),
            MsegPresetKind::Square => MsegCurve::square_half(),
            MsegPresetKind::Pulse25 => MsegCurve::pulse_25(),
            MsegPresetKind::HalfSine => MsegCurve::half_sine(),
            MsegPresetKind::Trapezoid => MsegCurve::trapezoid(),
            MsegPresetKind::SharkFin => MsegCurve::shark_fin(),
            MsegPresetKind::RiseCurve => MsegCurve::rise_curve(),
            MsegPresetKind::FallCurve => MsegCurve::fall_curve(),
            MsegPresetKind::Pluck => MsegCurve::pluck(),
            MsegPresetKind::DuckingPump => MsegCurve::pump(),
            MsegPresetKind::Stairs4 => MsegCurve::step_4(),
            MsegPresetKind::Stairs8 => MsegCurve::step_8(),
            MsegPresetKind::TranceGate8 => MsegCurve::trance_gate_8(),
        }
    }
}

/// Inline, zero-allocation playable MSEG LFO curve (`Copy` for RT-paranoid safety).
///
/// Active knots live in `knots[..len]` sorted monotonically by `x` in `0.0..=1.0`,
/// with bipolar outputs `y` in `-1.0..=1.0`.
#[derive(Clone, Copy, Debug)]
pub struct MsegCurve {
    pub len: u8,
    pub knots: [MsegKnot; MAX_MSEG_KNOTS],
}

impl PartialEq for MsegCurve {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Default for MsegCurve {
    fn default() -> Self {
        Self::sine()
    }
}

impl MsegCurve {
    /// Active knots slice (`0..=MAX_MSEG_KNOTS`).
    #[must_use]
    pub fn as_slice(&self) -> &[MsegKnot] {
        let count = usize::from(self.len).min(MAX_MSEG_KNOTS);
        self.knots.get(..count).unwrap_or(&[])
    }

    /// Number of active knots.
    #[must_use]
    pub fn len(&self) -> usize {
        usize::from(self.len).min(MAX_MSEG_KNOTS)
    }

    /// Whether the curve contains zero active knots.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Builds a sanitized, monotonically sorted inline curve from `knots` with zero heap allocation.
    ///
    /// Clamps coordinates to finite bounds (`x` in `0.0..=1.0`, `y` and `tension` in `-1.0..=1.0`),
    /// caps at [`MAX_MSEG_KNOTS`], and pads fewer than two knots to a flat two-knot span.
    #[must_use]
    pub fn from_knots(knots: &[MsegKnot]) -> Self {
        let mut out = [MsegKnot::default(); MAX_MSEG_KNOTS];
        let mut n = 0usize;
        for &raw in knots.iter().take(MAX_MSEG_KNOTS) {
            let k = MsegKnot {
                x: sanitize_unit(raw.x),
                y: sanitize_bipolar(raw.y),
                tension: sanitize_bipolar(raw.tension),
                mode: raw.mode,
            };
            // Stable inline insertion sort by x (zero heap allocation, K <= 32).
            let mut pos = n;
            while pos > 0 {
                let prev = out.get(pos - 1).copied().unwrap_or_default();
                if prev.x.total_cmp(&k.x).is_gt() {
                    if let Some(dst) = out.get_mut(pos) {
                        *dst = prev;
                    }
                    pos -= 1;
                } else {
                    break;
                }
            }
            if let Some(dst) = out.get_mut(pos) {
                *dst = k;
            }
            n += 1;
        }
        if n == 0 {
            if let Some(dst) = out.get_mut(0) {
                *dst = MsegKnot::new(0.0, 0.0, 0.0, MsegMode::Linear);
            }
            if let Some(dst) = out.get_mut(1) {
                *dst = MsegKnot::new(1.0, 0.0, 0.0, MsegMode::Linear);
            }
            n = 2;
        } else if n == 1 {
            let y = out.first().map_or(0.0, |k| k.y);
            if let Some(dst) = out.get_mut(0) {
                *dst = MsegKnot::new(0.0, y, 0.0, MsegMode::Linear);
            }
            if let Some(dst) = out.get_mut(1) {
                *dst = MsegKnot::new(1.0, y, 0.0, MsegMode::Linear);
            }
            n = 2;
        }
        Self {
            len: n as u8,
            knots: out,
        }
    }

    /// Evaluates the curve at normalized phase `phase`, returning a finite bipolar value in `-1.0..=1.0`.
    ///
    /// Phases in `0.0..=1.0` evaluate directly (preserving the right endpoint at `1.0`);
    /// out-of-range finite phases wrap modulo `1.0`, and non-finite phases evaluate at `0.0`.
    #[must_use]
    pub fn eval(&self, phase: f32) -> f32 {
        let knots = self.as_slice();
        let Some(first) = knots.first() else {
            return 0.0;
        };
        let Some(last) = knots.last() else {
            return 0.0;
        };
        if knots.len() == 1 || !phase.is_finite() {
            return sanitize_bipolar(first.y);
        }
        let x = if (0.0..=1.0).contains(&phase) {
            phase
        } else {
            let wrapped = phase.rem_euclid(1.0);
            if wrapped >= 1.0 || wrapped < 0.0 {
                0.0
            } else {
                wrapped
            }
        };
        if x <= first.x {
            return sanitize_bipolar(first.y);
        }
        if x >= last.x {
            return sanitize_bipolar(last.y);
        }
        let last_seg = knots.len() - 2;
        let idx = knots.partition_point(|k| k.x <= x);
        let seg = idx.saturating_sub(1).min(last_seg);
        let (Some(&a), Some(&b)) = (knots.get(seg), knots.get(seg + 1)) else {
            return 0.0;
        };
        let span = b.x - a.x;
        if span <= 1e-7 {
            return sanitize_bipolar(b.y);
        }
        let u = ((x - a.x) / span).clamp(0.0, 1.0);
        let raw = match a.mode {
            MsegMode::Linear => a.y + (b.y - a.y) * u,
            MsegMode::Smooth => a.y + (b.y - a.y) * mseg_shape(u, a.tension),
            MsegMode::SCurve => a.y + (b.y - a.y) * mseg_half_cosine(u, a.tension),
            MsegMode::Hold => a.y,
            MsegMode::Step => {
                if u >= 1.0 {
                    b.y
                } else {
                    a.y
                }
            }
        };
        sanitize_bipolar(raw)
    }

    /// Returns the index of the active segment spanning `x` (`0..len.saturating_sub(1)`).
    #[must_use]
    pub fn segment_at(&self, x: f32) -> usize {
        let knots = self.as_slice();
        if knots.len() <= 2 {
            return 0;
        }
        let last_seg = knots.len() - 2;
        let idx = knots.partition_point(|k| k.x <= x);
        idx.saturating_sub(1).min(last_seg)
    }

    /// Smooth sine preset (`0 -> +1 -> -1 -> 0` with `SCurve` segments).
    #[must_use]
    pub fn sine() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, 0.0, 0.0, MsegMode::SCurve),
            MsegKnot::new(0.25, 1.0, 0.0, MsegMode::SCurve),
            MsegKnot::new(0.75, -1.0, 0.0, MsegMode::SCurve),
            MsegKnot::new(1.0, 0.0, 0.0, MsegMode::SCurve),
        ])
    }

    /// Linear triangle preset matching [`Wave::Triangle`] (`0 -> +1 -> -1 -> 0`).
    #[must_use]
    pub fn triangle() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, 0.0, 0.0, MsegMode::Linear),
            MsegKnot::new(0.25, 1.0, 0.0, MsegMode::Linear),
            MsegKnot::new(0.75, -1.0, 0.0, MsegMode::Linear),
            MsegKnot::new(1.0, 0.0, 0.0, MsegMode::Linear),
        ])
    }

    /// Falling linear sawtooth preset matching [`Wave::Saw`] (`1 - 2p`).
    #[must_use]
    pub fn saw() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, 1.0, 0.0, MsegMode::Linear),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Linear),
        ])
    }

    /// Rising linear ramp preset matching [`Wave::Ramp`] (`2p - 1`).
    #[must_use]
    pub fn ramp() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, -1.0, 0.0, MsegMode::Linear),
            MsegKnot::new(1.0, 1.0, 0.0, MsegMode::Linear),
        ])
    }

    /// Variable-width square pulse preset matching [`Wave::Square`] (`+1` for `p < width`, `-1` after).
    #[must_use]
    pub fn square(width: f32) -> Self {
        let w = if width.is_finite() {
            width.clamp(0.01, 0.99)
        } else {
            0.5
        };
        Self::from_knots(&[
            MsegKnot::new(0.0, 1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(w, -1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Hold),
        ])
    }

    /// 50% duty square preset (`square(0.5)`).
    #[must_use]
    pub fn square_half() -> Self {
        Self::square(0.5)
    }

    /// 25% duty pulse preset (`square(0.25)`).
    #[must_use]
    pub fn pulse_25() -> Self {
        Self::square(0.25)
    }

    /// Smooth half-sine arch (`-1 -> +1 -> -1` with `SCurve` segments).
    #[must_use]
    pub fn half_sine() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, -1.0, 0.0, MsegMode::SCurve),
            MsegKnot::new(0.5, 1.0, 0.0, MsegMode::SCurve),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Linear),
        ])
    }

    /// Trapezoid preset (linear rise, flat high plateau, linear fall, flat low floor).
    #[must_use]
    pub fn trapezoid() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, -1.0, 0.0, MsegMode::Linear),
            MsegKnot::new(0.2, 1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.5, 1.0, 0.0, MsegMode::Linear),
            MsegKnot::new(0.7, -1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Linear),
        ])
    }

    /// Shark-fin preset (bowed rise to peak followed by sharp linear drop).
    #[must_use]
    pub fn shark_fin() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, -1.0, -0.45, MsegMode::Smooth),
            MsegKnot::new(0.75, 1.0, 0.0, MsegMode::Linear),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Linear),
        ])
    }

    /// Exponential rise curve (`-1 -> +1`).
    #[must_use]
    pub fn rise_curve() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, -1.0, 0.35, MsegMode::Smooth),
            MsegKnot::new(1.0, 1.0, 0.0, MsegMode::Linear),
        ])
    }

    /// Exponential fall curve (`+1 -> -1`).
    #[must_use]
    pub fn fall_curve() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, 1.0, -0.35, MsegMode::Smooth),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Linear),
        ])
    }

    /// Percussive pluck preset (fast transient rise + exponential curved decay).
    #[must_use]
    pub fn pluck() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, -1.0, 0.0, MsegMode::Linear),
            MsegKnot::new(0.02, 1.0, -0.35, MsegMode::Smooth),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Linear),
        ])
    }

    /// Sidechain ducking pump preset (curved swell from `-1` to `+1` then reset).
    #[must_use]
    pub fn pump() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, -1.0, -0.25, MsegMode::Smooth),
            MsegKnot::new(0.75, 1.0, 0.0, MsegMode::Smooth),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Linear),
        ])
    }

    /// Four-step rhythmic `Hold` staircase sequence.
    #[must_use]
    pub fn step_4() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, 1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.25, 0.25, 0.0, MsegMode::Hold),
            MsegKnot::new(0.5, -0.25, 0.0, MsegMode::Hold),
            MsegKnot::new(0.75, -1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Hold),
        ])
    }

    /// Eight-step rhythmic `Hold` staircase sequence.
    #[must_use]
    pub fn step_8() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, 1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.125, 0.5, 0.0, MsegMode::Hold),
            MsegKnot::new(0.25, -0.5, 0.0, MsegMode::Hold),
            MsegKnot::new(0.375, 0.75, 0.0, MsegMode::Hold),
            MsegKnot::new(0.5, -1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.625, 0.25, 0.0, MsegMode::Hold),
            MsegKnot::new(0.75, -0.25, 0.0, MsegMode::Hold),
            MsegKnot::new(0.875, -0.75, 0.0, MsegMode::Hold),
            MsegKnot::new(1.0, -0.75, 0.0, MsegMode::Hold),
        ])
    }

    /// Eight-step rhythmic trance gate sequence (`+1` open / `-1` closed `Hold` steps).
    #[must_use]
    pub fn trance_gate_8() -> Self {
        Self::from_knots(&[
            MsegKnot::new(0.0, 1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.125, -1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.25, 1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.375, 1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.5, -1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.625, 1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.75, -1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(0.875, 1.0, 0.0, MsegMode::Hold),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Hold),
        ])
    }

    /// Curated built-in MSEG shape preset bank `(category, name, constructor)`.
    #[must_use]
    pub const fn presets() -> &'static [MsegPresetEntry] {
        &[
            MsegPresetEntry {
                category: "Classic",
                name: "Sine",
                kind: MsegPresetKind::Sine,
            },
            MsegPresetEntry {
                category: "Classic",
                name: "Triangle",
                kind: MsegPresetKind::Triangle,
            },
            MsegPresetEntry {
                category: "Classic",
                name: "Saw Down",
                kind: MsegPresetKind::SawDown,
            },
            MsegPresetEntry {
                category: "Classic",
                name: "Saw Up",
                kind: MsegPresetKind::SawUp,
            },
            MsegPresetEntry {
                category: "Classic",
                name: "Square",
                kind: MsegPresetKind::Square,
            },
            MsegPresetEntry {
                category: "Classic",
                name: "Pulse 25%",
                kind: MsegPresetKind::Pulse25,
            },
            MsegPresetEntry {
                category: "Classic",
                name: "Half Sine",
                kind: MsegPresetKind::HalfSine,
            },
            MsegPresetEntry {
                category: "Classic",
                name: "Trapezoid",
                kind: MsegPresetKind::Trapezoid,
            },
            MsegPresetEntry {
                category: "Classic",
                name: "Shark Fin",
                kind: MsegPresetKind::SharkFin,
            },
            MsegPresetEntry {
                category: "Envelopes / Ducking",
                name: "Rise Curve",
                kind: MsegPresetKind::RiseCurve,
            },
            MsegPresetEntry {
                category: "Envelopes / Ducking",
                name: "Fall Curve",
                kind: MsegPresetKind::FallCurve,
            },
            MsegPresetEntry {
                category: "Envelopes / Ducking",
                name: "Pluck",
                kind: MsegPresetKind::Pluck,
            },
            MsegPresetEntry {
                category: "Envelopes / Ducking",
                name: "Ducking Pump",
                kind: MsegPresetKind::DuckingPump,
            },
            MsegPresetEntry {
                category: "Steps / Gates",
                name: "Stairs 4",
                kind: MsegPresetKind::Stairs4,
            },
            MsegPresetEntry {
                category: "Steps / Gates",
                name: "Stairs 8",
                kind: MsegPresetKind::Stairs8,
            },
            MsegPresetEntry {
                category: "Steps / Gates",
                name: "Trance Gate 8",
                kind: MsegPresetKind::TranceGate8,
            },
        ]
    }

    /// Resolves a curated MSEG shape preset by name (case-insensitive, with shorthand aliases).
    #[must_use]
    pub fn preset_by_name(name: &str) -> Option<Self> {
        let trimmed = name.trim();
        for &entry in Self::presets() {
            if entry.name.eq_ignore_ascii_case(trimmed) {
                return Some(entry.build());
            }
        }
        if trimmed.eq_ignore_ascii_case("saw") {
            Some(Self::saw())
        } else if trimmed.eq_ignore_ascii_case("ramp") {
            Some(Self::ramp())
        } else if trimmed.eq_ignore_ascii_case("pump") {
            Some(Self::pump())
        } else if trimmed.eq_ignore_ascii_case("step 4") || trimmed.eq_ignore_ascii_case("step_4") {
            Some(Self::step_4())
        } else if trimmed.eq_ignore_ascii_case("step 8") || trimmed.eq_ignore_ascii_case("step_8") {
            Some(Self::step_8())
        } else {
            None
        }
    }

    /// Returns the editable MSEG curve corresponding to any [`Wave`] (preserving custom
    /// [`Wave::Curve`] knots verbatim and converting analytic waves to matching presets).
    #[must_use]
    pub fn for_wave(wave: Wave) -> Self {
        match wave {
            Wave::Curve(curve) => curve,
            Wave::Triangle => Self::triangle(),
            Wave::Saw => Self::saw(),
            Wave::Ramp => Self::ramp(),
            Wave::Square { width } => Self::square(width),
            Wave::Sine
            | Wave::Random
            | Wave::SmoothRandom
            | Wave::Multi { .. }
            | Wave::Chaos { .. } => Self::sine(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Wave {
    Sine,
    Triangle,
    /// Falling: `1 − 2p`.
    Saw,
    /// Rising: `2p − 1`.
    Ramp,
    /// High for `width` of the cycle.
    Square {
        width: f32,
    },
    /// A new random level each half cycle.
    Random,
    /// Smooth C2 quintic Perlin/Hermite value noise interpolated across integer cycles.
    SmoothRandom,
    /// `−w0·sine + w1·saw(2p) + w2·triangle − w3·pulse(width) + w4·random
    /// + w5·ramp`, the saw rising twice a cycle, the triangle from −1 and
    /// the ramp falling once (`1 − 2p`); divided by `max(1, Σ|w|)` when
    /// `normalize`.
    Multi {
        weights: [f32; 6],
        width: f32,
        normalize: bool,
    },
    /// A chaotic `attractor` from (1, 1, 1), one Euler step a span of
    /// `step × rate` time units a second; its x times `scale`.
    Chaos {
        attractor: Attractor,
        step: f32,
        scale: f32,
    },
    /// Real playable inline MSEG curve (`Copy`, zero heap allocation on audio thread).
    Curve(MsegCurve),
}

/// A chaotic system's equations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Attractor {
    /// `x' = σ(y − x)`, `y' = x(ρ − z) − y`, `z' = xy − βz`.
    Lorenz { sigma: f32, rho: f32, beta: f32 },
    /// `x' = −y − z`, `y' = x + a·y`, `z' = b + z(x − c)`.
    Rossler { a: f32, b: f32, c: f32 },
}

/// Per-note expression dimension (CLAP note expression / MPE / VST3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoteExpr {
    /// Per-note pressure (falls back to channel aftertouch), `0..=1`.
    Pressure,
    /// Per-note brightness / MPE timbre (falls back to CC 74), `0..=1`.
    Brightness,
    /// Per-note vibrato depth (falls back to CC 1), `0..=1`.
    Vibrato,
    /// Per-note expression (falls back to CC 11), `0..=1`.
    Expression,
    /// Per-note pitch expression, normalized `semitones / 12.0` clamped to `-1..=1`.
    Tune,
    /// Per-note gain multiplier (`0..=4`, unity at 1.0).
    Gain,
    /// Per-note stereo pan (`-1..=1`).
    Pan,
}

/// An audio-rate envelope follower modulator in physical units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvelopeFollower {
    /// Attack time constant in milliseconds.
    pub attack_ms: f32,
    /// Release time constant in milliseconds.
    pub release_ms: f32,
    /// Adaptive baseline smoothing time in milliseconds (`0` disables adaption).
    pub adaption_ms: f32,
    /// Input gain boost in dB.
    pub gain_db: f32,
}

/// A per-note modulation source, 0..=1 unless noted.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Velocity,
    /// Note-off release velocity, 0..=1 (0.5 when a note-off carried none).
    ReleaseVelocity,
    Controller(u8),
    /// Controller `cc`, reading `start` (0..=127) until its first message
    /// on the channel arrives.
    ControllerFrom {
        cc: u8,
        start: u8,
    },
    /// The channel's pitch bend, −1..=1.
    PitchBend,
    /// The note's pressure: its own (a per-note expression, or polyphonic
    /// aftertouch on its key) once it has one, else its channel's (an MPE
    /// member channel's is its one note's).
    Pressure,
    /// Strict per-key / per-note polyphonic aftertouch (0..=1); never falls
    /// back to channel aftertouch.
    PolyPressure,
    /// Strict channel (monophonic) aftertouch (0..=1); never overridden by
    /// polyphonic aftertouch.
    ChannelPressure,
    /// A per-note expression dimension (CLAP/VST3/MPE), falling back to the
    /// matching channel controller when no per-note value was sent.
    NoteExpr(NoteExpr),
    /// A MIDI 2.0 per-note controller (RPNC when `registered`, assignable APNC
    /// otherwise), normalized `0..=1`; reads `0.0` until sent for the note.
    PerNoteCc {
        registered: bool,
        index: u8,
    },
    /// The note's key over 127.
    Key,
    /// The group's [`Group::envelopes`](crate::Group::envelopes) entry.
    Envelope(u8),
    /// The group's [`Group::shapers`](crate::Group::shapers) entry: its source through its table.
    Shaped(u8),
    /// The group's [`Group::lfos`](crate::Group::lfos) entry, −1..=1.
    Lfo(u8),
    /// The group's [`Group::blends`](crate::Group::blends) entry.
    Blend(u8),
    /// Always 1.
    #[default]
    Constant,
    /// The value a script sent this note for script modulator `id`,
    /// 0..=1 for unipolar targets; 0 until sent.
    Script(u16),
    /// The value a script sent this note for script modulator `id` on a
    /// bipolar route, −1..=1 (center 0 maps to 0.5 on unit/shaper domains);
    /// 0 until sent.
    ScriptBipolar(u16),
    /// Macro `n` of a scripted program, −1..=1 as its script sets it: the
    /// script writes it on script channel [`Source::MACRO_CHANNELS`]` + n`.
    Macro(u16),
    /// 1 at note-on, falling linearly to 0 after `span_ms` held; frozen at
    /// key-up, so a release sample is quieter the longer its key was held.
    HeldTime {
        span_ms: u32,
    },
    /// A value drawn once per note and held: 0..=1, or −1..=1 when `bipolar`.
    Random {
        bipolar: bool,
    },
    /// The playing zone's [`Zone::envelopes`](crate::Zone::envelopes) entry
    /// matching this slot, bipolar −1..=1; zones without one skip the route.
    ZoneEnvelope(u8),
    /// The group's [`Group::followers`](crate::Group::followers) entry,
    /// tracking audio amplitude in `0..=1`.
    EnvelopeFollower(u8),
    /// Deterministic per-note voice step `(ordinal % steps + 1) / steps` in `(0..=1]`.
    /// When `legato` is true, the step resets when no other notes are held.
    VoiceStep {
        steps: u8,
        legato: bool,
    },
}

impl Source {
    /// The first script channel a [`Source::Macro`] is sent on, above every
    /// "from script" modulator id.
    pub const MACRO_CHANNELS: u16 = 0x8000;

    /// The controller it reads, if any: a note expression's fallback CC too.
    #[must_use]
    pub fn controller(self) -> Option<u8> {
        match self {
            Self::Controller(cc) | Self::ControllerFrom { cc, .. } => Some(cc),
            Self::NoteExpr(NoteExpr::Brightness) => Some(74),
            Self::NoteExpr(NoteExpr::Vibrato) => Some(1),
            Self::NoteExpr(NoteExpr::Expression) => Some(11),
            _ => None,
        }
    }

    /// Whether it reads the same for the whole of a note (what the note
    /// started with), so a route can read it once at note-on.
    #[must_use]
    pub fn fixed_for_note(self) -> bool {
        matches!(
            self,
            Self::Velocity
                | Self::ReleaseVelocity
                | Self::Key
                | Self::Constant
                | Self::Random { .. }
                | Self::VoiceStep { .. }
        )
    }

    /// Whether this source produces a bipolar value in `−1..=1` that maps
    /// onto `0..=1` via `(x + 1) / 2` for unit targets and shaper tables.
    #[must_use]
    pub fn is_bipolar(self) -> bool {
        matches!(
            self,
            Self::Lfo(_)
                | Self::PitchBend
                | Self::NoteExpr(NoteExpr::Tune | NoteExpr::Pan)
                | Self::Random { bipolar: true }
                | Self::ZoneEnvelope(_)
                | Self::ScriptBipolar(_)
        )
    }

    /// The script channel it reads (a script modulator or a macro), if any.
    #[must_use]
    pub fn script_channel(self) -> Option<u16> {
        match self {
            Self::Script(id) | Self::ScriptBipolar(id) => Some(id),
            Self::Macro(n) => Some(Self::MACRO_CHANNELS.saturating_add(n)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Exp2, MAX_MSEG_KNOTS, MsegCurve, MsegKnot, MsegMode, Wave};

    #[test]
    fn the_quadratic_power_of_two_plays_a_two_semitone_bend_flat() {
        let law = Exp2::Quadratic { c: 0.33971 };
        let semitones = |st: f64| 12.0 * law.of(st / 12.0).log2();
        // Kontakt on a ±2 st route: full bend up and down, a quarter each way.
        for (st, heard) in [(2.0, 1.954), (-2.0, -1.958), (0.5, 0.480), (-0.5, -0.485)] {
            assert!(
                (semitones(st) - heard).abs() < 0.001,
                "{st}: {}",
                semitones(st)
            );
        }
        assert_eq!(law.of(1.0), 2.0);
        assert_eq!(Exp2::Exact.of(-1.0), 0.5);
    }

    #[test]
    fn curve_depth_negative_intensity_inverts_source_without_boosting() {
        use super::GainCurve as Curve;
        for power in [1u8, 3] {
            let c = Curve::Depth { power };
            // Positive depth: x=1 -> 1.0, x=0 -> (1 - d)^power.
            assert!((c.gain(0.5, 1.0) - 1.0).abs() < 1e-6);
            assert!((c.gain(0.5, 0.0) - 0.5f32.powi(i32::from(power))).abs() < 1e-6);
            // Negative depth inverts x -> 1 - x and scales by |d|:
            // x=0 -> 1.0, x=1 -> (1 - |d|)^power, never > 1.0.
            assert!((c.gain(-0.5, 0.0) - 1.0).abs() < 1e-6);
            assert!((c.gain(-0.5, 1.0) - 0.5f32.powi(i32::from(power))).abs() < 1e-6);
            assert!((c.gain(-1.0, 1.0) - 0.0).abs() < 1e-6);
            assert!((c.gain(-1.0, 0.0) - 1.0).abs() < 1e-6);
            for k in 0..=10 {
                let x = k as f32 / 10.0;
                assert!(c.gain(-1.0, x) <= 1.0 + 1e-6);
            }
        }
    }

    #[test]
    fn transfer_smoothed_matches_f64_exponential_oracle() {
        use super::{SMOOTH_TAPS, Transfer};

        let oracle = |smooth_s: f64, f: &dyn Fn(f64) -> f64| -> f64 {
            if smooth_s <= 0.0 {
                return f(0.0);
            }
            let (mut sum, mut norm) = (0.0f64, 0.0f64);
            for j in 0..SMOOTH_TAPS {
                let back = 5.0 * smooth_s * j as f64 / (SMOOTH_TAPS - 1) as f64;
                let end = if j == 0 || j == SMOOTH_TAPS - 1 {
                    0.5
                } else {
                    1.0
                };
                let w = end * (-back / smooth_s).exp();
                sum += w * f(back);
                norm += w;
            }
            sum / norm
        };

        for smooth_s in [0.0f32, 0.005, 0.076_895_3, 0.5, 2.0] {
            let t = Transfer {
                smooth_s,
                ..Transfer::default()
            };
            // Constant signal must be preserved to < 1e-6 (weights sum to 1).
            let got_const = t.smoothed(|_| Some(0.75));
            assert!(got_const.is_some_and(|v| (v - 0.75).abs() < 1e-6));

            // Sinusoidal signal against f64 trapezoidal exp(-back/tau) oracle.
            let got_sin = t.smoothed(|back| Some((3.7 * back + 0.4).sin()));
            let want_sin = oracle(f64::from(smooth_s), &|back| (3.7 * back + 0.4).sin());
            assert!(
                got_sin.is_some_and(|v| (f64::from(v) - want_sin).abs() < 1e-6),
                "smooth_s={smooth_s}: got={got_sin:?} want={want_sin}"
            );

            // Step response against f64 oracle.
            let got_step = t.smoothed(|back| Some(if back < 0.1 { 1.0 } else { 0.0 }));
            let want_step = oracle(f64::from(smooth_s), &|back| {
                if back < 0.1 { 1.0 } else { 0.0 }
            });
            assert!(
                got_step.is_some_and(|v| (f64::from(v) - want_step).abs() < 1e-6),
                "smooth_s={smooth_s}: got={got_step:?} want={want_step}"
            );

            // None short-circuit propagation.
            assert_eq!(t.smoothed(|_| None), None);
        }
    }

    #[test]
    fn mseg_curve_eval_matches_f64_oracle_all_modes() {
        const _: () = {
            const fn assert_copy<T: Copy>() {}
            assert_copy::<MsegMode>();
            assert_copy::<MsegKnot>();
            assert_copy::<MsegCurve>();
            assert_copy::<Wave>();
            assert_copy::<crate::Lfo>();
        };

        let oracle_shape = |u: f64, tension: f64| -> f64 {
            let u = u.clamp(0.0, 1.0);
            let k = tension.clamp(-1.0, 1.0) * 24.0;
            if k.abs() < 1e-3 {
                u
            } else {
                ((k * u).exp_m1() / k.exp_m1()).clamp(0.0, 1.0)
            }
        };

        // 1. Linear mode
        let lin = MsegCurve::from_knots(&[
            MsegKnot::new(0.0, -0.75, 0.0, MsegMode::Linear),
            MsegKnot::new(0.4, 0.5, 0.0, MsegMode::Linear),
            MsegKnot::new(1.0, -1.0, 0.0, MsegMode::Linear),
        ]);
        for i in 0..=100 {
            let p = i as f32 / 100.0;
            let got = f64::from(lin.eval(p));
            let pf = f64::from(p);
            let want = if pf <= 0.4 {
                -0.75 + 1.25 * (pf / 0.4)
            } else {
                0.5 - 1.5 * ((pf - 0.4) / 0.6)
            };
            assert!(
                (got - want).abs() < 1e-5,
                "Linear p={p}: got={got}, want={want}"
            );
        }

        // 2. Smooth mode across positive, negative, and near-zero tensions
        for tension in [-1.0f32, -0.5, -0.1, 0.0, 0.1, 0.5, 1.0] {
            let curve = MsegCurve::from_knots(&[
                MsegKnot::new(0.0, -0.8, tension, MsegMode::Smooth),
                MsegKnot::new(1.0, 0.9, 0.0, MsegMode::Linear),
            ]);
            for i in 0..=64 {
                let p = i as f32 / 64.0;
                let got = f64::from(curve.eval(p));
                let want = -0.8 + 1.7 * oracle_shape(f64::from(p), f64::from(tension));
                assert!(
                    (got - want).abs() < 1e-5,
                    "Smooth tension={tension} p={p}: got={got}, want={want}"
                );
            }
        }

        // 3. SCurve mode across tensions
        for tension in [-0.7f32, 0.0, 0.7] {
            let curve = MsegCurve::from_knots(&[
                MsegKnot::new(0.0, -1.0, tension, MsegMode::SCurve),
                MsegKnot::new(1.0, 1.0, 0.0, MsegMode::Linear),
            ]);
            for i in 0..=64 {
                let p = i as f32 / 64.0;
                let got = f64::from(curve.eval(p));
                let s = oracle_shape(f64::from(p), f64::from(tension));
                let hc = 0.5 - 0.5 * (std::f64::consts::PI * s).cos();
                let want = -1.0 + 2.0 * hc;
                assert!(
                    (got - want).abs() < 1e-5,
                    "SCurve tension={tension} p={p}: got={got}, want={want}"
                );
            }
        }

        // 4. Hold and Step modes
        let hold = MsegCurve::from_knots(&[
            MsegKnot::new(0.0, 0.6, 0.0, MsegMode::Hold),
            MsegKnot::new(0.5, -0.4, 0.0, MsegMode::Step),
            MsegKnot::new(1.0, 0.9, 0.0, MsegMode::Linear),
        ]);
        assert!((hold.eval(0.0) - 0.6).abs() < 1e-6);
        assert!((hold.eval(0.499) - 0.6).abs() < 1e-6);
        assert!((hold.eval(0.5) - -0.4).abs() < 1e-6);
        assert!((hold.eval(0.999) - -0.4).abs() < 1e-6);
        assert!((hold.eval(1.0) - 0.9).abs() < 1e-6);

        // 5. Periodic phase wrap and hostile non-finite inputs
        assert!((lin.eval(1.25) - lin.eval(0.25)).abs() < 1e-5);
        assert!((lin.eval(-0.25) - lin.eval(0.75)).abs() < 1e-5);
        assert!(lin.eval(f32::NAN).is_finite());
        assert!(lin.eval(f32::INFINITY).is_finite());
        assert!(lin.eval(f32::NEG_INFINITY).is_finite());
    }

    #[test]
    fn mseg_presets_match_analytic_waves_and_bounds() {
        // Triangle matches analytic Wave::Triangle exactly
        let tri = MsegCurve::triangle();
        for i in 0..100 {
            let p = i as f32 / 100.0;
            let analytic = 1.0 - 4.0 * ((p + 0.25).fract() - 0.5).abs();
            assert!(
                (tri.eval(p) - analytic).abs() < 1e-5,
                "triangle p={p}: got={} want={analytic}",
                tri.eval(p)
            );
        }

        // Saw matches 1 - 2p and Ramp matches 2p - 1
        let saw = MsegCurve::saw();
        let ramp = MsegCurve::ramp();
        for i in 0..100 {
            let p = i as f32 / 100.0;
            assert!((saw.eval(p) - (1.0 - 2.0 * p)).abs() < 1e-5);
            assert!((ramp.eval(p) - (2.0 * p - 1.0)).abs() < 1e-5);
        }

        // Square matches pulse(width)
        let sq = MsegCurve::square(0.35);
        assert!((sq.eval(0.0) - 1.0).abs() < 1e-6);
        assert!((sq.eval(0.34) - 1.0).abs() < 1e-6);
        assert!((sq.eval(0.35) - -1.0).abs() < 1e-6);
        assert!((sq.eval(0.99) - -1.0).abs() < 1e-6);

        // Sine hits key cardinal points smoothly
        let sine = MsegCurve::sine();
        assert!(sine.eval(0.0).abs() < 1e-6);
        assert!((sine.eval(0.25) - 1.0).abs() < 1e-6);
        assert!(sine.eval(0.5).abs() < 1e-6);
        assert!((sine.eval(0.75) - -1.0).abs() < 1e-6);
        assert!(sine.eval(1.0).abs() < 1e-6);

        // Every preset in the curated bank resolves via preset_by_name, stays finite in -1..=1,
        // and spans 2..=MAX_MSEG_KNOTS monotonically sorted knots.
        assert_eq!(MsegCurve::presets().len(), 16);
        for &entry in MsegCurve::presets() {
            let (category, name) = (entry.category, entry.name);
            assert!(!category.is_empty());
            let preset = entry.build();
            assert_eq!(
                MsegCurve::preset_by_name(name),
                Some(preset),
                "preset_by_name({name}) must match constructor"
            );
            assert_eq!(
                MsegCurve::preset_by_name(&name.to_ascii_lowercase()),
                Some(preset),
                "preset_by_name must be case-insensitive for {name}"
            );
            assert!((2..=MAX_MSEG_KNOTS).contains(&preset.len()));
            let mut prev_x = -1.0f32;
            for k in preset.as_slice() {
                assert!(k.x >= prev_x, "preset {name} must have monotonic x");
                prev_x = k.x;
            }
            for i in 0..=128 {
                let v = preset.eval(i as f32 / 128.0);
                assert!(
                    v.is_finite() && (-1.0..=1.0).contains(&v),
                    "preset {name} out of range at step {i}: {v}"
                );
            }
        }
        assert_eq!(MsegCurve::preset_by_name("unknown_preset"), None);
    }

    #[test]
    fn mseg_from_knots_sanitizes_sorts_and_caps() {
        let unsorted = [
            MsegKnot::new(0.8, 2.5, -2.0, MsegMode::Smooth),
            MsegKnot::new(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, MsegMode::Hold),
            MsegKnot::new(0.2, -3.0, 0.5, MsegMode::SCurve),
        ];
        let curve = MsegCurve::from_knots(&unsorted);
        let ks = curve.as_slice();
        assert_eq!(ks.len(), 3);
        assert_eq!(
            ks.first().map(|k| (k.x, k.y, k.tension)),
            Some((0.0, 0.0, 0.0))
        );
        assert_eq!(
            ks.get(1).map(|k| (k.x, k.y, k.tension)),
            Some((0.2, -1.0, 0.5))
        );
        assert_eq!(
            ks.get(2).map(|k| (k.x, k.y, k.tension)),
            Some((0.8, 1.0, -1.0))
        );

        // Fewer than 2 knots pads cleanly to 2 knots
        assert_eq!(MsegCurve::from_knots(&[]).len(), 2);
        assert_eq!(
            MsegCurve::from_knots(&[MsegKnot::new(0.4, 0.5, 0.0, MsegMode::Linear)]).eval(0.7),
            0.5
        );

        // Excess knots are capped cleanly to MAX_MSEG_KNOTS
        let many = [MsegKnot::new(0.5, 0.25, 0.0, MsegMode::Linear); MAX_MSEG_KNOTS + 10];
        assert_eq!(MsegCurve::from_knots(&many).len(), MAX_MSEG_KNOTS);
    }
}
