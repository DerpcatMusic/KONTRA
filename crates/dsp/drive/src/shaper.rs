//! The waveshaper: base-rate filters (an optional one-pole low-pass and
//! [`Stage::In`] sections), then at twice the rate [`Stage::Pre`] sections,
//! a memoryless curve and [`Stage::Post`] sections, then base-rate filters
//! again (an optional one-pole low-pass, a second-order Butterworth
//! high-pass, [`Stage::Out`] sections). The curves are ported from v2
//! sampler-core dsp/color/{shaping,distortion}.rs and checked against v1's
//! measured transfer vectors (tests/drive.rs), except Tube, which is
//! reference measured tube curves (`tube.rs`); the format translators
//! carry their provenance and knob laws.
//!
//! Twice the rate because it is audible and cheap: a full-scale 1.76 kHz
//! tone through `Tube(1.0)` at 48 kHz aliases at −30 dB under its
//! harmonics, and at −42 dB at 2x (`Soft(1.0)`: −34 and −60 dB), for one
//! halfband pair of 8 allpasses each way.
//!
//! The shaper is two parts so a voice rack can hold it: the oversampled
//! [`Core`] lives in the rack's unit enum, the base-rate [`Outer`] beside it.

use std::borrow::Cow;

use kontra_dsp_core::simd::drive::Halfband2x;
use kontra_dsp_core::{Biquad, Biquad32, Section, Sections, Stage};

/// A transfer curve and its amount.
#[derive(Clone, Debug, PartialEq)]
pub enum Curve {
    /// −1..=1: above 0 a soft clip `2|x| − x²` blended in (fully at 0.25,
    /// with gain up to 4 beyond); below 0 a cubic expansion `(x² + q)x/(1 + q)`.
    Soft(f32),
    /// 0..=1: a power law on small signals (|x| < 0.25) that thins the
    /// negative half and thickens the positive one.
    Power(f32),
    /// The drive `d`: `sin(d·x)`.
    Sine(f32),
    /// The drive `d`: `asin(sin(d·x))`, a triangle fold.
    Fold(f32),
    /// The drive `d`: `tanh(d·x)`.
    Tanh(f32),
    /// The drive `d`: `atan(d·x)`.
    Atan(f32),
    /// The drive `d`: `x / √(1 + (d·x)²)`, unity gain on small signals and
    /// a ceiling of `1/d`.
    Saturate(f32),
    /// An odd curve from `points` spread evenly over 0..=1, read at `d·|x|`
    /// (held at the last point beyond 1) with linear interpolation, scaled
    /// by `1 / (d·slope at 0)` so small signals pass at unity.
    Table {
        drive: f32,
        points: Cow<'static, [f32]>,
    },
    /// Two measured odd curves, `rows` the lower then the upper (half its
    /// points each), each spread evenly over inputs 0..=1 (held beyond), `t`
    /// of the way from lower to upper, read at `d·|x|` and scaled back by `1/d`.
    Blend {
        drive: f32,
        rows: Cow<'static, [f32]>,
        t: f32,
    },
    /// Two asymmetric bipolar curves, `rows` the lower then the upper (half its
    /// points each), each spread evenly over inputs −1..=1 (held beyond),
    /// blended linearly by `t` in 0..=1.
    AsymBlend { rows: Cow<'static, [f32]>, t: f32 },
}

impl Curve {
    /// `x` through the curve (at the base rate, no filters).
    #[must_use]
    pub fn transfer(self, x: f32) -> f32 {
        Prepared::new(self).apply(x)
    }
}

/// The filters around the curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    /// A one-pole low-pass before the curve, pole `e^(−2π·hz/rate)`.
    pub pre_lowpass_hz: Option<f32>,
    /// A one-pole low-pass (bilinear, zero at Nyquist), its corner in Hz.
    pub lowpass_hz: Option<f32>,
    /// A second-order Butterworth high-pass, its corner in Hz.
    pub highpass_hz: Option<f32>,
    /// Linear sections at their stages; past a stage's room
    /// ([`Outer`]: 2 in, 3 out; [`Core`]: 6 oversampled) the rest are left
    /// out.
    pub sections: Sections,
}

