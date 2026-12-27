//! Load-time maths of a pad (axiom A2: the engine plays plain zones).
//! Each law follows the binary findings of
//! `docs/specs/toontrack-format.md` (B9–B12) `[ref]`, in our own words.
//!
//! - [`regions`], [`cap`]: which of a hit's layers are soft, main and hard,
//!   and how many takes each keeps (B10).
//! - [`knee`], [`spans`], [`velocity_ranges`]: the velocity each layer
//!   answers (B9).
//! - [`velocity_gain`]: the level a velocity plays a layer at (B11).
//! - [`Pick`]: how a layer's takes are chosen (B12).

use std::ops::RangeInclusive;

/// Where a layer sits on the velocity axis (B10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Region {
    /// Below the knee.
    Soft,
    /// Velocity-layered across the knee.
    Main,
    /// Above the knee's top.
    Hard,
}

impl Region {
    /// Its place in a `laylim` triple.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Soft => 0,
            Self::Main => 1,
            Self::Hard => 2,
        }
    }
}

/// The region of each of a hit's layers, given softest first by their
/// letters. Letters `L`/`S`/`H` alone (at most three) tag soft, main and
/// hard. Otherwise, of `n` layers the top is hard when `n ≥ 3`, then the
/// bottom is soft when three or more remain; the rest are main.
#[must_use]
pub fn regions(letters: &[u8]) -> Vec<Region> {
    let tagged = !letters.is_empty()
        && letters.len() <= 3
        && letters.iter().all(|l| matches!(l, b'L' | b'S' | b'H'));
    if tagged {
        return letters
            .iter()
            .map(|l| match l {
                b'L' => Region::Soft,
                b'H' => Region::Hard,
                _ => Region::Main,
            })
            .collect();
    }
    let n = letters.len();
    let mut out = vec![Region::Main; n];
    let mut rest = n;
    if n >= 3
        && let Some(top) = out.last_mut()
    {
        *top = Region::Hard;
        rest -= 1;
    }
    if rest >= 3
        && let Some(bottom) = out.first_mut()
    {
        *bottom = Region::Soft;
    }
    out
}

/// Takes kept per layer in `region`: the smaller of the pad's and the
/// kit's `laylim` value; negative or absent is no cap (`None`), 0 drops the
/// region's layers.
#[must_use]
pub fn cap(pad: Option<&[i32]>, kit: Option<&[i32]>, region: Region) -> Option<usize> {
    let read = |l: Option<&[i32]>| {
        l.and_then(|l| l.get(region.index()))
            .and_then(|&v| usize::try_from(v).ok())
    };
    match (read(pad), read(kit)) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Continuous 0..=1 lookup through a Toontrack `curve { i x y }` table
/// (piecewise linear between sorted `(x, y)` breakpoints).
#[must_use]
pub fn curved_norm(x: f64, curve: Option<&[(f64, f64)]>) -> f64 {
    let x = x.clamp(0.0, 1.0);
    let Some(points) = curve.filter(|p| p.len() >= 2) else {
        return x;
    };
    let mut sorted: Vec<(f64, f64)> = points
        .iter()
        .map(|&(px, py)| (px.clamp(0.0, 1.0), py.clamp(0.0, 1.0)))
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    if let Some(&(x0, y0)) = sorted.first()
        && x <= x0
    {
        return if x0 <= 0.0 { y0 } else { y0 * (x / x0) };
    }
    let mut prev = sorted.first().copied().unwrap_or((0.0, 0.0));
    for &(px, py) in sorted.iter().skip(1) {
        if x <= px {
            let span = px - prev.0;
            return if span <= 0.0 {
                py
            } else {
                prev.1 + (py - prev.1) * (x - prev.0) / span
            };
        }
        prev = (px, py);
    }
    prev.1 + (1.0 - prev.1) * (x - prev.0) / (1.0 - prev.0).max(f64::EPSILON)
}

/// Velocity 1..=127 through the pad's curve (`curve { i x y }`: input `x`
/// to output `y`, both 0..=1, linear between points); no curve: as played.
#[must_use]
pub fn curved(velocity: u8, curve: Option<&[(f64, f64)]>) -> f64 {
    curved_norm(f64::from(velocity) / 127.0, curve)
}

/// The curved velocity on 0..=127.
#[must_use]
pub fn shaped(velocity: u8, curve: Option<&[(f64, f64)]>) -> u8 {
    (curved(velocity, curve) * 127.0).round().clamp(0.0, 127.0) as u8
}

/// The knee when a pad sets none.
pub const KNEE: (f64, f64) = (20.0, 127.0);

/// The constant `s` of the soft-level and soft-gain laws.
pub const SOFT_K: f64 = 10.0;

/// A pad's knee `(L', H)`. `L` is clamped to `≤ H`. `softlev` (default 1)
/// moves the low edge: `L' = round((H+1)·t/(1+t))` with
/// `t = L/(H−L+1) − ln(softlev)/s`, clamped to 1..=126; softlev 1 leaves `L`.
#[must_use]
pub fn knee(low: Option<f64>, high: Option<f64>, softlev: Option<f64>) -> (u8, u8) {
    let high = high.unwrap_or(KNEE.1).clamp(1.0, 127.0);
    let mut low = low.unwrap_or(KNEE.0).clamp(0.0, high);
    if let Some(s) = softlev.filter(|s| *s > 0.0 && (*s - 1.0).abs() > f64::EPSILON) {
        let t = low / (high - low + 1.0) - s.ln() / SOFT_K;
        if t > -1.0 {
            low = ((high + 1.0) * t / (1.0 + t)).round().clamp(1.0, 126.0);
        }
    }
    (low as u8, high as u8)
}

/// One kept layer's place on the (curved) velocity axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// Velocities it answers, inclusive; `lo > hi` when none.
    pub lo: u8,
    pub hi: u8,
    /// The velocity it was recorded for (B9's nominal).
    pub nominal: u8,
}

impl Span {
    #[must_use]
    pub fn contains(self, v: u8) -> bool {
        self.lo <= v && v <= self.hi
    }
}

/// The span of each layer (softest first) for `regions` over knee
/// `(L', H)`. Main layer `k` of `N` covers `L' + ⌊k·w⌋ ..= L' +
/// ⌊(k+1)·w − 0.005⌋`, `w = (H − L')/N` (an edge two layers share goes
/// to the louder), nominal `L' + ⌊(k+½)·w⌋`. The soft
/// layer takes `1..L'` with nominal `L'`, the hard one `H..=127` with
/// nominal `H`. Without a soft layer the softest main layer reaches down
/// to 1; without a hard one the loudest reaches 127. With no main layers
/// and both soft and hard, they meet at `M = ⌊(L' + H)/2⌋`, both nominal
/// `M` (B9) `[ref]`.
#[must_use]
pub fn spans(regions: &[Region], (low, high): (u8, u8)) -> Vec<Span> {
    let n_main = regions.iter().filter(|r| **r == Region::Main).count();
    let has_soft = regions.contains(&Region::Soft);
    let has_hard = regions.contains(&Region::Hard);
    // With no main layers, soft and hard meet half way up the knee.
    let (soft_nominal, high) = if n_main == 0 && has_soft && has_hard {
        let m = ((u16::from(low) + u16::from(high)) / 2) as u8;
        (m, m)
    } else {
        (low, high)
    };
    let (l, h) = (f64::from(low), f64::from(high));
    let w = if n_main > 0 {
        (h - l) / n_main as f64
    } else {
        0.0
    };
    let top = if has_hard {
        high.saturating_sub(1)
    } else {
        127
    };
    let mut k = 0usize;
    regions
        .iter()
        .map(|r| match r {
            Region::Soft => {
                let hi = if n_main > 0 {
                    low.saturating_sub(1)
                } else {
                    top
                };
                Span {
                    lo: 1,
                    hi,
                    nominal: soft_nominal.max(1),
                }
            }
            Region::Hard => {
                let lo = if n_main == 0 && !has_soft {
                    1
                } else {
                    high.max(1)
                };
                Span {
                    lo,
                    hi: 127,
                    nominal: high.max(1),
                }
            }
            Region::Main => {
                // A shared edge goes to the louder layer.
                let start = |k: usize| (l + (k as f64 * w).floor()) as u8;
                let mut lo = start(k);
                let end = (l + ((k + 1) as f64 * w - 0.005).floor()).max(0.0) as u8;
                let mut hi = end.min(start(k + 1).saturating_sub(1));
                let nominal = (l + ((k as f64 + 0.5) * w).floor()) as u8;
                if k == 0 && !has_soft {
                    lo = 1;
                }
                if k + 1 == n_main {
                    hi = top;
                }
                k += 1;
                Span {
                    lo: lo.max(1),
                    hi,
                    nominal,
                }
            }
        })
        .collect()
}

