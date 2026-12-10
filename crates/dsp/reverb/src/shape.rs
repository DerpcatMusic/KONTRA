//! Offline shaping of a convolution response before it plays: low and high
//! cuts for its early and late parts with a crossfade between them, and a
//! volume envelope. Every step is linear and time-invariant, so shaping the
//! response equals shaping the wet path. The filters are second-order
//! Butterworths run once forward; the crossfade is cos² over 50 ms.

/// Low and high cut Hz of the early and late parts, and where (a fraction
/// of the length) the late part takes over; `None` filters it all as late.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cuts {
    pub early: [f32; 2],
    pub late: [f32; 2],
    pub crossover: Option<f32>,
}

/// A low cut at or below this is open.
const OPEN_LOW_HZ: f32 = 20.0;

/// A bilinear Butterworth low- or high-pass over `x`; a low-pass above
/// 0.45 of the rate or a high-pass at or below 20 Hz (the open setting)
/// passes, as does a corner that is not a positive number.
fn butterworth(x: &mut [f32], rate: u32, hz: f32, high_pass: bool) {
    let w = hz / rate.max(1) as f32;
    if !w.is_finite() || w <= 0.0 || (!high_pass && w > 0.45) || (high_pass && hz <= OPEN_LOW_HZ) {
        return;
    }
    let k = (w * std::f32::consts::PI).tan();
    let k2 = k * k;
    let n = 1.0 / (std::f32::consts::SQRT_2 * k + 1.0 + k2);
    let b = if high_pass {
        [n, -2.0 * n, n]
    } else {
        [k2 * n, 2.0 * k2 * n, k2 * n]
    };
    let a = [
        -(2.0 * (k2 - 1.0) * n),
        -((1.0 - std::f32::consts::SQRT_2 * k + k2) * n),
    ];
    let (mut x1, mut x2, mut y1, mut y2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for v in x {
        let y = b[0] * *v + b[1] * x1 + b[2] * x2 + a[0] * y1 + a[1] * y2;
        (x2, x1, y2, y1) = (x1, *v, y1, y);
        *v = if y.abs() < 1e-20 { 0.0 } else { y };
    }
}

/// `x` through one part's `[low cut, high cut]`.
fn pass(x: &[f32], rate: u32, [low, high]: [f32; 2]) -> Vec<f32> {
    let mut y = x.to_vec();
    butterworth(&mut y, rate, high, false);
    butterworth(&mut y, rate, low, true);
    y
}

/// One channel through its early and late cuts.
#[must_use]
pub fn cut(x: &[f32], rate: u32, c: &Cuts) -> Vec<f32> {
    let Some(at) = c.crossover.filter(|_| c.early != c.late) else {
        return pass(x, rate, c.late);
    };
    let (early, late) = (pass(x, rate, c.early), pass(x, rate, c.late));
    let len = x.len();
    let at = ((len as f32 * at.clamp(0.0, 1.0)) + 0.5) as usize;
    // Early before the fade, late after it, cos² across 50 ms around `at`.
    let width = (rate as f32 * 0.05 + 0.5).floor().max(1.0);
    let start = at as f32 - width / 2.0;
    early
        .iter()
        .zip(&late)
        .enumerate()
        .map(|(n, (&e, &l))| {
            let k = n as f32 - start;
            if k < 0.0 {
                e
            } else if k >= width {
                l
            } else {
                let c = (k * std::f32::consts::FRAC_PI_2 / width).cos();
                c * c * e + (1.0 - c * c) * l
            }
        })
        .collect()
}

/// Where a response's early part ends, as a fraction of its length, as
/// measured natively: blocks of 2 ms and windows of 0.3 s over the energy
/// of the mono sum, and the split falls where the windows' spread (their
/// energies' second moment over the squared mean) settles below its mean
/// over the first 30 dB of decay. Not real-time: allocates.
#[must_use]
pub fn split(channels: [&[f32]; 2], rate: u32) -> f32 {
    let [l, r] = channels;
    let len = l.len().min(r.len());
    let sum: Vec<f32> = l.iter().zip(r).map(|(a, b)| a + b).collect();
    let mean = sum.iter().map(|&v| f64::from(v)).sum::<f64>() / len.max(1) as f64;
    let d: Vec<f64> = sum
        .iter()
        .map(|&v| ((f64::from(v) - mean) / 2.0).abs())
        .collect();
    // From a frame before the first sound to the last.
    let onset = d
        .iter()
        .position(|&v| v != 0.0)
        .map_or(0, |i| i.saturating_sub(1));
    let end = d
        .iter()
        .rposition(|&v| v != 0.0)
        .filter(|&i| i > 0)
        .unwrap_or(len);
    let y: Vec<f64> = d
        .get(onset..end)
        .unwrap_or_default()
        .iter()
        .map(|v| v * v)
        .collect();
    let span = y.len() as f64;
    let rate = f64::from(rate);
    let (hop, window) = (rate * 0.002, rate * 0.3);
    let (hop_n, window_n) = (hop as usize, window as usize);
    let scan = ((span - window) / hop).max(0.0) as usize;
    // Energy decay: what remains from each block on, over the whole.
    let mut decay: Vec<f64> = if y.len() < hop_n || hop_n == 0 {
        vec![y.iter().sum()]
    } else {
        let blocks = (((span - hop) / hop) as usize).max(1);
        y.chunks(hop_n)
            .take(blocks)
            .map(|b| b.iter().sum())
            .collect()
    };
    let mut rest = 0.0;
    for v in decay.iter_mut().rev() {
        rest += *v;
        *v = rest;
    }
    let whole = decay.first().copied().unwrap_or(0.0);
    let decay = |i: usize| {
        decay
            .get(i)
            .map_or(0.0, |v| if whole > 0.0 { v / whole } else { *v })
    };
    // Each window's energies' second moment over their squared mean.
    let mut sums = vec![(0.0, 0.0)];
    for v in &y {
        let (a, b) = sums.last().copied().unwrap_or_default();
        sums.push((a + v, b + v * v));
    }
    let moment = |from: usize, n: usize| {
        let at = |i: usize| sums.get(i).copied().unwrap_or_default();
        let ((a0, b0), (a1, b1)) = (at(from), at(from + n));
        let (s1, s2) = (a1 - a0, b1 - b0);
        let n = n as f64;
        if s1 > 0.0 {
            s2 / ((s1 / n).powi(2) * (n - 1.0).max(1.0))
        } else {
            0.0
        }
    };
    let stats: Vec<f64> = if y.len() < hop_n + window_n {
        vec![moment(0, y.len())]
    } else {
        let n = ((span - window) / hop - 1.0).max(0.0) as usize;
        (0..n).map(|k| moment(k * hop_n, window_n)).collect()
    };
    let stat = |i: usize| stats.get(i).copied().unwrap_or(0.0);
    let to = |floor: f64, from: usize| {
        (from..scan)
            .find(|&i| decay(i) <= floor)
            .unwrap_or(from.max(scan))
    };
    let i30 = to(1e-3, 0);
    let i60 = to(1e-6, i30);
    let mean = (0..i30).map(stat).sum::<f64>() / i30.max(1) as f64;
    let settled = (0..i60).find(|&i| stat(i) <= mean).unwrap_or(i60);
    // Back from -60 dB while the windows stay below the mean.
    let mut tail = i60;
    while tail > 0 && stat(tail) < mean {
        tail -= 1;
    }
    let block = |t: f64| (t * hop + 0.5) as usize;
    let at = if i30 < settled {
        if i30 < tail {
            (len / 2).saturating_sub(onset)
        } else {
            block(tail as f64)
        }
    } else if tail < i30 {
        block((tail + settled) as f64 / 2.0)
    } else {
        block(settled as f64)
    };
    (at + onset) as f32 / len.max(1) as f32
}

/// Scales `channels` by eight knots `[time fraction, dB]`, interpolated in
/// amplitude between neighbours in time; frames outside the knots keep
/// their level.
pub fn envelope(channels: [&mut [f32]; 2], knots: [[f32; 2]; 8]) {
    let mut knots = knots.map(|[x, db]| (x.clamp(0.0, 1.0), 10f32.powf(db / 20.0)));
    knots.sort_by(|a, b| a.0.total_cmp(&b.0));
    for channel in channels {
        let len = channel.len();
        let at = |x: f32| ((len as f32 * x) + 0.5) as usize;
        for pair in knots.windows(2) {
            let [(x0, g0), (x1, g1)] =
                [pair.first(), pair.last()].map(|k| k.copied().unwrap_or((0.0, 1.0)));
            let (start, end) = (at(x0), at(x1));
            let span = (end.max(start + 1) - start) as f32;
            for (k, v) in channel
                .iter_mut()
                .take(end.min(len))
                .skip(start)
                .enumerate()
            {
                *v *= g0 + (g1 - g0) * k as f32 / span;
            }
        }
    }
}

/// Taps either side of an output frame, counted at the lower rate.
const HALF: usize = 32;
/// Kernel phases per input frame; a tap reads between two of them.
const PHASES: usize = 512;
/// The passband edge as a share of the lower Nyquist.
const CUTOFF: f64 = 0.97;
/// Kaiser β: stopband about 80 dB down.
const BETA: f64 = 8.0;
/// The most phases a rational ratio may need for its exact polyphase
/// filter (44.1 to 48 kHz needs 160); past it, the tabled kernel.
const MOST_PHASES: usize = 4096;

/// `c` at rate `from` to rate `to`, at most `max` frames, through a
/// Kaiser-windowed sinc that passes up to [`CUTOFF`] of the lower Nyquist.
/// Not real-time: allocates.
#[must_use]
pub fn resample(c: &[f32], from: u32, to: u32, max: usize) -> Vec<f32> {
    if from == to || from == 0 || to == 0 {
        return c.iter().copied().take(max).collect();
    }
    // Input frames per output frame; the cutoff follows the lower rate.
    let ratio = f64::from(from) / f64::from(to);
    let scale = ratio.recip().min(1.0);
    let band = CUTOFF * scale;
    let width = HALF as f64 / scale;
    let den = crate::resample::i0(BETA);
    let kernel = |t: f64| {
        let u = t.abs() / width;
        if u >= 1.0 {
            return 0.0;
        }
        let x = std::f64::consts::PI * band * t;
        let sinc = if t == 0.0 { 1.0 } else { x.sin() / x };
        band * sinc * crate::resample::i0(BETA * (1.0 - u * u).sqrt()) / den
    };
    let frames = ((c.len() as f64 / ratio) as usize).min(max);
    let g = gcd(from, to);
    let (up, down) = ((to / g) as usize, (from / g) as usize);
    if up <= MOST_PHASES {
        // Output n sits `(n·down mod up)/up` past input `n·down div up`: one
        // exact row of taps per phase, each output a single dot.
        let reach = width.ceil() as usize;
        let len = 2 * reach + 1;
        let rows: Vec<f32> = (0..up)
            .flat_map(|p| {
                let frac = p as f64 / up as f64;
                (0..len).map(move |j| kernel(frac + reach as f64 - j as f64) as f32)
            })
            .collect();
        let mut padded = vec![0.0; c.len() + len];
        if let Some(s) = padded.get_mut(reach..reach + c.len()) {
            s.copy_from_slice(c);
        }
        return (0..frames)
            .map(|n| {
                let (i, p) = (n * down / up, n * down % up);
                let (Some(w), Some(k)) = (padded.get(i..i + len), rows.get(p * len..(p + 1) * len))
                else {
                    return 0.0;
                };
                crate::convolver::dot(w, k)
            })
            .collect();
    }
    let table: Vec<f64> = (0..=(width * PHASES as f64).ceil() as usize + 1)
        .map(|k| kernel(k as f64 / PHASES as f64))
        .collect();
    let tap = |t: f64| {
        let p = t * PHASES as f64;
        let k = p as usize;
        let f = p - k as f64;
        let a = table.get(k).copied().unwrap_or(0.0);
        let b = table.get(k + 1).copied().unwrap_or(0.0);
        a + (b - a) * f
    };
    (0..frames)
        .map(|n| {
            let x = n as f64 * ratio;
            let lo = (x - width).ceil().max(0.0) as usize;
            let hi = ((x + width).floor() as usize).min(c.len().saturating_sub(1));
            c.get(lo..=hi).map_or(0.0, |s| {
                s.iter()
                    .zip(lo..)
                    .map(|(&v, i)| f64::from(v) * tap((x - i as f64).abs()))
                    .sum::<f64>()
            }) as f32
        })
        .collect()
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// `x` at `ratio` times its length, pitch kept: Hann grains of 1024 frames
/// read at `1/ratio` of where they are written, overlap-added every 256 and
/// divided by the windows' sum. A response's tail is noise, so grains need
/// no alignment. Not real-time: allocates.
#[must_use]
pub fn stretch(x: &[f32], ratio: f32) -> Vec<f32> {
    const GRAIN: usize = 1024;
    const HOP: usize = 256;
    if ratio <= 0.0 || ratio.is_nan() || ratio == 1.0 || x.is_empty() {
        return x.to_vec();
    }
    let len = (x.len() as f64 * f64::from(ratio)).round() as usize;
    let window: Vec<f32> = (0..GRAIN)
        .map(|i| {
            let t = (i as f32 + 0.5) / GRAIN as f32;
            0.5 - 0.5 * (std::f32::consts::TAU * t).cos()
        })
        .collect();
    let mut out = vec![0.0f32; len];
    let mut sum = vec![0.0f32; len];
    let mut at = 0usize;
    while at < len + GRAIN {
        // The grain written from `at − GRAIN/2` reads around `at / ratio`.
        let centre = (at as f64 / f64::from(ratio)) as i64;
        for (i, w) in window.iter().enumerate() {
            let o = at as i64 + i as i64 - (GRAIN / 2) as i64;
            let r = centre + i as i64 - (GRAIN / 2) as i64;
            let (Ok(o), Ok(r)) = (usize::try_from(o), usize::try_from(r)) else {
                continue;
            };
            if let (Some(d), Some(s), Some(&v)) = (out.get_mut(o), sum.get_mut(o), x.get(r)) {
                *d += w * v;
                *s += w;
            }
        }
        at += HOP;
    }
    for (d, s) in out.iter_mut().zip(&sum) {
        if *s > 1e-6 {
            *d /= s;
        }
    }
    out
}

/// Early/Late reflection crossover boundary (`IRC_ER_LR_BOUNDARY`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ErLrBoundary {
    /// Automatically estimate the ER/LR boundary via energy moment [`split`].
    #[default]
    Auto,
    /// Explicit normalized fraction of the IR length (`0.0..=1.0`).
    Fraction(f32),
    /// Explicit time offset from the start of the IR in milliseconds.
    Ms(f32),
}

/// Resolves an [`ErLrBoundary`] into a normalized `0.0..=1.0` split fraction.
#[must_use]
pub fn resolve_boundary(channels: [&[f32]; 2], rate: u32, boundary: ErLrBoundary) -> f32 {
    match boundary {
        ErLrBoundary::Auto => split(channels, rate),
        ErLrBoundary::Fraction(f) => f.clamp(0.0, 1.0),
        ErLrBoundary::Ms(ms) => {
            let len = channels[0].len().max(channels[1].len()).max(1) as f32;
            let frames = ms.max(0.0) * 0.001 * rate.max(1) as f32;
            (frames / len).clamp(0.0, 1.0)
        }
    }
}

/// Filters `x` with separate early `[low_hz, high_hz]` and late `[low_hz, high_hz]`
/// cuts across an explicit boundary fraction (`None` applies `late` globally).
#[must_use]
pub fn cut_with_boundary(
    x: &[f32],
    rate: u32,
    early: [f32; 2],
    late: [f32; 2],
    boundary: Option<f32>,
) -> Vec<f32> {
    cut(
        x,
        rate,
        &Cuts {
            early,
            late,
            crossover: boundary.map(|b| b.clamp(0.0, 1.0)),
        },
    )
}

/// Resamples `c` by `S.Rate` factor `srate` (`0.1..=4.0`; `< 1.0` lowers rate / lengthens,
/// `> 1.0` raises rate / shortens) using Kaiser-windowed sinc anti-aliasing. Not RT-safe.
#[must_use]
pub fn resample_ratio(c: &[f32], srate: f32, max: usize) -> Vec<f32> {
    if (srate - 1.0).abs() < 1e-4 || !srate.is_finite() || srate <= 0.0 {
        return c.iter().copied().take(max).collect();
    }
    const BASE: f32 = 10_000.0;
    let from = (BASE * srate.clamp(0.1, 4.0)).round().max(100.0) as u32;
    resample(c, from, BASE as u32, max)
}

/// Parametric IR amplitude envelope (`attack/hold/decay`, fade-in/out, optional 8-knot dB curve).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IrEnvelope {
    /// Linear ramp-in time in milliseconds (`0.0` = instant).
    pub attack_ms: f32,
    /// Full-level hold plateau after attack, in milliseconds (`0.0` = none).
    pub hold_ms: f32,
    /// Exponential decay time to -60 dB after hold, in milliseconds (`0.0` = infinite/off).
    pub decay_ms: f32,
    /// Cosine fade-in window in milliseconds (`0.0` = none).
    pub fade_in_ms: f32,
    /// Cosine fade-out window at the end of the IR in milliseconds (`0.0` = none).
    pub fade_out_ms: f32,
    /// Optional 8-knot `[fraction, dB]` amplitude envelope applied after AHDSR.
    pub knots: Option<[[f32; 2]; 8]>,
}

