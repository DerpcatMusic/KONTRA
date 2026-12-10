//! A zone read as a wavetable: whole single cycles of [`CYCLE`] frames, one
//! after another. A voice plays at the note's frequency whatever the
//! sample's rate, from band-limited copies of each cycle; its position
//! morphs between neighbouring cycles, and two forms bend where in the
//! cycle it reads and shape what it read.

/// The share of its own output a feedback kind feeds back, and a ring
/// kind's depth.
const FEEDBACK: f64 = 0.5;
const FM_FEEDBACK: f64 = 0.62;
const RING: f32 = 0.24;

/// Frames in one cycle.
pub const CYCLE: u64 = 2048;
/// Cursor frames a voice moves per cycle played: a table zone's rate is
/// `PERIOD` times the frequency at its root, so pitch steps stay small.
pub const PERIOD: f64 = 64.0;

/// Where a voice reads its table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Read {
    /// 0 the first cycle ..= 1 the last; between two, a linear morph.
    pub position: f32,
    /// Where in the cycle a note starts, 0..1.
    pub phase: f32,
    /// How far past `phase` a note's start may fall, 0..=1: each note adds
    /// its random draw times this (1 starts anywhere, `phase` then moot).
    pub phase_random: f32,
    /// The level the table plays at, linear: 1 plays the cycles as their
    /// samples are.
    pub gain: f32,
    pub inharmonic: Inharmonic,
    pub modosc: ModOsc,
    /// The host's rate, Hz: what the mod oscillator's Hz swing is read at.
    pub rate: f32,
    /// How the table is read (`$NI_WT_QUALITY_*`).
    pub quality: Quality,
    /// Applied in order.
    pub warps: [Warp; 2],
}

/// How faithfully the table is read, `$NI_WT_QUALITY_*` in order.
///
/// Measured in Kontakt 8.13.1 (a 1..1023-harmonic sawtooth at keys 60, 84, 96,
/// `tools/kontakt-oracle/wt_quality.py`): MEDIUM reads as ours does (flat to
/// the top, the same alias floor); LOFI aliases 5..13 dB more (a coarser,
/// unblended level read linearly); HIGH and BEST lose the top end, whatever
/// the note: -0.2 / -0.9 / -3.8 dB (HIGH) and 0 / -0.3 / -3.6 dB (BEST) at
/// 4.2 / 8.4 / 16.7 kHz. Those two are a five-tap filter fitted to the three
/// points, not a model of how Kontakt gets there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    Lofi,
    Medium,
    #[default]
    High,
    Best,
}

impl Quality {
    /// The output filter's outer taps `(a, c)`: `[c, a, 1 - 2a - 2c, a, c]`.
    fn fir(self) -> Option<(f32, f32)> {
        match self {
            Self::High => Some((0.120_806, -0.010_462)),
            Self::Best => Some((0.137_987, -0.036_672)),
            Self::Lofi | Self::Medium => None,
        }
    }

    fn fir_c(self) -> Option<(f32, f32, f32)> {
        self.fir().map(|(a, c)| (a, c, 1.0 - 2.0 * (a + c)))
    }
}

/// A sine oscillator at `ratio()` times the note that moves the table's
/// read or joins its output by `amount`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModOsc {
    pub kind: ModOscKind,
    pub amount: f32,
    pub tune: f32,
    pub tune_range: (f32, f32),
    pub fm_hz: f32,
    /// `$NI_WT_MOD_WAVE_*`: 0 sine, 1 triangle, 2..=8 the TX waves.
    pub wave: u8,
    pub unit: Unit,
}

/// What a mod oscillator's tune is in (`kontra_ir::TuneUnit`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    #[default]
    Semitones,
    Ratio,
    Hz,
}

/// Fixed-frequency tune: `HZ_LOW · (HZ_HIGH / HZ_LOW)^x` (Kontakt 8.13.1: 5.9, 70.7, 840.9, 10 000 Hz
/// at x = ¼, ½, ¾, 1).
const HZ_LOW: f32 = 0.5;
const HZ_HIGH: f32 = 10_000.0;
/// Ratio tune: whole harmonics up to this many above the middle, subharmonics below.
const RATIO_REACH: f32 = 15.0;

impl ModOsc {
    pub const OFF: Self = Self {
        kind: ModOscKind::Off,
        amount: 0.0,
        tune: 0.5,
        tune_range: (1.0, 1.0),
        fm_hz: 0.0,
        wave: 0,
        unit: Unit::Semitones,
    };

    /// Its frequency over the note's, for the units that follow the note;
    /// a fixed-Hz tune has none (see [`ModOsc::cycles`]).
    #[must_use]
    pub fn ratio(self) -> f32 {
        let x = self.tune.clamp(0.0, 1.0);
        match self.unit {
            Unit::Semitones | Unit::Hz => {
                let (lo, hi) = self.tune_range;
                if lo > 0.0 {
                    lo * (hi / lo).powf(x)
                } else {
                    1.0
                }
            }
            // n = round(1 + 15·|2x − 1|): a harmonic above the middle, 1/n below.
            Unit::Ratio => {
                let n = (1.0 + RATIO_REACH * (2.0 * x - 1.0).abs()).round();
                if x < 0.5 { 1.0 / n } else { n }
            }
        }
    }

    /// Cycles it turns per output frame, when the note turns `note` (cycles
    /// per frame) at host rate `rate`.
    #[must_use]
    pub fn cycles(self, note: f64, rate: f64) -> f64 {
        match self.unit {
            Unit::Hz => {
                let x = f64::from(self.tune.clamp(0.0, 1.0));
                f64::from(HZ_LOW) * (f64::from(HZ_HIGH / HZ_LOW)).powf(x) / rate
            }
            _ => note * f64::from(self.ratio()),
        }
    }

    /// Its wave table (`None` for sine).
    fn wave_table(self) -> Option<&'static [i16; crate::mod_waves::STEPS]> {
        usize::from(self.wave)
            .checked_sub(1)
            .and_then(|w| crate::mod_waves::WAVES.get(w))
    }

    /// Its wave at `phase` (cycles, 0..1), peak 1 for the sine.
    #[must_use]
    pub fn wave_at(self, phase: f64) -> f64 {
        wave_at_table(self.wave_table(), phase)
    }
}

/// What the oscillator `m` does at amount `a` (see `kontra_ir::ModOscKind`).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModOscKind {
    Off,
    Fm,
    FmBy,
    FmFeedback,
    Pm,
    PmPost,
    PmFeedback,
    Ring,
    Mix,
    Blend,
}

/// Previous span's rendered parameters for click-free per-sample ramping.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SpanParams {
    pos: f32,
    ph: f32,
    gain: f32,
    w1: f32,
    w2: f32,
    mod_a: f32,
    mod_step: f64,
    hz: f64,
    stretch: f64,
}

/// A voice's mod oscillator: its phase, the table's extra phase from FM,
/// and the table's last output, in cycles and levels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Osc {
    phase: f64,
    offset: f64,
    last: f32,
    /// The last four frames out, which the HIGH and BEST filter reads.
    tail: [f32; 4],
    prev: Option<SpanParams>,
    /// Phase-accumulated wavetable & SSB phases so modulating `inharmonic`
    /// never multiplies an unbounded `cursor` by `delta_stretch`.
    stretch_init: bool,
    last_cursor: f64,
    stretch_phase: f64,
    ssb_phase: f64,
}

impl Osc {
    #[inline(always)]
    fn advance_stretch(&mut self, cursor: f64, init_stretch: f64, stretch: f64) -> f64 {
        let (sp, sb) = if !self.stretch_init {
            self.stretch_init = true;
            (cursor * init_stretch, cursor * (1.0 - init_stretch))
        } else {
            let dc = cursor - self.last_cursor;
            (
                self.stretch_phase + dc * stretch,
                self.ssb_phase + dc * (1.0 - stretch),
            )
        };
        self.last_cursor = cursor;
        self.stretch_phase = sp - sp.floor();
        self.ssb_phase = sb - sb.floor();
        self.stretch_phase
    }

    #[inline(always)]
    fn finish_mod_step(
        &mut self,
        kind: u8,
        s: f32,
        m: f64,
        (a, gain): (f32, f32),
        (hz, mod_step): (f64, f64),
    ) -> f32 {
        self.last = s;
        let (a64, m32) = (f64::from(a), m as f32);
        let out = match kind {
            MOD_FM_BY => gain * m32,
            MOD_RING => s * (1.0 - a + RING * a * m32),
            MOD_MIX => s + 2.0 * a * gain * m32,
            MOD_BLEND => s + (gain * m32 - s) * a,
            _ => s,
        };
        let off_delta = match kind {
            MOD_FM => hz * a64 * m,
            MOD_FM_FB => FM_FEEDBACK * hz * a64 * f64::from(self.last),
            _ => 0.0,
        };
        if matches!(kind, MOD_FM | MOD_FM_FB) && off_delta != 0.0 && off_delta.is_finite() {
            let ro = self.offset + off_delta;
            self.offset = ro - ro.floor();
        }
        let by = if kind == MOD_FM_BY {
            2.0 * hz * a64 * f64::from(self.last)
        } else {
            0.0
        };
        let rp = self.phase + mod_step + by;
        if rp.is_finite() {
            self.phase = rp - rp.floor();
        }
        out
    }
}