impl Tone {
    /// No filters.
    pub const NONE: Self = Self {
        pre_lowpass_hz: None,
        lowpass_hz: None,
        highpass_hz: None,
        sections: Sections::NONE,
    };
}

/// A curve with its constants worked out once per change.
#[derive(Clone, Debug, PartialEq)]
enum Prepared {
    Identity,
    Clip {
        amount: f32,
    },
    Expand {
        q: f32,
    },
    AsymBlend {
        rows: Cow<'static, [f32]>,
        t: f32,
    },
    Power {
        drive: f32,
        power: f32,
        threshold: f32,
        scale: f32,
        inverse: f64,
    },
    Sine(f32),
    Fold(f32),
    Tanh(f32),
    Atan(f32),
    Saturate(f32),
    Table {
        /// The drive times the spans between points.
        scale: f32,
        makeup: f32,
        points: Cow<'static, [f32]>,
    },
    Blend {
        /// The drive times the spans between points.
        scale: f32,
        inverse: f32,
        rows: Cow<'static, [f32]>,
        t: f32,
    },
}

/// `points` (evenly over 0..=1) at `at` spans in, held at the last.
#[inline(always)]
fn read(points: &[f32], at: f32) -> f32 {
    let at = at.min(points.len().saturating_sub(1) as f32);
    let i = at as usize;
    let a = points.get(i).copied().unwrap_or_default();
    let b = points.get(i + 1).copied().unwrap_or(a);
    (b - a) * (at - i as f32) + a
}

impl Prepared {
    fn new(curve: Curve) -> Self {
        match curve {
            Curve::Soft(s) if s.abs() <= 1e-4 || s.is_nan() => Self::Identity,
            Curve::Soft(s) if s < 0.0 => Self::Expand {
                q: 0.975 * (4.0 + 4.0 * s.max(-1.0)) + 0.1,
            },
            Curve::Soft(s) => Self::Clip {
                amount: 4.0 * s.min(1.0),
            },
            Curve::AsymBlend { rows, t } if t.is_nan() || rows.len() < 4 => Self::Identity,
            Curve::AsymBlend { rows, t } => Self::AsymBlend {
                rows,
                t: t.clamp(0.0, 1.0),
            },
            Curve::Sine(d) => Self::Sine(d),
            Curve::Fold(d) => Self::Fold(d),
            Curve::Tanh(d) => Self::Tanh(d),
            Curve::Atan(d) => Self::Atan(d),
            Curve::Saturate(d) if d.is_nan() || d <= 0.0 => Self::Identity,
            Curve::Saturate(d) => Self::Saturate(d * d),
            Curve::Table { drive, points } => {
                let spans = points.len().saturating_sub(1) as f32;
                let slope = match points.as_ref() {
                    [a, b, ..] => (b - a) * spans,
                    _ => 0.0,
                };
                if drive.is_nan() || drive <= 0.0 || slope.is_nan() || slope <= 0.0 {
                    return Self::Identity;
                }
                Self::Table {
                    scale: drive * spans,
                    makeup: 1.0 / (drive * slope),
                    points,
                }
            }
            Curve::Blend { drive, .. } if drive.is_nan() || drive <= 0.0 => Self::Identity,
            Curve::Blend { drive, rows, t } => Self::Blend {
                scale: drive * (rows.len() / 2).saturating_sub(1) as f32,
                inverse: 1.0 / drive,
                rows,
                t: t.clamp(0.0, 1.0),
            },
            Curve::Power(d) if d.is_nan() || d <= 0.0 => Self::Identity,
            Curve::Power(d) => {
                let d = d.min(1.0);
                let threshold = f64::from(8.0 * d - 12.0).exp2() as f32;
                let power = -60.0 / (48.0 * d - 60.0);
                Self::Power {
                    drive: d,
                    power,
                    threshold,
                    scale: (1.0 / 4096.0) / threshold,
                    inverse: 1.0 / f64::from(power),
                }
            }
        }
    }