/// The layer each played velocity 1..=127 plays, through the pad's curve.
#[must_use]
pub fn layer_of(spans: &[Span], curve: Option<&[(f64, f64)]>) -> [Option<usize>; 128] {
    layer_of_with(spans, curve, false)
}

/// Like [`layer_of`], optionally applying `velvoldown` (velocities above a
/// layer's nominal play the next louder layer scaled down `[ref]`).
#[must_use]
pub fn layer_of_with(
    spans: &[Span],
    curve: Option<&[(f64, f64)]>,
    velvoldown: bool,
) -> [Option<usize>; 128] {
    let mut out = [None; 128];
    for (v, slot) in (0u8..).zip(out.iter_mut()).skip(1) {
        let s = shaped(v, curve).max(1);
        let base = spans.iter().position(|sp| sp.contains(s));
        *slot = match base {
            Some(li)
                if velvoldown
                    && li + 1 < spans.len()
                    && spans.get(li).is_some_and(|sp| s > sp.nominal) =>
            {
                Some(li + 1)
            }
            other => other,
        };
    }
    out
}

/// The played velocities of each layer, softest first: the lowest to the
/// highest velocity that plays it (`None`: none does).
#[must_use]
pub fn velocity_ranges(
    spans: &[Span],
    curve: Option<&[(f64, f64)]>,
) -> Vec<Option<RangeInclusive<u8>>> {
    velocity_ranges_with(spans, curve, false)
}

/// Like [`velocity_ranges`], optionally applying `velvoldown`.
#[must_use]
pub fn velocity_ranges_with(
    spans: &[Span],
    curve: Option<&[(f64, f64)]>,
    velvoldown: bool,
) -> Vec<Option<RangeInclusive<u8>>> {
    let table = layer_of_with(spans, curve, velvoldown);
    let mut out: Vec<Option<RangeInclusive<u8>>> = vec![None; spans.len()];
    for v in 1..=127u8 {
        if let Some(slot) = table
            .get(usize::from(v))
            .copied()
            .flatten()
            .and_then(|l| out.get_mut(l))
        {
            *slot = Some(slot.clone().map_or(v..=v, |r| *r.start()..=v));
        }
    }
    out
}

/// The played velocities of each kept take, per layer (softest first),
/// when the pad neither cycles (`H`) nor borrows (`S`): each layer's core
/// span splits evenly among its `takes`, take `j` of `n` covering
/// `lo + ⌊j·w⌋ ..= lo + ⌊(j+1)·w − 0.005⌋` with `w` = the core's width / `n`
/// (B9's second table) `[ref]`. The cores are `0..L'` (soft), the knee
/// split of [`spans`] (main) and `H..=127` (hard; with no main layers the
/// meeting point). A velocity a layer plays below its core takes its first
/// take; one at or above `H` in a pad without a hard layer takes the
/// loudest layer's last take; any other above the core takes the first.
#[must_use]
pub fn take_ranges(
    regions: &[Region],
    knee: (u8, u8),
    takes: &[usize],
    curve: Option<&[(f64, f64)]>,
) -> Vec<Vec<Option<RangeInclusive<u8>>>> {
    let spans = spans(regions, knee);
    let (low, high) = knee;
    let n_main = regions.iter().filter(|r| **r == Region::Main).count();
    let has_hard = regions.contains(&Region::Hard);
    let hard_lo = spans
        .iter()
        .zip(regions)
        .find(|(_, r)| **r == Region::Hard)
        .map_or(high, |(s, _)| s.nominal);
    let w = (f64::from(high) - f64::from(low)) / n_main.max(1) as f64;
    // (lowest, highest, width) of each layer's core.
    let mut k = 0usize;
    let cores: Vec<(f64, f64, f64)> = regions
        .iter()
        .map(|r| match r {
            Region::Soft => (0.0, f64::from(low) - 1.0, f64::from(low)),
            Region::Hard => (f64::from(hard_lo), 127.0, 128.0 - f64::from(hard_lo)),
            Region::Main => {
                let lo = f64::from(low) + (k as f64 * w).floor();
                let hi = f64::from(low) + ((k + 1) as f64 * w - 0.005).floor();
                k += 1;
                (lo, hi, hi - lo + 1.0)
            }
        })
        .collect();
    let take_of = |layer: usize, s: f64| -> usize {
        let n = takes.get(layer).copied().unwrap_or(1).max(1);
        let Some(&(lo, hi, width)) = cores.get(layer) else {
            return 0;
        };
        if s < lo {
            return 0;
        }
        if s > hi {
            let loudest = layer + 1 == regions.len();
            return if loudest && !has_hard && s >= f64::from(high) {
                n - 1
            } else {
                0
            };
        }
        let step = width / n as f64;
        (0..n)
            .find(|&j| s <= lo + ((j + 1) as f64 * step - 0.005).floor())
            .unwrap_or(n - 1)
    };
    let table = layer_of(&spans, curve);
    let mut out: Vec<Vec<Option<RangeInclusive<u8>>>> =
        takes.iter().map(|&n| vec![None; n]).collect();
    for v in 1..=127u8 {
        let Some(layer) = table.get(usize::from(v)).copied().flatten() else {
            continue;
        };
        let j = take_of(layer, f64::from(shaped(v, curve).max(1)));
        if let Some(slot) = out.get_mut(layer).and_then(|l| l.get_mut(j)) {
            *slot = Some(slot.clone().map_or(v..=v, |r| *r.start()..=v));
        }
    }
    out
}

/// What shapes a pad's level by velocity (B11).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VelGain {
    /// `velocitycutoff c`: under it the level falls as `(v − 1)/(c − 1)`.
    pub cutoff: Option<f64>,
    /// `velvolsoft`: under the softest layer's nominal, an exponential fall.
    pub soft: bool,
    /// `normalized n`.
    pub normalized: Option<f64>,
    /// `H − L' + 1`.
    pub knee_width: f64,
    /// The soft law's constant: [`SOFT_K`], 4 when the pad has no main layers.
    pub k: f64,
}

