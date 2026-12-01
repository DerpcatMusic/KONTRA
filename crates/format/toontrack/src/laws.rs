//! Load-time maths of a pad (axiom A2: the engine plays plain zones).
//! Each law records the reading we chose where Toontrack's is not measured
//! (`docs/specs/toontrack-format.md`, Translator laws).

use std::ops::RangeInclusive;

/// The layers kept under a layer limit: `limit` indices of `0..n`, evenly
/// spaced by loudness rank, always keeping the softest and the loudest.
/// Reading: `laylim`/`laylims` first value caps the velocity layers played.
// verify vs RE facts: laylim meaning.
#[must_use]
pub fn pick_layers(n: usize, limit: Option<u32>) -> Vec<usize> {
    let keep = limit.map_or(n, |l| usize::try_from(l).unwrap_or(n).clamp(1, n.max(1)));
    if keep >= n || n == 0 {
        return (0..n).collect();
    }
    if keep == 1 {
        return vec![n - 1];
    }
    let mut out: Vec<usize> = (0..keep)
        .map(|i| (i * (n - 1) + (keep - 1) / 2) / (keep - 1))
        .collect();
    out.dedup();
    out
}

/// Velocity 1..=127 through the pad's curve (`curve { i x y }`: input `x`
/// to output `y`, both 0..=1, linear between points); no curve: as played.
// verify vs RE facts: curve point meaning.
#[must_use]
pub fn curved(velocity: u8, curve: Option<&[(f64, f64)]>) -> f64 {
    let x = f64::from(velocity) / 127.0;
    let Some(points) = curve.filter(|p| p.len() >= 2) else {
        return x;
    };
    let mut prev = (0.0, 0.0);
    for &(px, py) in points {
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

/// The knee when a pad sets none: layers spread over velocities 20..=127.
pub const KNEE: (f64, f64) = (20.0, 127.0);

/// A pad's knee `(low, high)` as velocities. `softlev` (default 1) moves
/// the low edge: L' = round((H+1)·t/(1+t)), t = L/(H−L+1) − ln(softlev)/10,
/// so softlev 1 leaves L.
// verify vs RE facts: the log base of softlev.
#[must_use]
pub fn knee(low: Option<f64>, high: Option<f64>, softlev: Option<f64>) -> (u8, u8) {
    let high = high.unwrap_or(KNEE.1).clamp(1.0, 127.0);
    let mut low = low.unwrap_or(KNEE.0).clamp(0.0, high - 1.0);
    if let Some(s) = softlev.filter(|s| *s > 0.0 && (*s - 1.0).abs() > f64::EPSILON) {
        let t = low / (high - low + 1.0) - s.ln() / 10.0;
        if t > -1.0 {
            low = ((high + 1.0) * t / (1.0 + t))
                .round()
                .clamp(0.0, high - 1.0);
        }
    }
    (low as u8, high as u8)
}

/// The layer (0 softest) each velocity 0..=127 plays, for `layers` layers
/// over `knee`. Layer k covers L+⌊k·w⌋ ..= L+⌊(k+1)·w − 0.005⌋, w = (H−L)/N,
/// filled in order so a louder layer takes a shared edge. Velocities below
/// the knee play the softest layer; above the last edge, the loudest.
// verify vs RE facts: which layers sit below the knee (here none).
#[must_use]
pub fn layer_table(layers: usize, (low, high): (u8, u8)) -> [usize; 128] {
    let mut table = [0usize; 128];
    if layers == 0 {
        return table;
    }
    let (l, h) = (f64::from(low), f64::from(high));
    let w = (h - l) / layers as f64;
    let mut last = usize::from(low);
    for k in 0..layers {
        let start = (l + (k as f64 * w).floor()) as usize;
        let end = (l + ((k + 1) as f64 * w - 0.005).floor()) as usize;
        for v in table.iter_mut().take(end.min(127) + 1).skip(start) {
            *v = k;
        }
        last = last.max(end);
    }
    for v in table.iter_mut().skip(last + 1) {
        *v = layers - 1;
    }
    table
}

/// The velocity range of each of `layers` layers (softest first): velocity
/// 1..=127 through the pad's curve, then [`layer_table`]. A layer no
/// velocity reaches gets `None`.
#[must_use]
pub fn velocity_ranges(
    layers: usize,
    knee: (u8, u8),
    curve: Option<&[(f64, f64)]>,
) -> Vec<Option<RangeInclusive<u8>>> {
    let table = layer_table(layers, knee);
    let mut out: Vec<Option<RangeInclusive<u8>>> = vec![None; layers];
    for v in 1..=127u8 {
        let shaped = (curved(v, curve) * 127.0).round().clamp(0.0, 127.0) as usize;
        let layer = table.get(shaped).copied().unwrap_or(0);
        if let Some(slot) = out.get_mut(layer) {
            *slot = Some(slot.clone().map_or(v..=v, |r| *r.start()..=v));
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_limit_keeps_the_extremes_and_spreads_the_rest() {
        for n in 1..=20usize {
            for limit in 1..=24u32 {
                let got = pick_layers(n, Some(limit));
                let want = (limit as usize).min(n);
                assert_eq!(got.len(), want, "n {n} limit {limit}");
                assert!(got.windows(2).all(|w| w[0] < w[1]));
                assert_eq!(got.last(), Some(&(n - 1)));
                if want > 1 {
                    assert_eq!(got.first(), Some(&0));
                }
            }
        }
        assert_eq!(pick_layers(5, None), [0, 1, 2, 3, 4]);
    }

    fn widths(r: &[Option<RangeInclusive<u8>>]) -> Vec<(u8, u8)> {
        r.iter()
            .map(|r| r.clone().map_or((0, 0), |r| (*r.start(), *r.end())))
            .collect()
    }

    /// The default knee over six layers, by hand: w = 107/6; starts
    /// 20, 37, 55, 73, 91, 109; the softest also takes 1..20.
    #[test]
    fn six_layers_over_the_default_knee() {
        let r = velocity_ranges(6, knee(None, None, None), None);
        assert_eq!(
            widths(&r),
            [(1, 36), (37, 54), (55, 72), (73, 90), (91, 108), (109, 127)]
        );
        // An integral width: w = 25 over 27..=127.
        let r = velocity_ranges(4, (27, 127), None);
        assert_eq!(widths(&r), [(1, 51), (52, 76), (77, 101), (102, 127)]);
    }

    /// For any layer count and knee, ranges tile 1..=127 in layer order.
    #[test]
    fn velocity_ranges_tile_the_velocity_axis_in_layer_order() {
        for n in 1..=24 {
            for (lo, hi) in [(0, 127), (20, 127), (60, 100), (1, 2)] {
                let r: Vec<_> = velocity_ranges(n, (lo, hi), None)
                    .into_iter()
                    .flatten()
                    .collect();
                assert_eq!(*r[0].start(), 1);
                assert_eq!(*r.last().unwrap().end(), 127);
                assert!(r.windows(2).all(|w| *w[0].end() + 1 == *w[1].start()));
            }
        }
    }

    #[test]
    fn softlev_one_leaves_the_knee_and_more_lowers_it() {
        assert_eq!(knee(Some(20.0), Some(127.0), Some(1.0)), (20, 127));
        let (low, _) = knee(Some(20.0), Some(127.0), Some(4.0));
        assert!(low < 20, "{low}");
    }

    #[test]
    fn a_curve_moves_layer_edges_the_way_it_bends() {
        let flat = velocity_ranges(2, KNEE_U8, None);
        // A curve that holds velocity low keeps the soft layer longer.
        let soft = [(0.5, 0.1), (1.0, 1.0)];
        let bent = velocity_ranges(2, KNEE_U8, Some(&soft));
        let edge = |r: &[Option<RangeInclusive<u8>>]| *r[0].clone().unwrap().end();
        assert!(edge(&bent) > edge(&flat));
        assert_eq!(curved(127, Some(&soft)), 1.0);
        assert_eq!(curved(0, Some(&soft)), 0.0);
    }

    const KNEE_U8: (u8, u8) = (20, 127);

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
}