impl Default for IrEnvelope {
    fn default() -> Self {
        Self {
            attack_ms: 0.0,
            hold_ms: 0.0,
            decay_ms: 0.0,
            fade_in_ms: 0.0,
            fade_out_ms: 0.0,
            knots: None,
        }
    }
}

/// Applies [`IrEnvelope`] in place to stereo IR buffers at `rate` Hz.
pub fn apply_envelope(channels: [&mut [f32]; 2], rate: u32, env: &IrEnvelope) {
    let rate_f = rate.max(1) as f32;
    let att_n = (env.attack_ms.max(0.0) * 0.001 * rate_f).round() as usize;
    let hold_n = (env.hold_ms.max(0.0) * 0.001 * rate_f).round() as usize;
    let decay_n = (env.decay_ms.max(0.0) * 0.001 * rate_f).max(0.0);
    let fi_n = (env.fade_in_ms.max(0.0) * 0.001 * rate_f).round() as usize;
    let fo_n = (env.fade_out_ms.max(0.0) * 0.001 * rate_f).round() as usize;
    let decay_rate = if decay_n > 1.0 {
        (-6.907_755_4_f32) / decay_n
    } else {
        0.0
    };

    let [c0, c1] = channels;
    for ch in [c0 as &mut [f32], c1 as &mut [f32]] {
        let len = ch.len();
        for (i, sample) in ch.iter_mut().enumerate() {
            let mut g = 1.0f32;
            if att_n > 0 && i < att_n {
                g *= (i as f32 + 1.0) / att_n as f32;
            } else if decay_rate < 0.0 && i >= att_n + hold_n {
                let t = (i - (att_n + hold_n)) as f32;
                g *= (decay_rate * t).exp();
            }
            if fi_n > 0 && i < fi_n {
                let t = (i as f32 / fi_n as f32) * std::f32::consts::FRAC_PI_2;
                let s = t.sin();
                g *= s * s;
            }
            if fo_n > 0 && i >= len.saturating_sub(fo_n) {
                let rem = len.saturating_sub(i);
                let t = (rem as f32 / fo_n as f32) * std::f32::consts::FRAC_PI_2;
                let s = t.sin();
                g *= s * s;
            }
            *sample *= g;
        }
    }
    if let Some(knots) = env.knots {
        envelope([c0, c1], knots);
    }
}