    #[inline(always)]
    fn apply(&self, x: f32) -> f32 {
        match self {
            Self::Identity => x,
            Self::Clip { amount } => {
                let amount = *amount;
                let m = (if amount >= 1.0 { amount * x } else { x }).abs().min(1.0);
                let bent = (2.0 * m - m * m).copysign(x);
                if amount >= 1.0 {
                    bent
                } else {
                    (1.0 - amount) * x + amount * bent
                }
            }
            Self::Expand { q } => (x * x + q) * x / (1.0 + q),
            Self::Sine(d) => (d * x).sin(),
            Self::Fold(d) => (d * x).sin().asin(),
            Self::Tanh(d) => kontra_dsp_core::math::fast_tanh_f32(d * x),
            Self::Atan(d) => (d * x).atan(),
            Self::Saturate(d2) => x / (1.0 + d2 * x * x).sqrt(),
            Self::Table {
                scale,
                makeup,
                points,
            } => read(points, scale * x.abs()).copysign(x) * makeup,
            Self::Blend {
                scale,
                inverse,
                rows,
                t,
            } => {
                let (lower, upper) = rows.split_at(rows.len() / 2);
                let at = scale * x.abs();
                let a = read(lower, at);
                ((read(upper, at) - a) * t + a).copysign(x) * inverse
            }
            Self::AsymBlend { rows, t } => {
                let half = rows.len() / 2;
                let (lower, upper) = rows.split_at(half);
                let at = (x.clamp(-1.0, 1.0) + 1.0) * 0.5 * half.saturating_sub(1) as f32;
                let a = read(lower, at);
                a + (read(upper, at) - a) * t
            }
            Self::Power {
                drive,
                power,
                threshold,
                scale,
                inverse,
            } => {
                let (drive, power, threshold, scale, inverse) =
                    (*drive, *power, *threshold, *scale, *inverse);
                if !(-0.25..0.25).contains(&x) {
                    return x;
                }
                if x < 0.0 {
                    let m = -x;
                    let shaped = if m < threshold {
                        m * scale
                    } else {
                        0.25 * (4.0 * m).powf(power)
                    };
                    (1.0 - drive) * x - drive * shaped
                } else {
                    let shaped = if x <= 1.0 / 4096.0 {
                        x / scale
                    } else {
                        0.25 * f64::from(4.0 * x).powf(inverse) as f32
                    };
                    (1.0 - drive) * x + drive * shaped
                }
            }
        }
    }
}

/// Base-rate sections before the core.
const IN: usize = 2;
/// Base-rate sections after the core.
const OUT: usize = 3;
/// Oversampled sections around the curve.
const INNER: usize = 6;