/// How far apart the partials above the first lie, in fundamentals: partial
/// `n` plays at `f·(1 + (n − 1)·s)`, each at its level, `s` geometric from
/// `range.0` at amount 0 to `range.1` at 1; harmonic when off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inharmonic {
    pub on: bool,
    pub amount: f32,
    pub range: (f32, f32),
}

impl Inharmonic {
    pub const OFF: Self = Self {
        on: false,
        amount: 0.5,
        range: (1.0, 1.0),
    };

    /// `s`, 1 when off.
    #[must_use]
    pub fn stretch(self) -> f32 {
        let (lo, hi) = self.range;
        if self.on && lo > 0.0 {
            lo * (hi / lo).powf(self.amount.clamp(0.0, 1.0))
        } else {
            1.0
        }
    }
}

/// One form by `amount`, 0..1: a bend of the read phase, then a shaper of
/// the level read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Warp {
    pub shape: Shape,
    pub shaper: Shaper,
    pub amount: f32,
}

impl Warp {
    pub const OFF: Self = Self {
        shape: Shape::Off,
        shaper: Shaper::Off,
        amount: 0.0,
    };
}

/// The model's shapers (`kontra_ir::Shaper` documents each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shaper {
    Off,
    Edges,
    Window,
    Saturate,
    Fold,
    Blinds(u8),
    Arch,
    Peak,
    Fall,
    Wrap,
}

/// Which way a warp leans as its amount rises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Minus,
    Plus,
    Both,
}

/// The model's warp shapes (`kontra_ir::WarpShape` documents each).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Off,
    Sync,
    Cosine,
    Arcsine,
    CosineArcsine,
    Pulse,
    Skew { reach: f32, side: Side },
    Flip,
    Mirror,
    Quantize,
    Seesaw,
    Exp,
    Log,
    LogExp,
    Bend { side: Side },
}

/// The phase warp `w` reads at phase `p`, both in 0..1.
#[must_use]
pub fn warp(w: Warp, p: f32) -> f32 {
    let clamp01 = |v: f32| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let (p, a) = (clamp01(p), clamp01(w.amount));
    let lean = |side: Side| match side {
        Side::Minus => -a,
        Side::Plus => a,
        Side::Both => (a - 0.5) * 2.0,
    };
    let arcsine = |p: f32| (2.0 * p - 1.0).asin() * std::f32::consts::FRAC_1_PI + 0.5;
    let cosine = |p: f32| (1.0 - (p * std::f32::consts::PI).cos()) * 0.5;
    match w.shape {
        Shape::Off => p,
        Shape::Sync => ((a * a * a * 15.0 + 1.0) * p) % 1.0,
        Shape::Cosine => (cosine(p) - p) * a + p,
        Shape::Arcsine => (arcsine(p) - p) * a + p,
        Shape::CosineArcsine => {
            let to = if a >= 0.5 { arcsine(p) } else { cosine(p) };
            (2.0 * a - 1.0).abs() * (to - p) + p
        }
        Shape::Pulse => {
            let read = p / (1.0 - a * 0.9375);
            if read < 1.0 { read } else { 0.0 }
        }
        Shape::Skew { reach, side } => {
            let offset = lean(side) * reach;
            if f64::from(p) < 0.5 + f64::from(offset * 0.5) {
                p / (1.0 + offset)
            } else {
                (p - 1.0) / (1.0 - offset) + 1.0
            }
        }
        Shape::Flip => {
            let flip = if a < 0.5 {
                p < a * 2.0
            } else {
                f64::from(p) >= f64::from(a) * 2.0 - 1.0
            };
            if flip { 1.0 - p } else { p }
        }
        Shape::Mirror => {
            // Kontakt's own constants: its upper branch meets the lower
            // a little off the ideal seam.
            let folded = if p > 0.5 { 1.0 - p } else { p };
            let width = a * f32::from_bits(0x3f51_758e) + f32::from_bits(0x3da7_913f);
            if folded < width * 0.5 {
                folded / width
            } else {
                (folded - f32::from_bits(0x3f00_0011)) / (1.0 - width) + 1.0
            }
        }
        Shape::Quantize => {
            let steps = 2f64.powf(f64::from((1.0 - a) * 15.0 + 1.0)) as i64 as f32;
            ((steps * p).round() / steps - 1e-5).max(0.0)
        }
        Shape::Seesaw => match a {
            0.0 => p,
            1.0 => 1.0 - p,
            _ if p < 1.0 - a => p / (1.0 - a),
            _ => (a - (p - (1.0 - a))) / a,
        },
        Shape::Exp => p.powf(a * 9.0 + 1.0),
        Shape::Log => 1.0 - (1.0 - p).powf(a * 9.0 + 1.0),
        Shape::LogExp if a < 0.5 => 1.0 - (1.0 - p).powf((0.5 - a) * 18.0 + 1.0),
        Shape::LogExp => p.powf((a - 0.5) * 18.0 + 1.0),
        Shape::Bend { side } => {
            let bend = lean(side) * 0.9;
            let den = (p - 0.5).abs() * (bend * 4.0) - bend - 1.0;
            (0.5 / den) * ((p + p - 1.0) * (bend - 1.0)) + 0.5
        }
    }
}

/// Levels each cycle is kept at, each with fewer harmonics than the last.
pub const LEVELS: usize = 29;
/// The longest period in output frames each level plays (Kontakt 8.13's
/// table at [ref]); level `k` keeps the harmonics up to
/// `TOP[k] / 2`, so none passes the output's Nyquist.
pub const TOP: [f32; LEVELS] = [
    2048.0, 1625.0, 1290.0, 1024.0, 812.0, 645.0, 512.0, 406.0, 322.0, 256.0, 203.0, 161.0, 128.0,
    101.0, 80.0, 64.0, 50.0, 40.0, 32.0, 25.0, 20.0, 16.0, 12.0, 10.0, 8.0, 6.0, 4.0, 3.0, 2.0,
];
/// Frames each level is kept at: about four a harmonic.
pub const SIZE: [u32; LEVELS] = [
    4096, 4096, 4096, 2048, 2048, 2048, 1024, 1024, 1024, 512, 512, 512, 256, 256, 256, 128, 128,
    128, 64, 64, 64, 32, 32, 32, 16, 16, 16, 8, 8,
];

/// A zone's cycles, band-limited, and where a voice reads them.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub cycles: usize,
    /// Every cycle's levels, as 16-bit steps of `scale`.
    pub data: std::sync::Arc<[i16]>,
    pub scale: f32,
    /// Where in `data` level `k` of cycle `c` lies, at `c * LEVELS + k`:
    /// its first frame and its length, a power of two.
    pub spans: std::sync::Arc<[(u32, u32)]>,
    /// The levels a quarter cycle on (each harmonic's sine for its cosine),
    /// laid out as `data`: what a stretched read shifts in frequency with.
    /// Every table has them, so a script may stretch any (~2 % memory).
    pub quad: Option<std::sync::Arc<[i16]>>,
    pub read: Read,
    /// Each voice's own copy runs its own oscillator.
    pub osc: Osc,
}

#[inline(always)]
fn eval_taps(len: usize, q: f32, lofi: bool, tap: impl Fn(usize) -> f32) -> f32 {
    if !q.is_finite() {
        return 0.0;
    }
    let q = q - q.floor();
    let mask = len - 1;
    let at = len as f32 * q;
    let ii = at as i32;
    let i = ii as usize;
    let f = at - ii as f32;
    let t = |k: usize| tap(k & mask);
    if lofi {
        let a = t(i);
        return a.algebraic_add((t(i + 1) - a).algebraic_mul(f));
    }
    crate::resample::hermite(t(i.wrapping_sub(1)), t(i), t(i + 1), t(i + 2), f)
}

#[inline(always)]
fn read_level_unscaled(slice: &[i16], q: f32, lofi: bool) -> f32 {
    if slice.is_empty() {
        return 0.0;
    }
    eval_taps(slice.len(), q, lofi, |idx| {
        f32::from(slice.get(idx).copied().unwrap_or(0))
    })
}

/// Hermite is linear in its 4 taps: fusing `morph` onto the 4 taps before
/// Hermite cuts Hermite evaluations from 4 -> 2 per sample.
#[inline(always)]
fn read_morphed_level_unscaled(s0: &[i16], s1: &[i16], morph: f32, q: f32, lofi: bool) -> f32 {
    if s0.is_empty() || s1.len() != s0.len() {
        return 0.0;
    }
    eval_taps(s0.len(), q, lofi, |idx| {
        let a = f32::from(s0.get(idx).copied().unwrap_or(0));
        let b = f32::from(s1.get(idx).copied().unwrap_or(0));
        a.algebraic_add((b - a).algebraic_mul(morph))
    })
}

#[inline(always)]
fn read_blended(s: [&[i16]; 4], morph: f32, blend: f32, q: f32, lofi: bool) -> f32 {
    let [s00, s01, s10, s11] = s;
    let (a0, a1) = if morph == 0.0 {
        let a0 = read_level_unscaled(s00, q, lofi);
        if blend == 0.0 {
            return a0;
        }
        (a0, read_level_unscaled(s01, q, lofi))
    } else {
        let a0 = read_morphed_level_unscaled(s00, s10, morph, q, lofi);
        if blend == 0.0 {
            return a0;
        }
        (a0, read_morphed_level_unscaled(s01, s11, morph, q, lofi))
    };
    a0.algebraic_add((a1 - a0).algebraic_mul(blend))
}