/// The linear gain velocity `v` (curved) plays layer `layer` at: `spans`
/// and `levels` (each layer's first-take level statistic) of all layers.
///
/// Velocity is first held to the nominals: above the loudest nominal it
/// counts as that nominal; at or under the loudest nominal with
/// `normalized n ≠ 0` or under the softest nominal, `velvolsoft` takes the
/// soft law and stops, and without `velvolsoft` it counts as the softest
/// nominal. The held velocity then scales towards the neighbour, so a
/// borrowed layer (B12) still moves to the played velocity (B11) `[ref]`.
#[must_use]
pub fn velocity_gain(v: u8, layer: usize, spans: &[Span], levels: &[f64], law: VelGain) -> f64 {
    let mut v = f64::from(v);
    let mut g = 1.0;
    if let Some(c) = law.cutoff.filter(|c| *c > 1.0)
        && v < c
    {
        g *= ((v - 1.0) / (c - 1.0)).max(0.0);
    }
    let (Some(first), Some(last), Some(own)) = (spans.first(), spans.last(), spans.get(layer))
    else {
        return g;
    };
    let nominal = |s: &Span| f64::from(s.nominal);
    let normalized = law.normalized.filter(|n| *n != 0.0);
    if v > nominal(last) {
        v = nominal(last);
    } else if v < nominal(first) || normalized.is_some() {
        if law.soft {
            g *= (law.k * (v - nominal(first)) / law.knee_width.max(1.0)).exp();
            if let Some(n) = normalized {
                g = (n + 1.0) * g / (n * g + 1.0);
            }
            return g;
        }
        v = nominal(first);
    }
    let vk = nominal(own);
    if (v - vk).abs() < f64::EPSILON {
        return g;
    }
    let Some(j) = (if v > vk {
        layer.checked_add(1)
    } else {
        layer.checked_sub(1)
    }) else {
        return g;
    };
    let (Some(other), Some(&ek), Some(&ej)) = (spans.get(j), levels.get(layer), levels.get(j))
    else {
        return g;
    };
    let vj = nominal(other);
    // Only where the level statistic grows the way velocity moves.
    if (vj - vk).abs() > f64::EPSILON && ek > 0.0 && ej > 0.0 && (ej - ek) * (vj - vk) > 0.0 {
        g *= (ej / ek).powf(0.5 * (v - vk) / (vj - vk));
    }
    g
}

/// How a layer's takes are chosen (B12, `cycle` and `random`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    /// `H`: step through the layer's takes; off, its first take always plays.
    pub cycle: bool,
    /// `S`: on quick repeats, borrow takes of the neighbouring layers.
    pub borrow: bool,
    /// Step at random, never repeating the take just played; off, in turn.
    pub random: bool,
}

impl Pick {
    /// Defaults `H` on, `S` off, random on; then each `cycle` statement in
    /// order: `NOT` makes the letters after it clear their flag, `ALL` is
    /// both, other letters are ignored. `alternate` (an older key) and
    /// `random 0` turn random off.
    #[must_use]
    pub fn read(cycle: &[Vec<String>], random: Option<bool>, alternate: Option<bool>) -> Self {
        let mut p = Self {
            cycle: true,
            borrow: false,
            random: random.unwrap_or(true) && alternate != Some(true),
        };
        for statement in cycle {
            let mut set = true;
            for w in statement {
                match w.as_str() {
                    "NOT" | "not" => set = false,
                    "ALL" | "all" => (p.cycle, p.borrow) = (set, set),
                    "H" | "h" => p.cycle = set,
                    "S" | "s" => p.borrow = set,
                    _ => {}
                }
            }
        }
        p
    }

    /// Without `H` and `S` a layer's velocity span splits among its takes
    /// ([`take_ranges`]); otherwise the takes are picked per hit.
    #[must_use]
    pub const fn splits(self) -> bool {
        !self.cycle && !self.borrow
    }
}

/// Notes as contiguous inclusive runs, sorted.
#[must_use]
pub fn key_runs(notes: &[u8]) -> Vec<RangeInclusive<u8>> {
    let mut sorted = notes.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut out: Vec<RangeInclusive<u8>> = Vec::new();
    for n in sorted {
        match out.last_mut() {
            Some(r) if r.end().checked_add(1) == Some(n) => *r = *r.start()..=n,
            _ => out.push(n..=n),
        }
    }
    out
}

/// Linear gain to dB, silence at −144.
#[must_use]
pub fn db(gain: f64) -> f32 {
    if gain <= 0.0 {
        -144.0
    } else {
        (20.0 * gain.log10()) as f32
    }
}

/// A Toontrack pan (0 left, 0.5 centre, 1 right) as −1..=1.
#[must_use]
pub fn pan(p: f64) -> f32 {
    ((p.clamp(0.0, 1.0) * 2.0) - 1.0) as f32
}

/// Seconds a note-off, aftertouch or start fade lasts in a mic (B14):
/// `fadetime`, capped at `r·ln 10¹⁰` by `faderelaxtime r > 0`, plus
/// `-xtrafade` when the channel's `xtrafade` is negative, plus
/// `fadexambient` in an ambience mic the pad is not close in `[ref]`.
#[must_use]
pub fn fade_seconds(
    fadetime: f64,
    relax: Option<f64>,
    xambient: Option<f64>,
    ambient: bool,
    xtrafade: f64,
) -> f64 {
    fade_seconds_with_ratio(fadetime, None, relax, xambient, ambient, xtrafade, None).1
}

/// Like [`fade_seconds`], also returning `fadeonset` seconds and scaling
/// `fadetime`, `fadeonset`, and `faderelaxtime` by `ratio_duration_s` when
/// `faderatio 1` is active `[ref]`.
#[must_use]
pub fn fade_seconds_with_ratio(
    fadetime: f64,
    fadeonset: Option<f64>,
    relax: Option<f64>,
    xambient: Option<f64>,
    ambient: bool,
    xtrafade: f64,
    ratio_duration_s: Option<f64>,
) -> (f64, f64) {
    let base = ratio_duration_s.filter(|&d| d > 0.0).unwrap_or(1.0);
    let onset = fadeonset.unwrap_or(0.0).max(0.0) * base;
    let mut t = fadetime.max(0.0) * base;
    if let Some(r) = relax.filter(|r| *r > 0.0) {
        t = t.min(r * base * 1e10f64.ln());
    }
    if xtrafade < 0.0 {
        t += -xtrafade;
    }
    if ambient {
        t += xambient.unwrap_or(0.0).max(0.0);
    }
    (onset, t)
}

/// Linear hit-start fade length for a channel with positive `xtrafade` (B14):
/// `xtrafade` times the pitched sample length `(frames − 1) / (rate · pitch)`,
/// or `None` when `xtrafade <= 0` `[ref]`.
#[must_use]
pub fn xtrafade_seconds(frames: u64, rate: u32, pitch: Option<f64>, xtrafade: f64) -> Option<f64> {
    if xtrafade <= 0.0 || frames <= 1 || rate == 0 {
        return None;
    }
    let ratio = pitch.filter(|p| *p > 0.0).unwrap_or(1.0);
    let duration = (frames - 1) as f64 / (f64::from(rate) * ratio);
    Some(duration * xtrafade)
}

/// A re-hit counts as a fast repeat for layer borrowing within this many
/// milliseconds of the layer's last hit (B12).
pub const BORROW_MS: u32 = 500;

/// `semimax` when a pad names none (B12).
pub const SEMIMAX: f64 = 4.0;

/// Per-pad linear congruential generator parameters (B12) `[ref]`.
pub const LCG_MUL: u32 = 5_108_197;
pub const LCG_ADD: u32 = 7_033_231;
pub const LCG_MOD: u32 = 15_485_863;

/// Default `randomseed` when a pad names none (B12) `[ref]`.
pub const DEFAULT_SEED: u32 = 1;

/// Steps precomputed for a fast-repeat borrowing cycle (B12).
pub const BORROW_STEPS: u8 = 32;