/// A section that passes its input.
fn identity() -> Biquad {
    Biquad::new([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
}

/// `items` into `room`'s slots in order, and how many went in; the rest are
/// left out.
fn fill<T>(room: &mut [T], items: impl Iterator<Item = T>) -> u8 {
    let mut n = 0;
    for (slot, item) in room.iter_mut().zip(items) {
        *slot = item;
        n += 1;
    }
    n
}

/// The shaper's base-rate filters, before and after its [`Core`].
#[derive(Clone, Debug, PartialEq)]
pub struct Outer {
    before: [Biquad; IN],
    after: [Biquad; OUT],
    counts: [u8; 2],
}

impl Outer {
    /// No filters.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            before: std::array::from_fn(|_| identity()),
            after: std::array::from_fn(|_| identity()),
            counts: [0; 2],
        }
    }

    fn new(tone: Tone, rate: u32) -> Self {
        let r = f64::from(rate.max(1));
        let warp = |hz: f32| (std::f64::consts::PI * f64::from(hz).clamp(1.0, 0.49 * r) / r).tan();
        let staged = |stage: Stage| {
            tone.sections
                .iter()
                .filter(move |(s, _)| *s == stage)
                .map(move |(_, s)| Biquad::analog(s, rate))
        };
        // A one-pole without a zero at Nyquist: pole `e^(−2π·hz/rate)`.
        let pre = tone.pre_lowpass_hz.filter(|hz| !hz.is_nan()).map(|hz| {
            let pole = (-std::f64::consts::TAU * f64::from(hz.max(0.0)) / r).exp();
            Biquad::new([1.0 - pole, 0.0, 0.0, 1.0, -pole, 0.0])
        });
        // One pole, bilinear (a zero at Nyquist).
        let lowpass = tone.lowpass_hz.filter(|hz| !hz.is_nan()).map(|hz| {
            let g = warp(hz);
            let pole = (1.0 - g) / (1.0 + g);
            let b = 0.5 * (1.0 - pole);
            Biquad::new([b, b, 0.0, 1.0, -pole, 0.0])
        });
        let highpass = tone.highpass_hz.filter(|hz| !hz.is_nan()).map(|hz| {
            let (k, q) = (warp(hz), std::f64::consts::SQRT_2);
            Biquad::new([
                1.0,
                -2.0,
                1.0,
                1.0 + q * k + k * k,
                2.0 * (k * k - 1.0),
                1.0 - q * k + k * k,
            ])
        });
        let mut o = Self::empty();
        o.counts = [
            fill(&mut o.before, pre.into_iter().chain(staged(Stage::In))),
            fill(
                &mut o.after,
                lowpass
                    .into_iter()
                    .chain(highpass)
                    .chain(staged(Stage::Out)),
            ),
        ];
        o
    }

    /// The filters before the core, on `io`.
    pub fn before(&mut self, io: &mut [[f32; 2]]) {
        for f in self.before.iter_mut().take(usize::from(self.counts[0])) {
            f.process(io);
        }
    }

    /// The filters after the core, on `io`.
    pub fn after(&mut self, io: &mut [[f32; 2]]) {
        for f in self.after.iter_mut().take(usize::from(self.counts[1])) {
            f.process(io);
        }
    }

    /// Takes `new`'s filters; a slot in use in both keeps its state.
    pub fn retune(&mut self, new: &Self) {
        let [b, a] = self.counts;
        for (n, (o, f)) in self.before.iter_mut().zip(&new.before).enumerate() {
            if n < usize::from(b) {
                o.retune(f)
            } else {
                *o = f.clone()
            }
        }
        for (n, (o, f)) in self.after.iter_mut().zip(&new.after).enumerate() {
            if n < usize::from(a) {
                o.retune(f)
            } else {
                *o = f.clone()
            }
        }
        self.counts = new.counts;
    }

    pub fn reset(&mut self) {
        for f in self.before.iter_mut().chain(&mut self.after) {
            f.reset();
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counts == [0, 0]
    }

    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.before
            .iter()
            .take(usize::from(self.counts[0]))
            .all(Biquad::is_silent)
            && self
                .after
                .iter()
                .take(usize::from(self.counts[1]))
                .all(Biquad::is_silent)
    }
}

/// The shaper's oversampled part: sections, the curve, sections.
///
/// ponytail: the sections run one after another, a frame at a time (a
/// Tape Saturator's eleven cost 35 µs per 512-frame block at 48 kHz over
/// the bare shaper's 10); pairing sections across SIMD lanes is the upgrade
/// if per-voice shapers show in a profile.
#[derive(Clone, Debug, PartialEq)]
pub struct Core {
    curve: Prepared,
    halfband: Halfband2x,
    inner: [Biquad32; INNER],
    /// Sections before the curve, then after it.
    counts: [u8; 2],
}

impl Core {
    fn new(curve: Curve, tone: Tone, rate: u32) -> Self {
        let twice = rate.max(1).saturating_mul(2);
        let staged = |stage: Stage| {
            tone.sections
                .iter()
                .filter(move |(s, _)| *s == stage)
                .map(move |(_, s): (Stage, Section)| Biquad32::analog(s, twice))
        };
        let mut inner = [Biquad32::default(); INNER];
        let pre = fill(&mut inner, staged(Stage::Pre));
        let (_, rest) = inner.split_at_mut(usize::from(pre));
        let post = fill(rest, staged(Stage::Post));
        Self {
            curve: Prepared::new(curve),
            halfband: Halfband2x::new(rate),
            inner,
            counts: [pre, post],
        }
    }