fn span_quad<'a>(
    spans: &[(u32, u32)],
    src: &'a [i16],
    c0: usize,
    c1: usize,
    l0: usize,
    l1: usize,
) -> [&'a [i16]; 4] {
    let get = |span: usize| {
        spans
            .get(span)
            .and_then(|&(first, len)| src.get(first as usize..first as usize + len as usize))
            .unwrap_or(&[])
    };
    [
        get(c0 * LEVELS + l0),
        get(c0 * LEVELS + l1),
        get(c1 * LEVELS + l0),
        get(c1 * LEVELS + l1),
    ]
}

#[inline(always)]
fn apply_fir(fa: f32, fc: f32, center: f32, tail: &mut [f32; 4], s: f32) -> f32 {
    let [x1, x2, x3, x4] = *tail;
    *tail = [s, x1, x2, x3];
    fc.algebraic_mul(s + x4)
        .algebraic_add(fa.algebraic_mul(x1 + x3))
        .algebraic_add(center.algebraic_mul(x2))
}

const MOD_OFF: u8 = 0;
const MOD_FM: u8 = 1;
const MOD_FM_BY: u8 = 2;
const MOD_FM_FB: u8 = 3;
const MOD_PM: u8 = 4;
const MOD_PM_POST: u8 = 5;
const MOD_PM_FB: u8 = 6;
const MOD_RING: u8 = 7;
const MOD_MIX: u8 = 8;
const MOD_BLEND: u8 = 9;

#[inline(always)]
fn wave_at_table(table: Option<&'static [i16; crate::mod_waves::STEPS]>, phase: f64) -> f64 {
    let Some(table) = table else {
        return (std::f64::consts::TAU * phase).sin();
    };
    let at = phase.rem_euclid(1.0) * crate::mod_waves::STEPS as f64;
    let i = at as usize;
    let at_step = |k: usize| {
        table
            .get(k % crate::mod_waves::STEPS)
            .map_or(0.0, |&v| f64::from(v) / 32767.0)
    };
    let f = at.fract();
    at_step(i) + (at_step(i + 1) - at_step(i)) * f
}

#[inline(always)]
fn is_nonlinear_shaper(s: Shaper) -> bool {
    matches!(s, Shaper::Saturate | Shaper::Fold | Shaper::Wrap)
}

fn simd_warp_spec(
    w: Warp,
    amount0: f32,
    amount_step: f32,
) -> kontra_dsp_core::simd::wavetable::WtWarpSpec {
    use kontra_dsp_core::simd::wavetable::*;
    let wt_side = |s, m, p, b| match s {
        Side::Minus => m,
        Side::Plus => p,
        Side::Both => b,
    };
    let (shape, reach) = match w.shape {
        Shape::Off => (WT_WARP_OFF, 0.0),
        Shape::Sync => (WT_WARP_SYNC, 0.0),
        Shape::Cosine => (WT_WARP_COSINE, 0.0),
        Shape::Arcsine => (WT_WARP_ARCSINE, 0.0),
        Shape::CosineArcsine => (WT_WARP_COSINE_ARCSINE, 0.0),
        Shape::Pulse => (WT_WARP_PULSE, 0.0),
        Shape::Skew { reach, side } => (
            wt_side(
                side,
                WT_WARP_SKEW_MINUS,
                WT_WARP_SKEW_PLUS,
                WT_WARP_SKEW_BOTH,
            ),
            reach,
        ),
        Shape::Flip => (WT_WARP_FLIP, 0.0),
        Shape::Mirror => (WT_WARP_MIRROR, 0.0),
        Shape::Quantize => (WT_WARP_QUANTIZE, 0.0),
        Shape::Seesaw => (WT_WARP_SEESAW, 0.0),
        Shape::Exp => (WT_WARP_EXP, 0.0),
        Shape::Log => (WT_WARP_LOG, 0.0),
        Shape::LogExp => (WT_WARP_LOG_EXP, 0.0),
        Shape::Bend { side } => (
            wt_side(
                side,
                WT_WARP_BEND_MINUS,
                WT_WARP_BEND_PLUS,
                WT_WARP_BEND_BOTH,
            ),
            0.0,
        ),
    };
    let (shaper, param) = match w.shaper {
        Shaper::Off => (WT_SHAPER_OFF, 0),
        Shaper::Edges => (WT_SHAPER_EDGES, 0),
        Shaper::Window => (WT_SHAPER_WINDOW, 0),
        Shaper::Saturate => (WT_SHAPER_SATURATE, 0),
        Shaper::Fold => (WT_SHAPER_FOLD, 0),
        Shaper::Blinds(n) => (WT_SHAPER_BLINDS, n),
        Shaper::Arch => (WT_SHAPER_ARCH, 0),
        Shaper::Peak => (WT_SHAPER_PEAK, 0),
        Shaper::Fall => (WT_SHAPER_FALL, 0),
        Shaper::Wrap => (WT_SHAPER_WRAP, 0),
    };
    WtWarpSpec {
        shape,
        shaper,
        param,
        reach,
        amount0,
        amount_step,
    }
}

fn simd_mod_kind(kind: ModOscKind) -> Option<u8> {
    use kontra_dsp_core::simd::wavetable::*;
    Some(match kind {
        ModOscKind::Off => WT_MOD_OFF,
        ModOscKind::Fm => WT_MOD_FM,
        ModOscKind::FmBy => WT_MOD_FM_BY,
        ModOscKind::Pm => WT_MOD_PM,
        ModOscKind::PmPost => WT_MOD_PM_POST,
        ModOscKind::Ring => WT_MOD_RING,
        ModOscKind::Mix => WT_MOD_MIX,
        ModOscKind::Blend => WT_MOD_BLEND,
        ModOscKind::FmFeedback | ModOscKind::PmFeedback => return None,
    })
}

/// Fast turns-based `(sin(2*pi*u), cos(2*pi*u))` polynomial for scalar fallback
/// paths (zero `libm` calls, < 3e-7 error).
#[inline(always)]
fn sin_turns_fast_f32(u: f32) -> f32 {
    let u = u - u.floor();
    let t = if u < 0.25 {
        u
    } else if u < 0.75 {
        0.5 - u
    } else {
        u - 1.0
    };
    let x = t * std::f32::consts::TAU;
    let x2 = x * x;
    let p = (-2.505_210_8e-8 * x2 + 2.755_731_9e-6) * x2 - 1.984_127e-4;
    let p = (p * x2 + 8.333_333e-3) * x2 - 1.666_666_7e-1;
    x * (p * x2 + 1.0)
}

#[inline(always)]
fn sin_cos_turns_fast(u: f64) -> (f32, f32) {
    let f = (u - u.floor()) as f32;
    (sin_turns_fast_f32(f), sin_turns_fast_f32(f + 0.25))
}