/// One step of the pad's exact vendor LCG (B12) `[ref]`:
/// `x <- (5_108_197 * x + 7_033_231) mod 15_485_863`.
#[must_use]
pub const fn lcg_next(state: u32) -> u32 {
    (((LCG_MUL as u64) * (state as u64) + (LCG_ADD as u64)) % (LCG_MOD as u64)) as u32
}

/// In-layer take pick sequence of length `len` over `0..takes` (B12) `[ref]`.
///
/// Cursor `c` starts at `0`; each hit plays `c`, then advances by
/// `1 + ((x >> 3) mod (takes - 1))` (wrapped mod `takes`) when `takes > 1` and
/// `random` is on, never repeating the take just played, or by `1` in turn when
/// `random` is off.
#[must_use]
pub fn take_sequence(takes: usize, random: bool, seed: u32, len: usize) -> Vec<usize> {
    if takes == 0 || len == 0 {
        return Vec::new();
    }
    let mut state = seed % LCG_MOD;
    let mut cursor = 0usize;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        out.push(cursor);
        if takes > 1 {
            let step = if random {
                state = lcg_next(state);
                1 + ((state >> 3) as usize) % (takes - 1)
            } else {
                1
            };
            cursor = (cursor + step) % takes;
        }
    }
    out
}

/// Deterministic permutation of `0..takes` ordered by first visit in the pad's
/// B12 vendor-LCG [`take_sequence`] (identity `0..takes` when `!random` or
/// `takes <= 2`).
#[must_use]
pub fn take_order(takes: usize, random: bool, seed: u32) -> Vec<usize> {
    if !random || takes <= 2 {
        return (0..takes).collect();
    }
    let mut seen = vec![false; takes];
    let mut order = Vec::with_capacity(takes);
    for idx in take_sequence(takes, true, seed, takes.saturating_mul(16)) {
        if let Some(flag) = seen.get_mut(idx)
            && !*flag
        {
            *flag = true;
            order.push(idx);
            if order.len() == takes {
                return order;
            }
        }
    }
    for (idx, &was_seen) in seen.iter().enumerate() {
        if !was_seen {
            order.push(idx);
        }
    }
    order
}

/// Continuous velocity multiplier (`0.0..=1.0`) for a `TailMute` / `TRANSMUTE`
/// transition carrying fractional `loss` and/or `velloss` (B14, B15), or `None`
/// when no attenuation applies. Clamps monotonically at `1.0` with no cliff.
#[must_use]
pub fn relay_velocity_scale(loss: Option<f64>, velloss: Option<f64>) -> Option<f32> {
    let mut scale = 1.0_f64;
    let mut touched = false;
    if let Some(l) = loss.filter(|&v| v.is_finite() && v > 0.0) {
        touched = true;
        scale *= 1.0 - l.clamp(0.0, 1.0);
    }
    if let Some(vl) = velloss.filter(|&v| v.is_finite() && v > 0.0) {
        touched = true;
        scale *= 1.0 - vl.clamp(0.0, 1.0);
    }
    touched.then_some(scale as f32)
}

/// Scaled full-scale (`127`) MIDI relay velocity (`1..=127`) for a `TailMute` /
/// `TRANSMUTE` transition carrying `loss` and/or `velloss` (B14, B15).
#[must_use]
pub fn relay_velocity(loss: Option<f64>, velloss: Option<f64>) -> Option<u8> {
    relay_velocity_scale(loss, velloss).map(|s| (127.0 * s).round().clamp(1.0, 127.0) as u8)
}

/// Which layer a fast repeat plays during layer borrowing (B12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorrowPick {
    Own,
    Lower,
    Upper,
}

/// Layer borrowing (B12, `cycle S`): for each layer (`regions` and `takes`
/// per kept layer, softest first), the neighbouring layers a fast repeat may
/// sound a take of; empty when it borrows none. Borrowing needs `S`, two main
/// layers, and (with `H`) fewer than `semimax` takes in the layer; the layer
/// above is left out when it is hard and the pad sets `nohardsemi`.
#[must_use]
pub fn borrow_from(
    regions: &[Region],
    takes: &[usize],
    pick: Pick,
    semimax: Option<f64>,
    nohardsemi: bool,
) -> Vec<Vec<usize>> {
    let mains = regions.iter().filter(|r| **r == Region::Main).count();
    let semimax = semimax.unwrap_or(SEMIMAX);
    (0..regions.len())
        .map(|i| {
            let few = !pick.cycle || takes.get(i).is_some_and(|&n| (n as f64) < semimax);
            if !pick.borrow || mains < 2 || !few {
                return Vec::new();
            }
            let above = regions
                .get(i + 1)
                .filter(|r| !(nohardsemi && **r == Region::Hard));
            i.checked_sub(1)
                .into_iter()
                .chain(above.map(|_| i + 1))
                .collect()
        })
        .collect()
}

/// Fast-repeat layer sequence for a borrowing layer (B12) `[ref]`.
///
/// Starting right after an initial slow hit of the layer itself (`Own`), each
/// step follows the pad's LCG and candidate-exclusion law:
/// - With 3 or more total candidates (`own` + adjacent neighbours), the layer
///   played on the previous hit loses one slot (so a borrowed neighbour never
///   repeats back-to-back, and a 1-take layer never repeats itself), and the
///   draw is `(x >> 2) mod remaining`.
/// - With 2 candidates (`own == 1` and one neighbour), hits alternate except
///   for a 1-in-4 chance (`(x & 0x18) == 0`) to repeat once, never twice in a
///   row.
#[must_use]
pub fn borrow_sequence(
    own: usize,
    has_lower: bool,
    has_upper: bool,
    seed: u32,
    len: usize,
) -> Vec<BorrowPick> {
    let own_slots = i32::try_from(own.max(1)).unwrap_or(i32::MAX);
    let base_count = own_slots + i32::from(has_lower) + i32::from(has_upper);
    let base_off = if has_lower { -1 } else { 0 };
    let mut state = seed % LCG_MOD;
    let mut prev = BorrowPick::Own;
    let mut repeated = false;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        let next = if base_count >= 3 {
            let mut own_bound = own_slots;
            let mut count = base_count;
            let mut off = base_off;
            match prev {
                BorrowPick::Lower => {
                    off += 1;
                    count -= 1;
                }
                BorrowPick::Own => {
                    own_bound -= 1;
                    count -= 1;
                }
                BorrowPick::Upper => {
                    count -= 1;
                }
            }
            state = lcg_next(state);
            let draw = ((state >> 2) % count as u32) as i32 + off;
            repeated = false;
            if draw >= own_bound {
                BorrowPick::Upper
            } else if draw < 0 {
                BorrowPick::Lower
            } else {
                BorrowPick::Own
            }
        } else if base_count > own_slots {
            let neighbour = if has_lower {
                BorrowPick::Lower
            } else {
                BorrowPick::Upper
            };
            let flip = |p| match p {
                BorrowPick::Own => neighbour,
                _ => BorrowPick::Own,
            };
            if repeated {
                repeated = false;
                flip(prev)
            } else {
                state = lcg_next(state);
                if (state & 0x18) == 0 {
                    repeated = true;
                    prev
                } else {
                    repeated = false;
                    flip(prev)
                }
            }
        } else {
            BorrowPick::Own
        };
        prev = next;
        out.push(next);
    }
    out
}

/// Controller calibration transform for `hatsCtrl` (`lo`, `hi`, `lim`, `curve`).
#[derive(Clone, Debug, PartialEq)]
pub struct CtrlTransform {
    pub lo: f64,
    pub hi: f64,
    pub lim: f64,
    pub curve: Option<Vec<(f64, f64)>>,
}