/// Complete offline IR shaping specification (`S.Rate`, `IRC_ER_LR_BOUNDARY`, cuts, envelope, time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IrShapeParams {
    /// Sample-rate scaling (`S.Rate`, `1.0` = native).
    pub srate: f32,
    /// ER/LR crossover boundary.
    pub boundary: ErLrBoundary,
    /// Early `[low_cut_hz, high_cut_hz]`.
    pub early_cuts: [f32; 2],
    /// Late `[low_cut_hz, high_cut_hz]`.
    pub late_cuts: [f32; 2],
    /// IR amplitude envelope.
    pub envelope: IrEnvelope,
    /// Optional pre-delay in milliseconds (`0.0` = none).
    pub predelay_ms: f32,
    /// Time-stretch factor (`1.0` = unity).
    pub stretch: f32,
    /// Reverse the IR before playback.
    pub reverse: bool,
}

impl Default for IrShapeParams {
    fn default() -> Self {
        Self {
            srate: 1.0,
            boundary: ErLrBoundary::Auto,
            early_cuts: [20.0, 20_000.0],
            late_cuts: [20.0, 20_000.0],
            envelope: IrEnvelope::default(),
            predelay_ms: 0.0,
            stretch: 1.0,
            reverse: false,
        }
    }
}

/// Applies `S.Rate`, time stretch, reverse, ER/LR boundary filtering, envelope, and pre-delay
/// to a stereo IR offline. Not RT-safe.
#[must_use]
pub fn shape_stereo_ir(
    left: &[f32],
    right: &[f32],
    rate: u32,
    params: &IrShapeParams,
    max_frames: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut l = resample_ratio(left, params.srate, max_frames);
    let mut r = resample_ratio(right, params.srate, max_frames);
    if (params.stretch - 1.0).abs() > 1e-4 && params.stretch > 0.0 {
        l = stretch(&l, params.stretch);
        r = stretch(&r, params.stretch);
    }
    if params.reverse {
        l.reverse();
        r.reverse();
    }
    let frac = resolve_boundary([&l, &r], rate, params.boundary);
    l = cut_with_boundary(&l, rate, params.early_cuts, params.late_cuts, Some(frac));
    r = cut_with_boundary(&r, rate, params.early_cuts, params.late_cuts, Some(frac));
    apply_envelope([&mut l, &mut r], rate, &params.envelope);

    let pre = (params.predelay_ms.max(0.0) * 0.001 * rate.max(1) as f32).round() as usize;
    if pre > 0 {
        let mut pl = vec![0.0; (pre + l.len()).min(max_frames)];
        let mut pr = vec![0.0; (pre + r.len()).min(max_frames)];
        let copy_l = l.len().min(pl.len().saturating_sub(pre));
        let copy_r = r.len().min(pr.len().saturating_sub(pre));
        if let (Some(dst), Some(src)) = (pl.get_mut(pre..pre + copy_l), l.get(..copy_l)) {
            dst.copy_from_slice(src);
        }
        if let (Some(dst), Some(src)) = (pr.get_mut(pre..pre + copy_r), r.get(..copy_r)) {
            dst.copy_from_slice(src);
        }
        return (pl, pr);
    }
    l.truncate(max_frames);
    r.truncate(max_frames);
    (l, r)
}