struct WarpedCtx<'a> {
    main_s: [&'a [i16]; 4],
    quad_s: [&'a [i16]; 4],
    morph: f32,
    blend: f32,
    lofi: bool,
    scale: f32,
    gain: f32,
    w1: Warp,
    w2: Warp,
    stretch: f64,
    rate: f64,
    phase_base: f64,
    inv_period: f64,
    cursor0: f64,
    cursor_step: f64,
    a: f32,
    a64: f64,
    mod_step: f64,
    hz: f64,
    wave_table: Option<&'static [i16; crate::mod_waves::STEPS]>,
    fir_c: (f32, f32, f32),
}

/// Monomorphized inner loop for warped / ModOsc wavetable playback: hoists
/// `osc.kind`, `quad.is_some()`, `fir`, `const_step`, `wave_table`, and
/// `scale * gain` (for linear shapers) out of the per-sample loop while
/// keeping `morph` fused onto the 4 Hermite taps.
#[inline(always)]
fn render_warped_kernel<
    const MOD: u8,
    const HAS_QUAD: bool,
    const HAS_FIR: bool,
    const CONST_STEP: bool,
>(
    ctx: &WarpedCtx<'_>,
    cursor_at: &impl Fn(u64) -> f64,
    st: &mut Osc,
    out: &mut [[f32; 2]],
) {
    let w1_warp = ctx.w1.shape != Shape::Off;
    let w2_warp = ctx.w2.shape != Shape::Off;
    let w1_shaper = ctx.w1.shaper != Shaper::Off;
    let w2_shaper = ctx.w2.shaper != Shaper::Off;
    let nonlinear = is_nonlinear_shaper(ctx.w1.shaper) || is_nonlinear_shaper(ctx.w2.shaper);
    let (read_scale, post_gain) = if nonlinear {
        (ctx.scale, ctx.gain)
    } else {
        (ctx.scale * ctx.gain, 1.0)
    };
    let (fa, fc, center) = ctx.fir_c;
    let uses_mod_wave = !matches!(MOD, MOD_OFF | MOD_PM_FB | MOD_FM_FB);

    for (i, frame) in out.iter_mut().enumerate() {
        let cursor = if CONST_STEP {
            ctx.cursor0 + ctx.cursor_step * i as f64
        } else {
            cursor_at(i as u64) * ctx.inv_period
        };
        let m = if uses_mod_wave {
            wave_at_table(ctx.wave_table, st.phase)
        } else {
            0.0
        };
        let pm_pre = match MOD {
            MOD_PM => ctx.a64 * m,
            MOD_PM_FB => FEEDBACK * ctx.a64 * f64::from(st.last),
            _ => 0.0,
        };
        let raw_p = if HAS_QUAD {
            st.advance_stretch(cursor, ctx.stretch, ctx.stretch)
                + ctx.phase_base
                + st.offset
                + pm_pre
        } else {
            cursor * ctx.rate + ctx.phase_base + st.offset + pm_pre
        };
        let p = (raw_p - raw_p.floor()) as f32;
        let p1 = if w1_warp { warp(ctx.w1, p) } else { p };
        let warped = if w2_warp { warp(ctx.w2, p1) } else { p1 };
        let q = if MOD == MOD_PM_POST {
            let rq = f64::from(warped) + ctx.a64 * m;
            (rq - rq.floor()) as f32
        } else {
            warped
        };
        let mut s =
            read_blended(ctx.main_s, ctx.morph, ctx.blend, q, ctx.lofi).algebraic_mul(read_scale);
        if HAS_QUAD {
            let (sin, cos) = sin_cos_turns_fast(st.ssb_phase);
            let qs = read_blended(ctx.quad_s, ctx.morph, ctx.blend, q, ctx.lofi)
                .algebraic_mul(read_scale);
            s = s * cos - qs * sin;
        }
        if w1_shaper {
            s = shape(ctx.w1, p, s);
        }
        if w2_shaper {
            s = shape(ctx.w2, p, s);
        }
        if nonlinear {
            s = s.algebraic_mul(post_gain);
        }
        let s = st.finish_mod_step(MOD, s, m, (ctx.a, ctx.gain), (ctx.hz, ctx.mod_step));
        let s = if HAS_FIR {
            apply_fir(fa, fc, center, &mut st.tail, s)
        } else {
            s
        };
        *frame = [s, s];
    }
}

fn dispatch_warped(
    ctx: &WarpedCtx<'_>,
    kind: ModOscKind,
    (has_quad, has_fir, const_step): (bool, bool, bool),
    cursor_at: &impl Fn(u64) -> f64,
    st: &mut Osc,
    out: &mut [[f32; 2]],
) {
    macro_rules! arm {
        ($m:expr, $hq:expr, $hf:expr, $cs:expr) => {
            render_warped_kernel::<$m, $hq, $hf, $cs>(ctx, cursor_at, st, out)
        };
    }
    macro_rules! by_kind {
        ($hq:expr, $hf:expr, $cs:expr) => {
            match kind {
                ModOscKind::Off => arm!(MOD_OFF, $hq, $hf, $cs),
                ModOscKind::Fm => arm!(MOD_FM, $hq, $hf, $cs),
                ModOscKind::FmBy => arm!(MOD_FM_BY, $hq, $hf, $cs),
                ModOscKind::FmFeedback => arm!(MOD_FM_FB, $hq, $hf, $cs),
                ModOscKind::Pm => arm!(MOD_PM, $hq, $hf, $cs),
                ModOscKind::PmPost => arm!(MOD_PM_POST, $hq, $hf, $cs),
                ModOscKind::PmFeedback => arm!(MOD_PM_FB, $hq, $hf, $cs),
                ModOscKind::Ring => arm!(MOD_RING, $hq, $hf, $cs),
                ModOscKind::Mix => arm!(MOD_MIX, $hq, $hf, $cs),
                ModOscKind::Blend => arm!(MOD_BLEND, $hq, $hf, $cs),
            }
        };
    }
    match (has_quad, has_fir, const_step) {
        (false, true, true) => by_kind!(false, true, true),
        (false, false, true) => by_kind!(false, false, true),
        (false, true, false) => by_kind!(false, true, false),
        (false, false, false) => by_kind!(false, false, false),
        (true, true, true) => by_kind!(true, true, true),
        (true, false, true) => by_kind!(true, false, true),
        (true, true, false) => by_kind!(true, true, false),
        (true, false, false) => by_kind!(true, false, false),
    }
}

fn resolve_level(step: f64, rate: f64, w2: Warp, lofi: bool) -> (usize, usize, f32) {
    let (a, b, blend) = level(PERIOD / (step * rate * sync(w2)));
    if lofi {
        let l = a.saturating_sub(1);
        (l, l, 0.0)
    } else {
        (a, b, blend)
    }
}

impl Table {
    /// `None` without a cycle, or unless every cycle has its levels.
    #[must_use]
    pub fn new(
        (data, scale): (std::sync::Arc<[i16]>, f32),
        spans: std::sync::Arc<[(u32, u32)]>,
        read: Read,
    ) -> Option<Self> {
        let cycles = spans.len() / LEVELS;
        let fits = spans.iter().all(|&(first, len)| {
            len.is_power_of_two() && (first as usize).saturating_add(len as usize) <= data.len()
        });
        (cycles > 0 && spans.len() == cycles * LEVELS && fits).then_some(Self {
            cycles,
            data,
            scale,
            spans,
            quad: None,
            read,
            osc: Osc::default(),
        })
    }

    /// Fills `out` from the cursor of each frame (`cursor_at(i)`, [`PERIOD`] a
    /// cycle since the note began; a glide ramps it), about `step` a frame
    /// (which picks the level and paces the mod oscillator), as Kontakt
    /// reads:
    /// Hermite within the two levels about the period, blended, then the
    /// two cycles about `position`; each form's shaper last. A stretched
    /// read plays the table at `stretch` times the rate and shifts every
    /// partial down by `1 − stretch` fundamentals (single sideband: the
    /// read times a cosine less its quadrature times a sine), so the first
    /// stays on pitch.
    /// The mod oscillator (a sine at its ratio of the note) runs per frame
    /// from the voice's own state: FM accumulates into the read phase, PM
    /// adds to it, the output kinds act on the level read.
    #[allow(
        clippy::indexing_slicing,
        reason = "slices span-bounded buffers in a hot loop"
    )]
    #[allow(clippy::too_many_arguments)]
    fn render_ramped(
        &self,
        cursor_at: &impl Fn(u64) -> f64,
        phase_ramp: Option<(f64, f64)>,
        step: f64,
        st: &mut Osc,
        out: &mut [[f32; 2]],
        p0: SpanParams,
        p1: SpanParams,
    ) {
        let [w1_base, w2_base] = self.read.warps;
        let w1_warp = w1_base.shape != Shape::Off;
        let w2_warp = w2_base.shape != Shape::Off;
        let w1_shaper = w1_base.shaper != Shaper::Off;
        let w2_shaper = w2_base.shaper != Shaper::Off;
        let osc = self.read.modosc;
        let wave_table = osc.wave_table();
        let uses_mod_wave = !matches!(
            osc.kind,
            ModOscKind::Off | ModOscKind::PmFeedback | ModOscKind::FmFeedback
        );
        let lofi = self.read.quality == Quality::Lofi;
        let fir_c = self.read.quality.fir_c();
        let quad_data = self.quad.as_deref();
        let quad_active =
            quad_data.is_some() && (st.stretch_init || p0.stretch != 1.0 || p1.stretch != 1.0);
        let stretch_ramps = quad_active && (p1.stretch - p0.stretch).abs() > 1e-7;
        let inv_period = 1.0 / PERIOD;
        let cursor0 = cursor_at(0) * inv_period;
        let cursor_ramp = phase_ramp.map(|(dp, ddp)| (dp * inv_period, ddp * inv_period));
        let cursor_step = cursor_ramp.and_then(|(dp, ddp)| (ddp == 0.0).then_some(dp));
        let inv_n = 1.0 / out.len() as f64;
        let max_cycle = (self.cycles - 1) as f64;
        let scale = self.scale;
        let level_varies = stretch_ramps
            || (matches!(w2_base.shape, Shape::Sync | Shape::Pulse)
                && (p1.w2 - p0.w2).abs() > 1e-7);
        let (mut l0, mut l1, mut blend) = resolve_level(
            step,
            if quad_active { p0.stretch } else { 1.0 },
            w2_base,
            lofi,
        );

        // AVX-512 / AVX2 fast path for ALL 15 warp shapes, ALL 10 shapers,
        // non-feedback ModOscs (including FmBy), quadratic pitch ramps, and SSB quadrature.
        let n = out.len();
        if !lofi
            && !level_varies
            && !stretch_ramps
            && let Some((cs0, c_ddp)) = cursor_ramp
                .filter(|&(dp, ddp)| dp >= 0.0 && dp + ddp * n.saturating_sub(1) as f64 >= 0.0)
            && let Some(smk) = simd_mod_kind(osc.kind)
        {
            use kontra_dsp_core::simd::wavetable::{
                WT_MOD_OFF, WtModParams, WtQuadParams, WtWarpSpec, wavetable_ramped_const_simd,
                wavetable_warped_mod_simd,
            };
            let sw1 = simd_warp_spec(w1_base, p0.w1, (p1.w1 - p0.w1) * inv_n as f32);
            let sw2 = simd_warp_spec(w2_base, p0.w2, (p1.w2 - p0.w2) * inv_n as f32);
            let ph_step = f64::from(p1.ph - p0.ph) * inv_n;
            let stretch = if quad_active { p0.stretch } else { 1.0 };
            let (base_p0, step_p0, step_p_inc, ssb_info) = if quad_active {
                let (sp0, sb0) = if !st.stretch_init {
                    (cursor0 * stretch, cursor0 * (1.0 - stretch))
                } else {
                    let dc0 = cursor0 - st.last_cursor;
                    (
                        st.stretch_phase + dc0 * stretch,
                        st.ssb_phase + dc0 * (1.0 - stretch),
                    )
                };
                let sp0 = sp0 - sp0.floor();
                let sb0 = sb0 - sb0.floor();
                let ssb_dp = cs0 * (1.0 - stretch);
                let ssb_ddp = c_ddp * (1.0 - stretch);
                (
                    sp0 + f64::from(p0.ph) + ph_step,
                    cs0 * stretch + ph_step,
                    c_ddp * stretch,
                    Some((sb0, ssb_dp, ssb_ddp, sp0)),
                )
            } else {
                (
                    cursor0 + f64::from(p0.ph) + ph_step,
                    cs0 + ph_step,
                    c_ddp,
                    None,
                )
            };
            let gain_step = (p1.gain - p0.gain) * inv_n as f32;
            let mod_a_step = (p1.mod_a - p0.mod_a) * inv_n as f32;
            let mod_step_inc = (p1.mod_step - p0.mod_step) * inv_n;
            let hz_step = (p1.hz - p0.hz) * inv_n;
            let fir = self.read.quality.fir();
            let clean = !quad_active
                && smk == WT_MOD_OFF
                && !w1_warp
                && !w2_warp
                && !w1_shaper
                && !w2_shaper;
            let at_step_signed = f64::from(p1.pos - p0.pos) * max_cycle * inv_n;
            let mut idx = 0usize;
            while idx < n {
                let t_cur = (idx + 1) as f64 * inv_n;
                let at_cur = (f64::from(p0.pos) + f64::from(p1.pos - p0.pos) * t_cur)
                    .clamp(0.0, 1.0)
                    * max_cycle;
                let c0 = (at_cur as usize).min(self.cycles - 1);
                let c1 = (c0 + 1).min(self.cycles - 1);
                let mut end = n;
                if at_step_signed > 0.0 && c0 + 1 < self.cycles {
                    let left = (((c0 + 1) as f64 - at_cur) / at_step_signed).ceil() as usize;
                    end = (idx + left.max(1)).min(n);
                } else if at_step_signed < 0.0 && c0 > 0 {
                    let left = ((at_cur - c0 as f64) / -at_step_signed).floor() as usize + 1;
                    end = (idx + left.max(1)).min(n);
                }
                while end > idx + 1 {
                    let t_e = end as f64 * inv_n;
                    let at_e = (f64::from(p0.pos) + f64::from(p1.pos - p0.pos) * t_e)
                        .clamp(0.0, 1.0)
                        * max_cycle;
                    if (at_e as usize).min(self.cycles - 1) == c0 {
                        break;
                    }
                    end -= 1;
                }
                let ms = span_quad(&self.spans, &self.data, c0, c1, l0, l1);
                let morph0 = (at_cur - c0 as f64) as f32;
                let morph_step = if c0 == c1 { 0.0 } else { at_step_signed as f32 };
                let fi1 = (idx + 1) as f32;
                let idxf = idx as f64;
                let base_p = base_p0 + step_p0 * idxf + 0.5 * step_p_inc * idxf * (idxf - 1.0);
                let step_p_sub = step_p0 + step_p_inc * idxf;
                if clean {
                    let sp = base_p + st.offset;
                    wavetable_ramped_const_simd(
                        ms[0],
                        ms[1],
                        ms[2],
                        ms[3],
                        morph0,
                        morph_step,
                        blend,
                        sp - sp.floor(),
                        step_p_sub,
                        step_p_inc,
                        scale * (p0.gain + gain_step * fi1),
                        scale * gain_step,
                        fir,
                        &mut st.tail,
                        &mut st.last,
                        &mut out[idx..end],
                    );
                } else {
                    let quad_params = match (ssb_info, quad_data) {
                        (Some((sb0, ssb_dp, ssb_ddp, _)), Some(qdata)) => {
                            let qs = span_quad(&self.spans, qdata, c0, c1, l0, l1);
                            let sb_sub = sb0 + ssb_dp * idxf + 0.5 * ssb_ddp * idxf * (idxf - 1.0);
                            Some(WtQuadParams {
                                q00: qs[0],
                                q01: qs[1],
                                q10: qs[2],
                                q11: qs[3],
                                ssb_start: sb_sub - sb_sub.floor(),
                                ssb_step: ssb_dp + ssb_ddp * idxf,
                                ssb_step_inc: ssb_ddp,
                            })
                        }
                        _ => None,
                    };
                    let modp = WtModParams {
                        kind: smk,
                        amount0: p0.mod_a + mod_a_step * fi1,
                        amount_step: mod_a_step,
                        mod_step0: p0.mod_step + mod_step_inc * (idx + 1) as f64,
                        mod_step_inc,
                        hz0: p0.hz + hz_step * (idx + 1) as f64,
                        hz_step,
                        wave_table: wave_table.map(|t| t.as_slice()),
                    };
                    wavetable_warped_mod_simd(
                        ms[0],
                        ms[1],
                        ms[2],
                        ms[3],
                        morph0,
                        morph_step,
                        blend,
                        base_p - base_p.floor(),
                        step_p_sub,
                        step_p_inc,
                        scale,
                        p0.gain + gain_step * fi1,
                        gain_step,
                        WtWarpSpec {
                            amount0: sw1.amount0 + sw1.amount_step * fi1,
                            ..sw1
                        },
                        WtWarpSpec {
                            amount0: sw2.amount0 + sw2.amount_step * fi1,
                            ..sw2
                        },
                        modp,
                        quad_params,
                        fir,
                        &mut st.phase,
                        &mut st.offset,
                        &mut st.tail,
                        &mut st.last,
                        &mut out[idx..end],
                    );
                }
                idx = end;
            }
            if let Some((sb0, _, _, sp0)) = ssb_info {
                let last_i = (n - 1) as f64;
                let dc_span = cs0 * last_i + 0.5 * c_ddp * last_i * (last_i - 1.0);
                let sp_end = sp0 + dc_span * stretch;
                let sb_end = sb0 + dc_span * (1.0 - stretch);
                st.stretch_init = true;
                st.last_cursor = cursor0 + dc_span;
                st.stretch_phase = sp_end - sp_end.floor();
                st.ssb_phase = sb_end - sb_end.floor();
            }
            if clean {
                let nf = n as f64;
                let rp = st.phase + p0.mod_step * nf + mod_step_inc * (nf * (nf + 1.0) * 0.5);
                if rp.is_finite() {
                    st.phase = rp - rp.floor();
                }
            }
            return;
        }

        for (i, frame) in out.iter_mut().enumerate() {
            let t64 = (i + 1) as f64 * inv_n;
            let t32 = t64 as f32;
            let pos = p0.pos + (p1.pos - p0.pos) * t32;
            let at = f64::from(pos.clamp(0.0, 1.0)) * max_cycle;
            let c0 = at as usize;
            let c1 = (c0 + 1).min(self.cycles - 1);
            let morph = at.fract() as f32;

            let ph = f64::from(p0.ph + (p1.ph - p0.ph) * t32);
            let gain = p0.gain + (p1.gain - p0.gain) * t32;
            let mut w1 = w1_base;
            w1.amount = p0.w1 + (p1.w1 - p0.w1) * t32;
            let mut w2 = w2_base;
            w2.amount = p0.w2 + (p1.w2 - p0.w2) * t32;
            let a = (p0.mod_a + (p1.mod_a - p0.mod_a) * t32).clamp(0.0, 1.0);
            let a64 = f64::from(a);
            let mod_step = p0.mod_step + (p1.mod_step - p0.mod_step) * t64;
            let hz = p0.hz + (p1.hz - p0.hz) * t64;
            let stretch = p0.stretch + (p1.stretch - p0.stretch) * t64;

            if level_varies {
                (l0, l1, blend) =
                    resolve_level(step, if quad_active { stretch } else { 1.0 }, w2, lofi);
            }
            let main_s = span_quad(&self.spans, &self.data, c0, c1, l0, l1);
            let cursor = cursor_step.map_or_else(
                || cursor_at(i as u64) * inv_period,
                |cs| cursor0 + cs * i as f64,
            );
            let m = if uses_mod_wave {
                wave_at_table(wave_table, st.phase)
            } else {
                0.0
            };
            let pm_pre = match osc.kind {
                ModOscKind::Pm => a64 * m,
                ModOscKind::PmFeedback => FEEDBACK * a64 * f64::from(st.last),
                _ => 0.0,
            };
            let raw_p = if quad_active {
                st.advance_stretch(cursor, p0.stretch, stretch) + ph + st.offset + pm_pre
            } else {
                cursor + ph + st.offset + pm_pre
            };
            let p = (raw_p - raw_p.floor()) as f32;
            let p1_w = if w1_warp { warp(w1, p) } else { p };
            let warped = if w2_warp { warp(w2, p1_w) } else { p1_w };
            let q = if osc.kind == ModOscKind::PmPost {
                let rq = f64::from(warped) + a64 * m;
                (rq - rq.floor()) as f32
            } else {
                warped
            };
            let mut s = read_blended(main_s, morph, blend, q, lofi).algebraic_mul(scale);
            if quad_active && let Some(qdata) = quad_data {
                let quad_s = span_quad(&self.spans, qdata, c0, c1, l0, l1);
                let (sin, cos) = sin_cos_turns_fast(st.ssb_phase);
                let qs = read_blended(quad_s, morph, blend, q, lofi).algebraic_mul(scale);
                s = s * cos - qs * sin;
            }
            if w1_shaper {
                s = shape(w1, p, s);
            }
            if w2_shaper {
                s = shape(w2, p, s);
            }
            let s = st.finish_mod_step(
                osc.kind as u8,
                s.algebraic_mul(gain),
                m,
                (a, gain),
                (hz, mod_step),
            );
            let y = match fir_c {
                Some((fa, fc, center)) => apply_fir(fa, fc, center, &mut st.tail, s),
                None => s,
            };
            *frame = [y, y];
        }
    }

    pub(crate) fn render(
        &mut self,
        cursor_at: impl Fn(u64) -> f64,
        phase_ramp: Option<(f64, f64)>,
        step: f64,
        out: &mut [[f32; 2]],
    ) {
        if out.is_empty() {
            return;
        }
        let pos1 = self.read.position.clamp(0.0, 1.0);
        let [w1, w2] = self.read.warps;
        let stretch = f64::from(self.read.inharmonic.stretch());
        let osc = self.read.modosc;
        let a = osc.amount.clamp(0.0, 1.0);
        let gain = self.read.gain;
        let ph1 = self.read.phase;
        let mut st = self.osc;
        let quad_active = self.quad.is_some() && (st.stretch_init || stretch != 1.0);
        let rate = if quad_active { stretch } else { 1.0 };
        let cycles = step / PERIOD * rate;
        let mod_step = osc.cycles(cycles, f64::from(self.read.rate.max(1.0)));
        let hz = f64::from(osc.fm_hz) / f64::from(self.read.rate.max(1.0));
        let cur = SpanParams {
            pos: pos1,
            ph: ph1,
            gain,
            w1: w1.amount,
            w2: w2.amount,
            mod_a: a,
            mod_step,
            hz,
            stretch,
        };
        let prev = st.prev.unwrap_or(cur);
        let has_warps = [w1.shape, w2.shape].iter().any(|&s| s != Shape::Off)
            || [w1.shaper, w2.shaper].iter().any(|&s| s != Shaper::Off);
        let ramps = ((pos1 - prev.pos).abs() > 1e-7 && self.cycles > 1)
            || (ph1 - prev.ph).abs() > 1e-7
            || (gain - prev.gain).abs() > 1e-7
            || ((w1.amount - prev.w1).abs() > 1e-7
                && (w1.shape != Shape::Off || w1.shaper != Shaper::Off))
            || ((w2.amount - prev.w2).abs() > 1e-7
                && (w2.shape != Shape::Off || w2.shaper != Shaper::Off))
            || (osc.kind != ModOscKind::Off
                && ((a - prev.mod_a).abs() > 1e-7
                    || (mod_step - prev.mod_step).abs() > 1e-12
                    || (hz - prev.hz).abs() > 1e-12))
            || (self.quad.is_some() && (stretch - prev.stretch).abs() > 1e-7);
        let lofi = self.read.quality == Quality::Lofi;
        let n = out.len();
        let valid_ramp = phase_ramp
            .is_some_and(|(dp, ddp)| dp >= 0.0 && dp + ddp * n.saturating_sub(1) as f64 >= 0.0);
        let simd_warped = !lofi
            && (osc.kind != ModOscKind::Off || has_warps || quad_active)
            && valid_ramp
            && simd_mod_kind(osc.kind).is_some();

        if ramps || simd_warped {
            let p0 = if ramps { prev } else { cur };
            self.render_ramped(&cursor_at, phase_ramp, step, &mut st, out, p0, cur);
        } else {
            let at = f64::from(pos1) * (self.cycles - 1) as f64;
            let c0 = at as usize;
            let c1 = (c0 + 1).min(self.cycles - 1);
            let morph = at.fract() as f32;
            let quad = self.quad.as_deref().filter(|_| quad_active);
            let (l0, l1, blend) = resolve_level(step, rate, w2, lofi);
            let main_s = span_quad(&self.spans, &self.data, c0, c1, l0, l1);
            let fir = self.read.quality.fir();
            let fir_c = self.read.quality.fir_c();
            let phase_base = f64::from(ph1);
            let inv_period = 1.0 / PERIOD;
            let const_step = phase_ramp.and_then(|(dp, ddp)| (ddp == 0.0).then_some(dp));

            // Fast path: standard wavetable playback without ModOsc, inharmonic stretch, or warps.
            if osc.kind == ModOscKind::Off && quad.is_none() && !has_warps {
                let base = phase_base + st.offset;
                let total_scale = self.scale * gain;
                if let Some(step_c) = const_step.filter(|&s| s >= 0.0) {
                    let start_raw = cursor_at(0) * inv_period + base;
                    kontra_dsp_core::simd::wavetable::wavetable_fast_const_simd(
                        main_s[0],
                        main_s[1],
                        main_s[2],
                        main_s[3],
                        morph,
                        blend,
                        lofi,
                        start_raw - start_raw.floor(),
                        step_c * inv_period,
                        total_scale,
                        fir,
                        &mut st.tail,
                        &mut st.last,
                        out,
                    );
                } else if !lofi
                    && let Some((dp0, ddp)) = phase_ramp.filter(|&(dp, ddp)| {
                        dp >= 0.0 && dp + ddp * n.saturating_sub(1) as f64 >= 0.0
                    })
                {
                    let start_raw = cursor_at(0) * inv_period + base;
                    kontra_dsp_core::simd::wavetable::wavetable_ramped_const_simd(
                        main_s[0],
                        main_s[1],
                        main_s[2],
                        main_s[3],
                        morph,
                        0.0,
                        blend,
                        start_raw - start_raw.floor(),
                        dp0 * inv_period,
                        ddp * inv_period,
                        total_scale,
                        0.0,
                        fir,
                        &mut st.tail,
                        &mut st.last,
                        out,
                    );
                } else {
                    for (i, frame) in out.iter_mut().enumerate() {
                        let raw_p = cursor_at(i as u64) * inv_period + base;
                        let p = (raw_p - raw_p.floor()) as f32;
                        let s =
                            read_blended(main_s, morph, blend, p, lofi).algebraic_mul(total_scale);
                        st.last = s;
                        let y = fir_c.map_or(s, |(fa, fc, center)| {
                            apply_fir(fa, fc, center, &mut st.tail, s)
                        });
                        *frame = [y, y];
                    }
                }
                let ph = st.phase + mod_step * out.len() as f64;
                st.phase = ph - ph.floor();
            } else {
                let cursor_step = const_step.map(|sc| sc * inv_period);
                let ctx = WarpedCtx {
                    main_s,
                    quad_s: quad
                        .map_or([&[][..]; 4], |q| span_quad(&self.spans, q, c0, c1, l0, l1)),
                    morph,
                    blend,
                    lofi,
                    scale: self.scale,
                    gain,
                    w1,
                    w2,
                    stretch,
                    rate,
                    phase_base,
                    inv_period,
                    cursor0: cursor_at(0) * inv_period,
                    cursor_step: cursor_step.unwrap_or(0.0),
                    a,
                    a64: f64::from(a),
                    mod_step,
                    hz,
                    wave_table: osc.wave_table(),
                    fir_c: fir_c.unwrap_or((0.0, 0.0, 1.0)),
                };
                dispatch_warped(
                    &ctx,
                    osc.kind,
                    (quad.is_some(), fir_c.is_some(), cursor_step.is_some()),
                    &cursor_at,
                    &mut st,
                    out,
                );
            }
        }
        st.prev = Some(cur);
        self.osc = st;
    }
}