    /// Returns a compact homogeneous batch tag when this `Core` has no inner
    /// oversampled sections and uses a SIMD-batched curve (`1`=Identity,
    /// `2`=Clip, `3`=Tanh; `0`=ineligible).
    #[must_use]
    #[inline]
    pub fn simd_batch_tag(&self) -> u8 {
        if self.counts != [0, 0] {
            return 0;
        }
        match self.curve {
            Prepared::Identity => 1,
            Prepared::Clip { .. } => 2,
            Prepared::Tanh(_) => 3,
            _ => 0,
        }
    }

    /// Processes 4 homogeneous `Core` instances in lockstep using AVX2+FMA SoA.
    #[inline]
    pub fn process_batch_4(mut cores: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        let tag = cores[0].simd_batch_tag();
        if tag == 0 || !cores.iter().all(|c| c.simd_batch_tag() == tag) {
            for (c, buf) in cores.iter_mut().zip(io.iter_mut()) {
                c.process(buf);
            }
            return;
        }
        match tag {
            1 => {
                let [c0, c1, c2, c3] = cores;
                Halfband2x::process_identity_batch_4(
                    [
                        &mut c0.halfband,
                        &mut c1.halfband,
                        &mut c2.halfband,
                        &mut c3.halfband,
                    ],
                    io,
                );
            }
            2 => {
                let amounts = cores.each_ref().map(|c| match c.curve {
                    Prepared::Clip { amount } => amount,
                    _ => 0.0,
                });
                let [c0, c1, c2, c3] = cores;
                Halfband2x::process_clip_batch_4(
                    [
                        &mut c0.halfband,
                        &mut c1.halfband,
                        &mut c2.halfband,
                        &mut c3.halfband,
                    ],
                    io,
                    amounts,
                );
            }
            3 => {
                let drives = cores.each_ref().map(|c| match c.curve {
                    Prepared::Tanh(d) => d,
                    _ => 0.0,
                });
                let [c0, c1, c2, c3] = cores;
                Halfband2x::process_tanh_batch_4(
                    [
                        &mut c0.halfband,
                        &mut c1.halfband,
                        &mut c2.halfband,
                        &mut c3.halfband,
                    ],
                    io,
                    drives,
                );
            }
            _ => {
                for (c, buf) in cores.iter_mut().zip(io.iter_mut()) {
                    c.process(buf);
                }
            }
        }
    }

    /// Processes 8 homogeneous `Core` instances in lockstep using AVX-512 SoA
    /// when available (else 2x 4-voice AVX2).
    #[inline]
    pub fn process_batch_8(mut cores: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        let tag = cores[0].simd_batch_tag();
        if tag == 0 || !cores.iter().all(|c| c.simd_batch_tag() == tag) {
            for (c, buf) in cores.iter_mut().zip(io.iter_mut()) {
                c.process(buf);
            }
            return;
        }
        match tag {
            1 => {
                let [c0, c1, c2, c3, c4, c5, c6, c7] = cores;
                Halfband2x::process_identity_batch_8(
                    [
                        &mut c0.halfband,
                        &mut c1.halfband,
                        &mut c2.halfband,
                        &mut c3.halfband,
                        &mut c4.halfband,
                        &mut c5.halfband,
                        &mut c6.halfband,
                        &mut c7.halfband,
                    ],
                    io,
                );
            }
            2 => {
                let amounts = cores.each_ref().map(|c| match c.curve {
                    Prepared::Clip { amount } => amount,
                    _ => 0.0,
                });
                let [c0, c1, c2, c3, c4, c5, c6, c7] = cores;
                Halfband2x::process_clip_batch_8(
                    [
                        &mut c0.halfband,
                        &mut c1.halfband,
                        &mut c2.halfband,
                        &mut c3.halfband,
                        &mut c4.halfband,
                        &mut c5.halfband,
                        &mut c6.halfband,
                        &mut c7.halfband,
                    ],
                    io,
                    amounts,
                );
            }
            3 => {
                let drives = cores.each_ref().map(|c| match c.curve {
                    Prepared::Tanh(d) => d,
                    _ => 0.0,
                });
                let [c0, c1, c2, c3, c4, c5, c6, c7] = cores;
                Halfband2x::process_tanh_batch_8(
                    [
                        &mut c0.halfband,
                        &mut c1.halfband,
                        &mut c2.halfband,
                        &mut c3.halfband,
                        &mut c4.halfband,
                        &mut c5.halfband,
                        &mut c6.halfband,
                        &mut c7.halfband,
                    ],
                    io,
                    drives,
                );
            }
            _ => {
                for (c, buf) in cores.iter_mut().zip(io.iter_mut()) {
                    c.process(buf);
                }
            }
        }
    }