impl Default for CtrlTransform {
    fn default() -> Self {
        Self {
            lo: 0.0,
            hi: 127.0,
            lim: 127.0,
            curve: None,
        }
    }
}

impl CtrlTransform {
    /// Applies `curve` then `[lo, hi]` range scaling and `lim` cap to raw CC `0..=127`.
    #[must_use]
    pub fn eval(&self, cc: u8) -> u8 {
        let lo = self.lo.clamp(0.0, 127.0);
        let hi = self.hi.clamp(lo, 127.0);
        let lim = self.lim.clamp(0.0, 127.0);
        let y = curved_norm(f64::from(cc) / 127.0, self.curve.as_deref());
        let scaled = lo + (hi - lo) * y;
        scaled.min(lim).round().clamp(0.0, 127.0) as u8
    }
}

/// Controller CC ranges for a `MAP` group's `map` thresholds (B15) `[ref]`.
///
/// Thresholds appear in strictly decreasing order in the config (higher CC
/// selects earlier members, e.g. more closed hi-hat steps). Member `i`
/// answers `[t_i, t_{i-1} - 1]`, with `t_{-1} = 128` and the last member
/// reaching down to `0`. Any non-decreasing entry is ignored, matching the
/// parser rule.
#[must_use]
pub fn map_ranges(thresholds: &[f64]) -> Vec<RangeInclusive<u8>> {
    let mut kept: Vec<u8> = Vec::with_capacity(thresholds.len());
    for &raw in thresholds {
        let t = (raw as i32).clamp(1, 127) as u8;
        if kept.last().is_none_or(|&prev| t < prev) {
            kept.push(t);
        }
    }
    let mut out = Vec::with_capacity(kept.len() + 1);
    let mut hi = 127u8;
    for &t in &kept {
        out.push(t..=hi);
        hi = t - 1;
    }
    out.push(0..=hi);
    out
}