/// How many cycles a form squeezes into one, so its level
/// choice follows; Kontakt counts only the second form.
fn sync(w: Warp) -> f64 {
    match w.shape {
        Shape::Sync | Shape::Pulse => f64::from(w.amount) * 15.0 + 1.0,
        _ => 1.0,
    }
}

/// The two levels about a period of `x` output frames and the blend
/// towards the second.
fn level(x: f64) -> (usize, usize, f32) {
    let last = LEVELS - 1;
    if x <= 2.0 {
        return (last, last, 0.0);
    }
    // An unmoving voice (an infinite period) plays the full cycle too.
    if x >= 2047.0 || x.is_nan() {
        return (0, 0, 0.0);
    }
    let x = x as f32;
    let hi = TOP.partition_point(|&h| h > x).clamp(1, last);
    let top = |k: usize| TOP.get(k).copied().unwrap_or(2.0);
    (hi - 1, hi, (top(hi - 1) - x) / (top(hi - 1) - top(hi)))
}

/// The level `s` a form's shaper leaves at phase `p`.
#[must_use]
pub fn shape(w: Warp, p: f32, s: f32) -> f32 {
    let a = w.amount;
    let window = |x: f32| {
        let x = if x > 0.5 { 1.0 - x } else { x };
        if x > 0.25 {
            1.0 - (0.5 - x).powi(3) * 32.0
        } else {
            x.powi(3) * 32.0
        }
    };
    match w.shaper {
        Shaper::Off => s,
        Shaper::Edges if p < 0.25 => window(p + p) * s,
        Shaper::Edges if p > 0.75 => window(p + p - 1.0) * s,
        Shaper::Edges => s,
        Shaper::Window => window(p) * s,
        Shaper::Saturate => ((a * a * 8.0 + 1.0) * s).clamp(-1.0, 1.0),
        Shaper::Fold => {
            let t = (a * a * 3.75 + 0.25) * s + 0.25;
            ((t - t.round()).abs() - 0.25) * 4.0
        }
        Shaper::Blinds(n) if (f32::from(n) * 2.0 * p) as i32 % 2 != 0 => (1.0 - a) * s,
        Shaper::Blinds(_) => s,
        Shaper::Arch => (p * std::f32::consts::PI).sin() * s,
        Shaper::Peak if p < 0.5 => (p + p) * s,
        Shaper::Peak => (1.0 - (p - 0.5 + p - 0.5)) * s,
        Shaper::Fall => (1.0 - p) * s,
        Shaper::Wrap => {
            let t = if p >= 0.5 { s + a } else { s - a };
            if t < -1.0 {
                t + 2.0
            } else if t > 1.0 {
                t - 2.0
            } else {
                t
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kontakt 8.13's phase-form numbers (its routine [ref]) as shapes.
    fn form(kind: u8) -> Option<Shape> {
        let skew = |reach, side| Shape::Skew { reach, side };
        Some(match kind {
            0 => Shape::Off,
            1..=3 | 24..=26 => Shape::Sync,
            4 => Shape::Cosine,
            5 => Shape::Arcsine,
            6 => Shape::CosineArcsine,
            7 => Shape::Pulse,
            8 => skew(0.9, Side::Minus),
            9 => skew(0.9, Side::Plus),
            10 => skew(0.9, Side::Both),
            11 => Shape::Flip,
            12 => Shape::Mirror,
            13 => Shape::Quantize,
            14 => skew(0.98, Side::Minus),
            15 => skew(0.98, Side::Plus),
            16 => skew(0.98, Side::Both),
            17 => Shape::Seesaw,
            28 => Shape::Exp,
            29 => Shape::Log,
            30 => Shape::LogExp,
            31 => Shape::Bend { side: Side::Minus },
            32 => Shape::Bend { side: Side::Plus },
            33 => Shape::Bend { side: Side::Both },
            _ => return None,
        })
    }

    /// Each case (form, phase, amount, Kontakt's answer) was run through the
    /// routine's own instructions on this build (sha256 0fe6356e…); the
    /// second file substitutes libm for its helper calls.
    #[test]
    fn every_warp_reads_where_kontakt_reads() {
        for (file, tolerance) in [
            (include_str!("../tests/warp_vectors.txt"), 2e-7),
            (include_str!("../tests/warp_libm_vectors.txt"), 2e-6),
        ] {
            let mut n = 0;
            for line in file.lines().filter(|l| !l.starts_with('#')) {
                let v: Vec<f32> = line.split(' ').filter_map(|x| x.parse().ok()).collect();
                let [kind, p, a, native] = v[..] else {
                    continue;
                };
                let w = Warp {
                    shape: form(kind as u8).unwrap(),
                    shaper: Shaper::Off,
                    amount: a,
                };
                let got = warp(w, p);
                assert!(
                    (got - native).abs() <= tolerance,
                    "form {kind} p {p} a {a}: {got} vs {native}"
                );
                n += 1;
            }
            assert!(n > 100, "{n} cases");
        }
    }

    #[test]
    fn a_period_picks_the_levels_about_it() {
        assert_eq!(level(f64::INFINITY), (0, 0, 0.0));
        assert_eq!(level(2047.5), (0, 0, 0.0));
        assert_eq!(level(1.5), (LEVELS - 1, LEVELS - 1, 0.0));
        assert_eq!(level(1024.0), (2, 3, 1.0));
        let (lo, hi, blend) = level(183.0);
        assert_eq!((lo, hi), (10, 11));
        assert!((blend - 20.0 / 42.0).abs() < 1e-6);
    }

    #[test]
    fn a_table_without_every_level_is_refused() {
        let read = Read {
            position: 0.0,
            phase: 0.0,
            phase_random: 0.0,
            gain: 1.0,
            inharmonic: Inharmonic::OFF,
            modosc: ModOsc::OFF,
            rate: 48_000.0,
            quality: Default::default(),
            warps: [Warp::OFF; 2],
        };
        let spans: std::sync::Arc<[_]> = vec![(0, 8); LEVELS].into();
        assert!(Table::new((vec![0; 8].into(), 1.0), spans.clone(), read).is_some());
        assert!(Table::new((vec![0; 4].into(), 1.0), spans, read).is_none());
        assert!(Table::new((vec![0; 8].into(), 1.0), vec![(0, 8); 3].into(), read).is_none());
    }

    fn osc(unit: Unit, tune: f32) -> ModOsc {
        ModOsc {
            unit,
            tune,
            tune_range: (0.125, 8.0),
            ..ModOsc::OFF
        }
    }

    /// Kontakt 8.13.1, tools/kontakt-oracle/wt_mod_waves.py: semitones are
    /// −36..+36 over the knob; ratio steps whole harmonics (510000 reads 1,
    /// 520000 2, 540000 2, 600000 4, 900000 13, 480000 ½, 250000 ⅑, 0 1/16);
    /// Hz is 0.5·20000^x whatever the note.
    #[test]
    fn a_mod_oscillators_tune_reads_in_its_unit() {
        let r = |x| osc(Unit::Ratio, x).ratio();
        for (x, want) in [
            (0.5, 1.0),
            (0.51, 1.0),
            (0.52, 2.0),
            (0.54, 2.0),
            (0.6, 4.0),
            (0.75, 9.0),
            (0.9, 13.0),
            (1.0, 16.0),
            (0.48, 0.5),
            (0.4, 0.25),
            (0.25, 1.0 / 9.0),
            (0.1, 1.0 / 13.0),
            (0.0, 1.0 / 16.0),
        ] {
            assert!(
                (r(x) - want).abs() < 1e-5,
                "ratio at {x}: {} vs {want}",
                r(x)
            );
        }
        let st = |x| osc(Unit::Semitones, x).ratio();
        assert!(
            (st(0.0) - 0.125).abs() < 1e-6
                && (st(0.5) - 1.0).abs() < 1e-6
                && (st(1.0) - 8.0).abs() < 1e-5
        );
        // 440 Hz and 1 kHz notes alike: a fixed frequency.
        for note in [440.0 / 48_000.0, 1_000.0 / 48_000.0] {
            for (x, hz) in [(0.25, 5.946), (0.5, 70.71), (0.75, 840.9), (1.0, 10_000.0)] {
                let got = osc(Unit::Hz, x).cycles(note, 48_000.0) * 48_000.0;
                assert!((got - hz).abs() < 0.01 * hz, "{got} Hz at {x}, want {hz}");
            }
        }
        // A following unit moves with the note.
        assert!((osc(Unit::Ratio, 0.6).cycles(0.01, 48_000.0) - 0.04).abs() < 1e-9);
    }

    /// The waves are the sine, then Kontakt's own eight (peak 1 of the sine's):
    /// TX3 is the sine's positive half in the first half of the cycle and silent
    /// in the second.
    #[test]
    fn the_mod_oscillators_waves_are_kontakts() {
        let wave = |w, p| {
            ModOsc {
                wave: w,
                ..ModOsc::OFF
            }
            .wave_at(p)
        };
        assert!((wave(0, 0.25) - 1.0).abs() < 1e-12);
        for w in 0..=8 {
            let peak = (0..1000)
                .map(|i| wave(w, f64::from(i) / 1000.0).abs())
                .fold(0.0, f64::max);
            assert!((0.65..=1.01).contains(&peak), "wave {w} peaks at {peak}");
            assert!(
                wave(w, 0.0).abs() < 0.02,
                "wave {w} starts at {}",
                wave(w, 0.0)
            );
        }
        assert!((wave(3, 0.25) - 1.0).abs() < 0.01);
        assert!((0..100).all(|i| wave(3, 0.5 + f64::from(i) / 200.0).abs() < 0.01));
        // The triangle is the rounded one, 0.70 of the sine's peak.
        assert!((wave(1, 0.25) - 0.7).abs() < 0.02);
        // Past TX8 plays the sine.
        assert!((wave(12, 0.25) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn kt09_pre_and_post_form_phase_mod_diverge_with_warp_and_match_without() {
        // Build a single-cycle sine table across all mip levels.
        let mut data = Vec::new();
        let mut spans = Vec::new();
        for &len in &SIZE {
            let first = data.len() as u32;
            for i in 0..len {
                let ph = f64::from(i) / f64::from(len);
                let s = (std::f64::consts::TAU * ph).sin();
                data.push((s * 32_767.0).round() as i16);
            }
            spans.push((first, len));
        }
        let data: std::sync::Arc<[i16]> = data.into();
        let spans: std::sync::Arc<[(u32, u32)]> = spans.into();
        let render = |kind, w1| {
            let read = Read {
                position: 0.0,
                phase: 0.0,
                phase_random: 0.0,
                gain: 1.0,
                inharmonic: Inharmonic::OFF,
                modosc: ModOsc {
                    kind,
                    amount: 0.25,
                    tune: 0.5,
                    tune_range: (0.125, 8.0),
                    fm_hz: 2000.0,
                    wave: 0,
                    unit: Unit::Semitones,
                },
                rate: 48_000.0,
                quality: Quality::Medium,
                warps: [w1, Warp::OFF],
            };
            let mut table = Table::new((data.clone(), 1.0 / 32_767.0), spans.clone(), read)
                .expect("valid single-cycle table");
            let mut out = vec![[0.0f32; 2]; 128];
            let step = PERIOD * 440.0 / 48_000.0;
            table.render(|i| i as f64 * step, Some((step, 0.0)), step, &mut out);
            out
        };

        // Without form warps, pre-form (Pm) and post-form (PmPost) are identical.
        let pre_off = render(ModOscKind::Pm, Warp::OFF);
        let post_off = render(ModOscKind::PmPost, Warp::OFF);
        let diff_off = pre_off
            .iter()
            .zip(&post_off)
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(diff_off < 1e-6, "without warp max diff {diff_off}");

        // With a nonlinear phase warp active, pre-form and post-form PM must differ.
        let exp_warp = Warp {
            shape: Shape::Exp,
            shaper: Shaper::Off,
            amount: 0.8,
        };
        let pre_on = render(ModOscKind::Pm, exp_warp);
        let post_on = render(ModOscKind::PmPost, exp_warp);
        let diff_on = pre_on
            .iter()
            .zip(&post_on)
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(
            diff_on > 0.05,
            "with Exp warp active, pre-form and post-form PM must diverge (max diff {diff_on})"
        );
    }

    #[test]
    fn simd_ramped_pitch_all_warps_shapers_and_ssb_match_scalar_oracle() {
        let mut data = Vec::new();
        let mut spans = Vec::new();
        for cycle in 0..4usize {
            for &len in &SIZE {
                let first = data.len() as u32;
                for i in 0..len {
                    let ph = f64::from(i) / f64::from(len);
                    let s = (std::f64::consts::TAU * ph).sin()
                        + 0.3 * (cycle as f64 / 3.0) * (std::f64::consts::TAU * 3.0 * ph).sin();
                    data.push((s * 24_000.0).round() as i16);
                }
                spans.push((first, len));
            }
        }
        let data: std::sync::Arc<[i16]> = data.into();
        let spans: std::sync::Arc<[(u32, u32)]> = spans.into();
        let shapes = [
            Shape::Off,
            Shape::Sync,
            Shape::Cosine,
            Shape::Arcsine,
            Shape::CosineArcsine,
            Shape::Pulse,
            Shape::Skew {
                reach: 0.9,
                side: Side::Both,
            },
            Shape::Flip,
            Shape::Mirror,
            Shape::Quantize,
            Shape::Seesaw,
            Shape::Exp,
            Shape::Log,
            Shape::LogExp,
            Shape::Bend { side: Side::Plus },
        ];
        let shapers = [
            Shaper::Off,
            Shaper::Edges,
            Shaper::Window,
            Shaper::Saturate,
            Shaper::Fold,
            Shaper::Blinds(4),
            Shaper::Arch,
            Shaper::Peak,
            Shaper::Fall,
            Shaper::Wrap,
        ];
        let step0 = 220.0 * PERIOD / 48_000.0;
        let ddp = 0.0035 * step0;
        for (idx, &shape) in shapes.iter().enumerate() {
            let shaper = shapers[idx % shapers.len()];
            let kind = match idx % 4 {
                0 => ModOscKind::Pm,
                1 => ModOscKind::Fm,
                2 => ModOscKind::FmBy,
                _ => ModOscKind::Ring,
            };
            let inharmonic = if idx % 3 == 0 {
                Inharmonic {
                    on: true,
                    amount: 0.72,
                    range: (0.5, 2.0),
                }
            } else {
                Inharmonic::OFF
            };
            let read = Read {
                position: 0.33,
                phase: 0.07,
                phase_random: 0.0,
                gain: 0.8,
                inharmonic,
                modosc: ModOsc {
                    kind,
                    amount: 0.42,
                    tune: 0.5,
                    tune_range: (0.5, 2.0),
                    fm_hz: 600.0,
                    wave: 0,
                    unit: Unit::Semitones,
                },
                rate: 48_000.0,
                quality: Quality::High,
                warps: [
                    Warp {
                        shape,
                        shaper,
                        amount: 0.38,
                    },
                    Warp::OFF,
                ],
            };
            let mut t_simd = Table::new((data.clone(), 1.0 / 32_767.0), spans.clone(), read)
                .expect("valid table");
            let mut t_ref = Table::new((data.clone(), 1.0 / 32_767.0), spans.clone(), read)
                .expect("valid table");
            let mut out_simd = [[0.0f32; 2]; 131];
            let mut out_ref = [[0.0f32; 2]; 131];
            // Render 3 consecutive blocks with quadratic pitch acceleration to verify state continuity.
            let mut cursor_base = 17.25f64;
            let mut cur_dp = step0;
            for blk in 0..3usize {
                t_simd.read.position = 0.33 + 0.08 * blk as f32;
                t_ref.read.position = 0.33 + 0.08 * blk as f32;
                let cur_fn = |i: u64| {
                    let fi = i as f64;
                    cursor_base + cur_dp * fi + 0.5 * ddp * fi * (fi - 1.0)
                };
                t_simd.render(cur_fn, Some((cur_dp, ddp)), cur_dp, &mut out_simd);
                t_ref.render(cur_fn, None, cur_dp, &mut out_ref);
                let worst = out_simd
                    .iter()
                    .flatten()
                    .zip(out_ref.iter().flatten())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    worst < 1e-4,
                    "ramped Table::render mismatch (shape={shape:?}, shaper={shaper:?}, kind={kind:?}, ssb={}, blk={blk}): {worst:e}",
                    inharmonic.on
                );
                let n = out_simd.len() as f64;
                cursor_base += cur_dp * n + 0.5 * ddp * n * (n - 1.0);
                cur_dp += ddp * n;
            }
        }
    }

    #[test]
    #[ignore = "benchmark"]
    fn bench_conflux_warped_modosc() {
        use std::hint::black_box;
        use std::time::Instant;
        let mut data = Vec::new();
        let mut spans = Vec::new();
        for cycle in 0..4usize {
            for &len in &SIZE {
                let first = data.len() as u32;
                for i in 0..len {
                    let ph = f64::from(i) / f64::from(len);
                    let s = (std::f64::consts::TAU * ph).sin()
                        + 0.3 * (cycle as f64 / 3.0) * (std::f64::consts::TAU * 3.0 * ph).sin();
                    data.push((s * 24_000.0).round() as i16);
                }
                spans.push((first, len));
            }
        }
        let data: std::sync::Arc<[i16]> = data.into();
        let spans: std::sync::Arc<[(u32, u32)]> = spans.into();
        let step = PERIOD * 440.0 / 48_000.0;
        let cases: [(&str, ModOscKind, Warp, Quality); 4] = [
            (
                "wt_clean_high (SIMD fast)",
                ModOscKind::Off,
                Warp::OFF,
                Quality::High,
            ),
            (
                "wt_warped_pm_high (Conflux)",
                ModOscKind::Pm,
                Warp {
                    shape: Shape::Bend { side: Side::Both },
                    shaper: Shaper::Off,
                    amount: 0.7,
                },
                Quality::High,
            ),
            (
                "wt_warped_fm_high (Conflux)",
                ModOscKind::Fm,
                Warp {
                    shape: Shape::Sync,
                    shaper: Shaper::Window,
                    amount: 0.45,
                },
                Quality::High,
            ),
            (
                "wt_warped_ring_med (Conflux)",
                ModOscKind::Ring,
                Warp {
                    shape: Shape::Cosine,
                    shaper: Shaper::Saturate,
                    amount: 0.6,
                },
                Quality::Medium,
            ),
        ];
        let mut out = [[0.0f32; 2]; 256];
        let blocks = 4_000usize;
        let total_frames = (blocks * 256) as f64;
        for (label, kind, w1, quality) in cases {
            let mut tbl = Table::new(
                (data.clone(), 1.0 / 32_767.0),
                spans.clone(),
                Read {
                    position: 0.37,
                    phase: 0.0,
                    phase_random: 0.0,
                    gain: 0.85,
                    inharmonic: Inharmonic::OFF,
                    modosc: ModOsc {
                        kind,
                        amount: 0.5,
                        tune: 0.5,
                        tune_range: (0.5, 2.0),
                        fm_hz: 1200.0,
                        wave: 1,
                        unit: Unit::Semitones,
                    },
                    rate: 48_000.0,
                    quality,
                    warps: [w1, Warp::OFF],
                },
            )
            .unwrap();
            for b in 0..100usize {
                let base = (b * 256) as f64 * step;
                tbl.render(
                    |i| base + step * i as f64,
                    Some((step, 0.0)),
                    step,
                    &mut out,
                );
            }
            let t0 = Instant::now();
            for b in 0..blocks {
                let base = ((b + 100) * 256) as f64 * step;
                tbl.render(
                    |i| base + step * i as f64,
                    Some((step, 0.0)),
                    step,
                    &mut out,
                );
                black_box(&out);
            }
            let ns_vf = t0.elapsed().as_nanos() as f64 / total_frames;
            println!("{label:<32} | {ns_vf:>6.2} ns/vf");
        }
    }
}