#[cfg(test)]
mod stretch_tests {
    /// A decaying low-passed noise: a reverb tail.
    fn tail() -> Vec<f32> {
        let (mut seed, mut lp) = (1u32, 0.0f32);
        (0..96_000)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let white = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                lp += 0.1 * (white - lp);
                lp * (-(i as f32) / 24_000.0).exp()
            })
            .collect()
    }

    /// Frames until 90 % of the energy, and zero crossings per frame.
    fn measure(x: &[f32]) -> (f32, f32) {
        let total: f32 = x.iter().map(|v| v * v).sum();
        let mut sum = 0.0;
        let reach = x
            .iter()
            .position(|v| {
                sum += v * v;
                sum > 0.9 * total
            })
            .unwrap_or(x.len());
        let crossings = x
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        (reach as f32, crossings as f32 / x.len() as f32)
    }

    #[test]
    fn a_stretch_scales_the_decay_and_keeps_the_pitch() {
        let x = tail();
        let y = super::stretch(&x, 0.619);
        assert_eq!(y.len(), 59_424);
        let ((r0, z0), (r1, z1)) = (measure(&x), measure(&y));
        assert!((r1 / r0 / 0.619 - 1.0).abs() < 0.1, "decay {r0} -> {r1}");
        assert!((z1 / z0 - 1.0).abs() < 0.15, "crossings {z0} -> {z1}");
    }

    #[test]
    fn srate_er_lr_boundary_and_envelope_shape_ir_accurately() {
        let mut ir = vec![0.0f32; 4800];
        ir[0] = 1.0;
        ir[2400] = 0.5;
        // S.Rate = 0.5 lengthens IR 2x with Kaiser-sinc anti-aliasing.
        let down = super::resample_ratio(&ir, 0.5, 20_000);
        assert!(
            down.len() >= 9500 && down.len() <= 9650,
            "len={}",
            down.len()
        );

        // Explicit boundary in ms vs fraction.
        let frac = super::resolve_boundary([&ir, &ir], 48_000, super::ErLrBoundary::Ms(50.0));
        assert!((frac - 0.5).abs() < 0.01, "frac={frac}");

        // Envelope shapes attack, decay, and fade-out cleanly.
        let mut l = vec![1.0f32; 4800];
        let mut r = vec![1.0f32; 4800];
        super::apply_envelope(
            [&mut l, &mut r],
            48_000,
            &super::IrEnvelope {
                attack_ms: 10.0,
                hold_ms: 10.0,
                decay_ms: 50.0,
                fade_in_ms: 0.0,
                fade_out_ms: 5.0,
                knots: None,
            },
        );
        assert!(l[0] < 0.01);
        assert!((l[600] - 1.0).abs() < 1e-4);
        assert!(l[3360] < 0.01); // 50 ms decay past 20 ms att+hold -> -60 dB (0.001)
        assert!(l[4799] < 1e-4);
    }
}