/// Maps `MAP` thresholds through an optional `hatsCtrl` [`CtrlTransform`],
/// returning the raw MIDI CC runs `0..=127` that select each member.
#[must_use]
pub fn map_ranges_transformed(
    thresholds: &[f64],
    transform: Option<&CtrlTransform>,
) -> Vec<Vec<RangeInclusive<u8>>> {
    let base = map_ranges(thresholds);
    let Some(t) = transform else {
        return base.into_iter().map(|r| vec![r]).collect();
    };
    let mut buckets: Vec<Vec<u8>> = vec![Vec::new(); base.len()];
    for cc in 0..=127u8 {
        let eff = t.eval(cc);
        if let Some(idx) = base.iter().position(|r| r.contains(&eff))
            && let Some(bucket) = buckets.get_mut(idx)
        {
            bucket.push(cc);
        }
    }
    buckets.into_iter().map(|ccs| key_runs(&ccs)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";

    fn knees() -> Vec<(u8, u8)> {
        let mut out = Vec::new();
        for low in [1u8, 5, 20, 40, 64, 100, 126] {
            for high in [low, 64, 100, 120, 127] {
                if high >= low {
                    out.push((low, high));
                }
            }
        }
        out
    }

    /// For every layer count and knee: every velocity 1..=127 plays exactly
    /// one layer, layers follow velocity in order (monotonic), and the
    /// loudest velocity plays the loudest layer that sounds.
    #[test]
    fn the_layer_map_covers_every_velocity_monotonically() {
        for n in 1..=LETTERS.len() {
            let regions = regions(&LETTERS[..n]);
            for k in knees() {
                let spans = spans(&regions, k);
                let table = layer_of(&spans, None);
                let played: Vec<usize> = (1..=127)
                    .map(|v| table[v].unwrap_or_else(|| panic!("n {n} knee {k:?} v {v}")))
                    .collect();
                assert!(played.windows(2).all(|w| w[0] <= w[1]), "n {n} knee {k:?}");
                // Velocity 1 plays the softest layer that sounds at all.
                let first = spans.iter().position(|s| s.lo <= s.hi);
                assert_eq!(played.first().copied(), first, "n {n} knee {k:?}");
                assert_eq!(
                    *played.last().unwrap(),
                    spans.iter().rposition(|s| s.lo <= s.hi).unwrap()
                );
                // Nominal velocities rise with the layer among sounding layers.
                let nominals: Vec<u8> = spans
                    .iter()
                    .filter(|s| s.lo <= s.hi)
                    .map(|s| s.nominal)
                    .collect();
                assert!(
                    nominals.windows(2).all(|w| w[0] <= w[1]),
                    "n {n} knee {k:?} {spans:?}"
                );
            }
        }
    }

    /// The region rule from its own statement: the top is hard from three
    /// layers, the bottom soft when three remain under it, each at most once.
    #[test]
    fn regions_tag_the_extremes_only_when_enough_layers_remain() {
        for n in 0..=LETTERS.len() {
            let r = regions(&LETTERS[..n]);
            let count = |x| r.iter().filter(|y| **y == x).count();
            assert_eq!(count(Region::Hard), usize::from(n >= 3));
            assert_eq!(count(Region::Soft), usize::from(n >= 4));
            assert_eq!(
                count(Region::Main),
                n - count(Region::Hard) - count(Region::Soft)
            );
            assert!(r.windows(2).all(|w| w[0] <= w[1]));
        }
        assert_eq!(regions(b"LSH"), [Region::Soft, Region::Main, Region::Hard]);
        assert_eq!(regions(b"SH"), [Region::Main, Region::Hard]);
    }

    /// Main layers split the knee evenly: widths differ by at most one and
    /// the main region is exactly `L'..H` (hard takes `H..`).
    #[test]
    fn main_layers_split_the_knee_evenly() {
        for n in 4..=LETTERS.len() {
            let regions = regions(&LETTERS[..n]);
            let n_main = regions.iter().filter(|r| **r == Region::Main).count();
            for (low, high) in knees()
                .into_iter()
                .filter(|(l, h)| usize::from(h - l) >= 2 * n_main)
            {
                let spans = spans(&regions, (low, high));
                let main: Vec<&Span> = spans
                    .iter()
                    .zip(&regions)
                    .filter(|(_, r)| **r == Region::Main)
                    .map(|(s, _)| s)
                    .collect();
                assert_eq!(main[0].lo, low);
                assert_eq!(main.last().unwrap().hi, high - 1);
                let widths: Vec<i32> = main
                    .iter()
                    .map(|s| i32::from(s.hi) - i32::from(s.lo) + 1)
                    .collect();
                let (lo, hi) = (widths.iter().min().unwrap(), widths.iter().max().unwrap());
                assert!(hi - lo <= 1, "{widths:?}");
                assert_eq!(widths.iter().sum::<i32>(), i32::from(high - low));
                assert!(main.iter().all(|s| s.contains(s.nominal)));
            }
        }
    }

    #[test]
    fn softlev_one_leaves_the_knee_and_more_lowers_it() {
        for low in [5.0, 20.0, 60.0] {
            assert_eq!(knee(Some(low), Some(127.0), Some(1.0)).0, low as u8);
            let mut last = low as u8;
            for s in [1.5, 2.0, 4.0, 8.0] {
                let (l, _) = knee(Some(low), Some(127.0), Some(s));
                assert!(l <= last && (1..=126).contains(&l), "{low} {s} {l}");
                last = l;
            }
        }
        // L is clamped to H.
        assert_eq!(knee(Some(110.0), Some(100.0), None), (100, 100));
    }

    #[test]
    fn a_curve_moves_layer_edges_the_way_it_bends() {
        let spans = spans(&regions(b"AB"), (20, 127));
        let flat = velocity_ranges(&spans, None);
        let soft = [(0.5, 0.1), (1.0, 1.0)];
        let bent = velocity_ranges(&spans, Some(&soft));
        let edge = |r: &[Option<RangeInclusive<u8>>]| *r[0].clone().unwrap().end();
        assert!(edge(&bent) > edge(&flat));
    }

    /// `laylim` caps by their algebra, not a copy of the rule: the cap is
    /// one of the limits set (non-negative), no larger than any of them,
    /// symmetric in pad and kit, unmoved by the other regions' values, and
    /// absent only when neither side sets one.
    #[test]
    fn caps_take_the_smaller_limit_per_region() {
        let limits = [-3, -1, 0, 1, 2, 5, 9];
        let regions = [Region::Soft, Region::Main, Region::Hard];
        for (&a, &b) in limits
            .iter()
            .flat_map(|a| limits.iter().map(move |b| (a, b)))
        {
            for region in regions {
                // The other regions carry limits that would win if read.
                let triple = |v: i32| {
                    let mut t = [0; 3];
                    t[region.index()] = v;
                    t
                };
                let (pad, kit) = (triple(a), triple(b));
                let got = cap(Some(&pad), Some(&kit), region);
                assert_eq!(got, cap(Some(&kit), Some(&pad), region), "symmetric");
                let set: Vec<usize> = [a, b]
                    .iter()
                    .filter_map(|&v| usize::try_from(v).ok())
                    .collect();
                match got {
                    None => assert!(set.is_empty(), "{a} {b}"),
                    Some(n) => {
                        assert!(set.contains(&n), "{a} {b} -> {n}");
                        assert!(set.iter().all(|&m| n <= m), "{a} {b} -> {n}");
                    }
                }
                // A side without `laylim` is the same as a negative one.
                assert_eq!(
                    cap(Some(&pad), None, region),
                    cap(Some(&pad), Some(&triple(-1)), region)
                );
                assert_eq!(
                    cap(None, Some(&kit), region),
                    cap(Some(&triple(-1)), Some(&kit), region)
                );
            }
        }
        // Worked cases: 0 drops the region, a short triple leaves it uncapped.
        assert_eq!(
            cap(Some(&[0, 4, 4]), Some(&[3, 3, 3]), Region::Soft),
            Some(0)
        );
        assert_eq!(cap(Some(&[2]), Some(&[3]), Region::Soft), Some(2));
        assert_eq!(cap(Some(&[2]), None, Region::Hard), None);
        assert_eq!(cap(None, None, Region::Main), None);
    }

    /// The soft layer is recorded at the knee's low edge `L'` and the hard one
    /// at `H`; with no main layer the two meet half way, both recorded there,
    /// and every velocity still plays exactly one of them.
    #[test]
    fn soft_and_hard_nominals_sit_on_the_knee_edges() {
        for (low, high) in knees().into_iter().filter(|(l, h)| l < h) {
            let three = spans(&regions(b"LSH"), (low, high));
            assert_eq!(three[0].nominal, low.max(1), "{low} {high}");
            assert_eq!(three[2].nominal, high, "{low} {high}");

            let pair = spans(&regions(b"LH"), (low, high));
            let meet = ((u32::from(low) + u32::from(high)) / 2) as u8;
            assert_eq!(pair[0].nominal, meet.max(1), "{low} {high}");
            assert_eq!(pair[1].nominal, meet.max(1), "{low} {high}");
            assert_eq!(
                (pair[0].hi, pair[1].lo),
                (meet.saturating_sub(1), meet.max(1))
            );
            assert_eq!((pair[0].lo, pair[1].hi), (1, 127));
        }
    }

    /// Velocity held to the nominals still scales a layer towards its
    /// neighbour: a borrowed layer played louder than the top nominal sounds
    /// at its level at that nominal (half way to the neighbour's level ratio),
    /// and without `velvolsoft` one played under the softest nominal sounds as
    /// at that nominal. `normalized n ≠ 0` takes the soft law,
    /// `(n+1)e/(n·e+1)` with `e = exp(k(v − v₀)/w)`, up to the top nominal.
    #[test]
    fn held_velocities_still_scale_borrowed_layers() {
        let spans = spans(&regions(b"ABCDE"), (20, 120));
        let levels: Vec<f64> = (0..spans.len())
            .map(|i| 0.05 * 1.6f64.powi(i as i32))
            .collect();
        let top = spans.len() - 1;
        let (v0, vt) = (spans[0].nominal, spans[top].nominal);
        let under = top - 1;
        let half_up = (levels[top] / levels[under]).sqrt();
        for v in vt..=127 {
            let g = velocity_gain(v, under, &spans, &levels, law());
            assert!((g - half_up).abs() < 1e-12, "v {v}: {g} {half_up}");
        }
        let hard = VelGain {
            soft: false,
            ..law()
        };
        let half_down = (levels[0] / levels[1]).sqrt();
        for v in 1..v0 {
            let g = velocity_gain(v, 1, &spans, &levels, hard);
            assert!((g - half_down).abs() < 1e-12, "v {v}: {g} {half_down}");
        }
        for n in [-0.5, 0.5, 2.0] {
            let norm = VelGain {
                normalized: Some(n),
                ..law()
            };
            for v in 1..=vt {
                let e = (SOFT_K * (f64::from(v) - f64::from(v0)) / 108.0).exp();
                let want = (n + 1.0) * e / (n * e + 1.0);
                for layer in 0..spans.len() {
                    let g = velocity_gain(v, layer, &spans, &levels, norm);
                    assert!((g - want).abs() < 1e-12, "n {n} v {v} layer {layer}");
                }
            }
            // `normalized 0` is no normalization.
            let zero = VelGain {
                normalized: Some(0.0),
                ..law()
            };
            for v in 1..=127 {
                assert_eq!(
                    velocity_gain(v, 1, &spans, &levels, zero),
                    velocity_gain(v, 1, &spans, &levels, law())
                );
            }
        }
    }

    /// Without `H` and `S` every take of a layer plays: the takes tile the
    /// layer's velocities in order with no gap or overlap, each take of a
    /// layer inside the knee gets an even share of its core,
    /// and in a pad without a hard layer velocities from `H` up play the
    /// loudest layer's last take.
    #[test]
    fn kept_takes_split_each_layer_evenly() {
        for letters in [&b"ABCDEF"[..], b"ABC", b"AB", b"LSH"] {
            let regions = regions(letters);
            let takes: Vec<usize> = (0..regions.len()).map(|i| 1 + (i * 2) % 5).collect();
            for knee in [(20u8, 127u8), (30, 100), (10, 64)] {
                let layers = velocity_ranges(&spans(&regions, knee), None);
                let split = take_ranges(&regions, knee, &takes, None);
                for (li, (layer, per_take)) in layers.iter().zip(&split).enumerate() {
                    assert_eq!(per_take.len(), takes[li]);
                    let played: Vec<&RangeInclusive<u8>> = per_take.iter().flatten().collect();
                    let Some(layer) = layer else {
                        assert!(played.is_empty());
                        continue;
                    };
                    // In-order tiling of the layer's own velocities.
                    assert_eq!(played.first().map(|r| *r.start()), Some(*layer.start()));
                    assert_eq!(played.last().map(|r| *r.end()), Some(*layer.end()));
                    assert!(
                        played.windows(2).all(|w| w[0].end() + 1 == *w[1].start()),
                        "{letters:?} {knee:?} layer {li}: {per_take:?}"
                    );
                    // A layer strictly inside the knee is all core: even
                    // shares, except that the edge velocity it shares with
                    // the louder layer goes there, out of its last take.
                    let inside = *layer.start() >= knee.0 && *layer.end() < knee.1;
                    if inside && regions[li] == Region::Main {
                        assert_eq!(played.len(), takes[li], "{letters:?} {knee:?} {li}");
                        let widths: Vec<usize> = played.iter().map(|r| r.len()).collect();
                        let (last, rest) = widths.split_last().unwrap_or((&0, &[]));
                        let lo = rest.iter().min().unwrap_or(last);
                        let hi = rest.iter().max().unwrap_or(last);
                        // Shares within one of each other; the last loses at
                        // most the one shared edge velocity.
                        assert!(hi - lo <= 1 && (hi - 2..=*hi).contains(last), "{widths:?}");
                    }
                }
                if !regions.contains(&Region::Hard) {
                    let last = split.last().and_then(|l| l.last()).cloned().flatten();
                    assert!(
                        last.is_some_and(|r| r.contains(&knee.1) && *r.end() == 127),
                        "{letters:?} {knee:?}: {split:?}"
                    );
                }
            }
        }
    }

    fn law() -> VelGain {
        VelGain {
            cutoff: None,
            soft: true,
            normalized: None,
            knee_width: 108.0,
            k: SOFT_K,
        }
    }

    /// The gain law from its statement, against an independent evaluation:
    /// unity at each layer's nominal and above the top; a velocity cutoff
    /// scales linearly to zero at velocity 1; between layers the level moves
    /// half way (in log) towards the neighbour's level ratio at its nominal.
    #[test]
    fn velocity_gain_is_unity_at_nominals_and_halfway_at_neighbours() {
        let spans = spans(&regions(b"ABCDEF"), (20, 127));
        let levels: Vec<f64> = (0..spans.len())
            .map(|i| 0.05 * 1.6f64.powi(i as i32))
            .collect();
        for (k, s) in spans.iter().enumerate() {
            assert!((velocity_gain(s.nominal, k, &spans, &levels, law()) - 1.0).abs() < 1e-12);
        }
        for k in 0..spans.len() - 1 {
            let (a, b) = (spans[k].nominal, spans[k + 1].nominal);
            let at_next = velocity_gain(b, k, &spans, &levels, law());
            let want = (levels[k + 1] / levels[k]).sqrt();
            if f64::from(b) < f64::from(spans.last().unwrap().nominal) {
                assert!((at_next - want).abs() < 1e-9, "{k}: {at_next} {want}");
            }
            // Monotone over the velocities that play layer k from its nominal up.
            let g: Vec<f64> = (a..=b.min(spans[k].hi))
                .map(|v| velocity_gain(v, k, &spans, &levels, law()))
                .collect();
            assert!(g.windows(2).all(|w| w[0] <= w[1] + 1e-12));
        }
        // Above the top layer's nominal: as played.
        let top = spans.len() - 1;
        for v in spans[top].nominal..=127 {
            assert_eq!(velocity_gain(v, top, &spans, &levels, law()), 1.0);
        }
        // Cutoff: linear in v − 1 under it.
        let c = 40.0;
        let cut = VelGain {
            cutoff: Some(c),
            ..law()
        };
        for v in [1u8, 10, 20, 39] {
            let ratio = velocity_gain(v, 1, &spans, &levels, cut)
                / velocity_gain(v, 1, &spans, &levels, law());
            assert!((ratio - (f64::from(v) - 1.0) / (c - 1.0)).abs() < 1e-12);
        }
        // Soft law: exponential below the softest nominal, 1 at it.
        let v0 = f64::from(spans[0].nominal);
        for v in 1..spans[0].nominal {
            let g = velocity_gain(v, 0, &spans, &levels, law());
            let want = (SOFT_K * (f64::from(v) - v0) / 108.0).exp();
            assert!((g - want).abs() < 1e-12);
            let off = VelGain {
                soft: false,
                ..law()
            };
            assert_eq!(velocity_gain(v, 0, &spans, &levels, off), 1.0);
        }
    }

    #[test]
    fn a_level_falling_towards_velocity_is_not_followed() {
        let spans = spans(&regions(b"ABCD"), (20, 127));
        // Levels fall with layer: no interpolation anywhere.
        let levels = [0.4, 0.3, 0.2, 0.1];
        for k in 0..spans.len() {
            for v in spans[0].nominal..spans[spans.len() - 1].nominal {
                assert_eq!(velocity_gain(v, k, &spans, &levels, law()), 1.0);
            }
        }
    }

    #[test]
    fn cycle_statements_set_and_clear_flags_in_order() {
        let w = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let d = Pick::read(&[], None, None);
        assert_eq!((d.cycle, d.borrow, d.random), (true, false, true));
        let p = Pick::read(&[w("S")], None, None);
        assert!(p.cycle && p.borrow);
        let p = Pick::read(&[w("S"), w("NOT S L H")], None, None);
        assert!(!p.cycle && !p.borrow);
        let p = Pick::read(&[w("NOT ALL"), w("H")], Some(false), None);
        assert_eq!((p.cycle, p.borrow, p.random), (true, false, false));
        assert!(!Pick::read(&[], None, Some(true)).random);
    }

    /// A fade reaches silence at `fadetime`; the relax cap, negative
    /// `xtrafade` extension, ambience extension, and positive `xtrafade` cut
    /// follow their statements.
    #[test]
    fn fade_lengths() {
        for t in [0.02, 0.2, 0.35, 0.8] {
            assert_eq!(fade_seconds(t, None, None, false, 0.0), t);
            assert_eq!(fade_seconds(t, None, Some(0.5), true, 0.0), t + 0.5);
            assert_eq!(fade_seconds(t, None, Some(0.5), false, 0.0), t);
            // Negative xtrafade extends fades; positive leaves fade_seconds alone.
            assert!((fade_seconds(t, None, None, false, -0.25) - (t + 0.25)).abs() < 1e-12);
            assert_eq!(fade_seconds(t, None, None, false, 0.25), t);
            let r = 0.01;
            let capped = t.min(r * 23.025_850_93);
            assert!((fade_seconds(t, Some(r), None, false, 0.0) - capped).abs() < 1e-9);
            assert!((fade_seconds(t, Some(r), None, false, -0.5) - (capped + 0.5)).abs() < 1e-9);
        }
        // Positive `xtrafade` cuts over its fraction of the pitched length:
        // the cut scales linearly with `x` and inversely with the pitch ratio.
        for rate in [44_100u32, 48_000] {
            for seconds in [0.5f64, 2.0] {
                let frames = (seconds * f64::from(rate)) as u64 + 1;
                assert_eq!(xtrafade_seconds(frames, rate, None, 0.0), None);
                assert_eq!(xtrafade_seconds(frames, rate, None, -0.5), None);
                for x in [0.022, 0.1, 0.232] {
                    for ratio in [0.5, 1.0, 2.0] {
                        let cut = xtrafade_seconds(frames, rate, Some(ratio), x).unwrap();
                        assert!((cut - seconds / ratio * x).abs() < 1e-9, "{cut}");
                    }
                }
            }
        }
    }

    #[test]
    fn key_runs_join_neighbours() {
        assert_eq!(
            key_runs(&[36, 34, 35, 51, 96, 99, 98]),
            [34..=36, 51..=51, 96..=96, 98..=99]
        );
    }

    #[test]
    fn pan_and_db() {
        assert_eq!((pan(0.0), pan(0.5), pan(1.0)), (-1.0, 0.0, 1.0));
        assert!((db(0.5) + 6.0206).abs() < 1e-3);
        assert_eq!(db(0.0), -144.0);
    }

    /// Independent oracle for layer-borrowing transition laws:
    /// - With 3+ candidates, no borrowed neighbour ever repeats back-to-back,
    ///   and a 1-take layer never repeats itself (every hit changes layer).
    /// - With 2 candidates (1 own + 1 neighbour), never 3 identical hits in a
    ///   row, and both sides play.
    /// - Deterministic for a given seed and sensitive to different seeds.
    #[test]
    fn borrow_sequence_follows_exclusion_and_lcg_laws() {
        for (own, lo, hi) in [
            (1, true, true),
            (2, true, false),
            (2, false, true),
            (2, true, true),
            (3, true, true),
        ] {
            let seq = borrow_sequence(own, lo, hi, DEFAULT_SEED, 128);
            assert_eq!(seq.len(), 128);
            // Step 0 follows an initial slow hit of Own.
            let full: Vec<BorrowPick> = std::iter::once(BorrowPick::Own).chain(seq).collect();
            for w in full.windows(2) {
                // Borrowed neighbours never repeat consecutively.
                if w[0] != BorrowPick::Own {
                    assert_ne!(w[0], w[1], "own={own} lo={lo} hi={hi}: repeat {:?}", w[0]);
                }
                // With own == 1, Own itself also never repeats consecutively.
                if own == 1 {
                    assert_ne!(w[0], w[1], "own=1 repeat {:?}", w[0]);
                }
            }
            if lo {
                assert!(full.contains(&BorrowPick::Lower));
            }
            if hi {
                assert!(full.contains(&BorrowPick::Upper));
            }
        }
        // Two-candidate case (own=1, one neighbour): never three identical in a row.
        for (lo, hi) in [(true, false), (false, true)] {
            let seq = borrow_sequence(1, lo, hi, DEFAULT_SEED, 256);
            let full: Vec<BorrowPick> = std::iter::once(BorrowPick::Own).chain(seq).collect();
            assert!(
                full.windows(3).all(|w| !(w[0] == w[1] && w[1] == w[2])),
                "lo={lo} hi={hi}: 3 in a row"
            );
            let repeats = full.windows(2).filter(|w| w[0] == w[1]).count();
            // Steady-state repeat fraction for 1/4 repeat-once is 1/5 (= 0.20).
            assert!(
                repeats > 15 && repeats < 90,
                "lo={lo} hi={hi}: repeats={repeats}"
            );
        }
        // Different seeds produce different sequences.
        let a = borrow_sequence(2, true, true, 1, 32);
        let b = borrow_sequence(2, true, true, 42, 32);
        assert_ne!(a, b);
    }

    /// Independent oracle for `MAP` thresholds: piecewise-linear mapping of
    /// `0..=127` into `M + 1` buckets tiles `0..=127` without gaps or overlap,
    /// with high CC selecting member 0 and each threshold `t` as the inclusive
    /// lower edge of its upper bucket.
    #[test]
    fn map_ranges_tile_descending_from_closed_to_open() {
        let thresholds = [126.0, 120.0, 90.0, 60.0, 30.0, 8.0];
        let ranges = map_ranges(&thresholds);
        assert_eq!(ranges.len(), thresholds.len() + 1);
        for cc in 0..=127u8 {
            let hits: Vec<usize> = ranges
                .iter()
                .enumerate()
                .filter(|(_, r)| r.contains(&cc))
                .map(|(i, _)| i)
                .collect();
            let want = thresholds
                .iter()
                .position(|&t| f64::from(cc) >= t)
                .unwrap_or(thresholds.len());
            assert_eq!(hits, [want], "cc={cc}");
        }
        // Non-decreasing entries are dropped.
        assert_eq!(map_ranges(&[90.0, 90.0, 95.0, 30.0]).len(), 3);
    }

    /// Borrowing needs `S` and two main layers; with `H` the layer must have
    /// fewer than `semimax` takes; neighbours are the adjacent layers, the
    /// hard one above left out under `nohardsemi`.
    #[test]
    fn borrowing_reaches_the_adjacent_layers_of_small_main_layers() {
        let on = Pick {
            cycle: true,
            borrow: true,
            random: true,
        };
        let r = regions(b"ABCD");
        let few = vec![1usize; r.len()];
        let all = borrow_from(&r, &few, on, None, false);
        for (i, n) in all.iter().enumerate() {
            let want: Vec<usize> = (i.saturating_sub(1)..=(i + 1).min(r.len() - 1))
                .filter(|&j| j != i)
                .collect();
            assert_eq!(n, &want, "layer {i}");
        }
        let off = Pick {
            borrow: false,
            ..on
        };
        assert!(
            borrow_from(&r, &few, off, None, false)
                .iter()
                .all(Vec::is_empty)
        );
        // One main layer (tagged soft, main, hard).
        let one = regions(b"LSH");
        assert!(
            borrow_from(&one, &few[..3], on, None, false)
                .iter()
                .all(Vec::is_empty)
        );
        // At semimax takes a cycling layer keeps to its own; without H it borrows.
        let many = vec![SEMIMAX as usize; r.len()];
        assert!(
            borrow_from(&r, &many, on, None, false)
                .iter()
                .all(Vec::is_empty)
        );
        let first = Pick { cycle: false, ..on };
        assert_eq!(borrow_from(&r, &many, first, None, false), all);
        // `nohardsemi`: the layer under the hard one does not reach it.
        let hard = r.iter().position(|x| *x == Region::Hard).unwrap();
        let capped = borrow_from(&r, &few, on, None, true);
        assert!(!capped[hard - 1].contains(&hard));
        assert!(capped[hard].contains(&(hard - 1)));
    }

    #[test]
    fn vendor_lcg_uses_exact_u64_modular_arithmetic_and_non_repeating_takes() {
        // State 1_000 overflows u32 when multiplied by 5_108_197 (5_108_197_000 > u32::MAX);
        // verify exact 64-bit modular step.
        let want = ((5_108_197u64 * 1_000 + 7_033_231) % 15_485_863) as u32;
        assert_eq!(lcg_next(1_000), want);

        for n in 2..=7 {
            let seq = take_sequence(n, true, DEFAULT_SEED, 64);
            assert_eq!(seq[0], 0);
            assert!(seq.iter().all(|&t| t < n));
            assert!(
                seq.windows(2).all(|w| w[0] != w[1]),
                "n={n}: consecutive repeat in {seq:?}"
            );
            let order = take_order(n, true, DEFAULT_SEED);
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..n).collect::<Vec<_>>());
        }
        assert_ne!(take_sequence(5, true, 1, 16), take_sequence(5, true, 7, 16));
        assert_eq!(take_sequence(4, false, 1, 6), vec![0, 1, 2, 3, 0, 1]);

        assert_eq!(relay_velocity_scale(None, None), None);
        assert_eq!(relay_velocity_scale(Some(0.5), None), Some(0.5));
        assert_eq!(relay_velocity_scale(Some(0.5), Some(0.25)), Some(0.375));
        // Monotonic and continuous across `loss == 1.0` and `velloss == 1.0` (no jump > 1.0).
        let s_99 = relay_velocity_scale(Some(0.99), None).unwrap();
        let s_100 = relay_velocity_scale(Some(1.0), None).unwrap();
        let s_101 = relay_velocity_scale(Some(1.01), None).unwrap();
        assert!((s_99 - 0.01).abs() < 1e-6 && s_100 == 0.0 && s_101 == 0.0);
        let vs_100 = relay_velocity_scale(None, Some(1.0)).unwrap();
        let vs_101 = relay_velocity_scale(None, Some(1.01)).unwrap();
        assert!(vs_100 == 0.0 && vs_101 == 0.0);
        assert_eq!(relay_velocity(None, None), None);
        assert_eq!(relay_velocity(Some(0.5), None), Some(64));
        assert_eq!(relay_velocity(Some(0.5), Some(0.25)), Some(48));
    }
}