    /// Shapes `io` in place.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let [pre, post] = self.counts.map(usize::from);
        if self.halfband.is_silent()
            && self.inner.iter().take(pre + post).all(Biquad32::is_silent)
            && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0)
            && self.curve.apply(0.0) == 0.0
        {
            return;
        }
        let curve = &self.curve;
        if pre == 0 && post == 0 {
            match *curve {
                Prepared::Identity => {
                    self.halfband.process(io, |f| f);
                }
                Prepared::Clip { amount } => {
                    self.halfband.process_clip(io, amount);
                }
                Prepared::Expand { q } => {
                    let inv = 1.0 / (1.0 + q);
                    self.halfband.process(io, |[l, r]| {
                        [
                            l.algebraic_mul(l)
                                .algebraic_add(q)
                                .algebraic_mul(l)
                                .algebraic_mul(inv),
                            r.algebraic_mul(r)
                                .algebraic_add(q)
                                .algebraic_mul(r)
                                .algebraic_mul(inv),
                        ]
                    });
                }
                Prepared::Tanh(d) => {
                    self.halfband.process_tanh(io, d);
                }
                Prepared::Saturate(d2) => {
                    self.halfband.process(io, |[l, r]| {
                        [
                            l / (1.0f32.algebraic_add(d2.algebraic_mul(l.algebraic_mul(l)))).sqrt(),
                            r / (1.0f32.algebraic_add(d2.algebraic_mul(r.algebraic_mul(r)))).sqrt(),
                        ]
                    });
                }
                Prepared::Table {
                    scale,
                    makeup,
                    ref points,
                } => {
                    let pts = points.as_ref();
                    self.halfband.process(io, |[l, r]| {
                        [
                            read(pts, scale.algebraic_mul(l.abs()))
                                .copysign(l)
                                .algebraic_mul(makeup),
                            read(pts, scale.algebraic_mul(r.abs()))
                                .copysign(r)
                                .algebraic_mul(makeup),
                        ]
                    });
                }
                Prepared::Blend {
                    scale,
                    inverse,
                    ref rows,
                    t,
                } => {
                    let (lower, upper) = rows.split_at(rows.len() / 2);
                    self.halfband.process(io, |[l, r]| {
                        let atl = scale.algebraic_mul(l.abs());
                        let al = read(lower, atl);
                        let yl = (read(upper, atl).algebraic_sub(al))
                            .algebraic_mul(t)
                            .algebraic_add(al)
                            .copysign(l)
                            .algebraic_mul(inverse);
                        let atr = scale.algebraic_mul(r.abs());
                        let ar = read(lower, atr);
                        let yr = (read(upper, atr).algebraic_sub(ar))
                            .algebraic_mul(t)
                            .algebraic_add(ar)
                            .copysign(r)
                            .algebraic_mul(inverse);
                        [yl, yr]
                    });
                }
                Prepared::AsymBlend { ref rows, t } => {
                    let half = rows.len() / 2;
                    let (lower, upper) = rows.split_at(half);
                    let half_scale = 0.5 * half.saturating_sub(1) as f32;
                    self.halfband.process(io, |[l, r]| {
                        let atl = (l.clamp(-1.0, 1.0) + 1.0) * half_scale;
                        let al = read(lower, atl);
                        let atr = (r.clamp(-1.0, 1.0) + 1.0) * half_scale;
                        let ar = read(lower, atr);
                        [
                            al.algebraic_add((read(upper, atl).algebraic_sub(al)).algebraic_mul(t)),
                            ar.algebraic_add((read(upper, atr).algebraic_sub(ar)).algebraic_mul(t)),
                        ]
                    });
                }
                _ => {
                    self.halfband
                        .process(io, |[l, r]| [curve.apply(l), curve.apply(r)]);
                }
            }
            return;
        }
        let (before, rest) = self.inner.split_at_mut(pre.min(INNER));
        let after = rest.get_mut(..post).unwrap_or_default();
        self.halfband.process(io, |mut f| {
            for s in before.iter_mut() {
                f = s.tick(f);
            }
            f = [curve.apply(f[0]), curve.apply(f[1])];
            for s in after.iter_mut() {
                f = s.tick(f);
            }
            f
        });
        for s in self.inner.iter_mut().take(pre + post) {
            s.settle();
        }
    }

    /// Takes `new`'s curve and sections; a slot in use in both keeps its
    /// state, and the halfband carries on.
    pub fn retune(&mut self, new: &Self) {
        let used = usize::from(self.counts[0] + self.counts[1]);
        for (n, (o, f)) in self.inner.iter_mut().zip(&new.inner).enumerate() {
            if n < used { o.retune(f) } else { *o = *f }
        }
        self.counts = new.counts;
        self.curve.clone_from(&new.curve);
    }

    /// Moves the curve's amount; filter states carry on.
    pub fn set_curve(&mut self, curve: Curve) {
        self.curve = Prepared::new(curve);
    }

    pub fn reset(&mut self) {
        self.halfband.reset();
        for s in &mut self.inner {
            s.reset();
        }
    }

    #[must_use]
    pub fn is_silent(&self) -> bool {
        let used = usize::from(self.counts[0] + self.counts[1]);
        self.halfband.is_silent()
            && self.inner.iter().take(used).all(Biquad32::is_silent)
            && self.curve.apply(0.0) == 0.0
    }
}

/// A stereo waveshaper with its oversampling and filter state.
#[derive(Clone, Debug, PartialEq)]
pub struct Shaper {
    pub outer: Outer,
    pub core: Core,
}

impl Shaper {
    /// A shaper at `rate`; each corner is held within 1 Hz..=0.49 of the
    /// rate it runs at, and a NaN corner leaves its filter out.
    #[must_use]
    pub fn new(curve: Curve, tone: Tone, rate: u32) -> Self {
        Self {
            outer: Outer::new(tone, rate),
            core: Core::new(curve, tone, rate),
        }
    }

    /// Moves the curve and every filter to `curve` and `tone`; the halfband
    /// and filter states carry on (a filter that appears starts from rest).
    /// Never allocates.
    pub fn retune(&mut self, curve: Curve, tone: Tone, rate: u32) {
        let new = Self::new(curve, tone, rate);
        self.outer.retune(&new.outer);
        self.core.retune(&new.core);
    }

    /// Moves the curve's amount; filter states carry on.
    pub fn set_curve(&mut self, curve: Curve) {
        self.core.set_curve(curve);
    }

    /// Shapes `io` (frames of `[left, right]`) in place.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        if self.outer.is_silent()
            && self.core.is_silent()
            && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0)
        {
            return;
        }
        self.outer.before(io);
        self.core.process(io);
        self.outer.after(io);
    }

    /// Clears the halfband and filter state; the curve and tone stay.
    pub fn reset(&mut self) {
        self.outer.reset();
        self.core.reset();
    }
}
