//! WSOLA restart-shift search (Verhelst & Roelands 1993): picks the shift
//! within `±radius` whose first [`SPAN`] mono-sum frames best correlate with
//! the other head's continuation.

pub(crate) const SPAN: usize = 128;
pub(crate) const RADIUS: usize = 192;
pub(crate) const MIN_RADIUS: usize = 8;
pub(crate) const CANDIDATES: usize = SPAN + 2 * RADIUS;

const STRIDE: usize = 2;
const TAPS: usize = SPAN / STRIDE;
const LANE: usize = CANDIDATES / STRIDE;
const COARSE: isize = 4;
const MARGIN: f32 = 1e-3;
const SILENT: f32 = 1e-10;

pub(crate) struct Template {
    taps: [f32; TAPS],
    energy: f32,
    frames: [f32; SPAN],
    frames_energy: f32,
}

impl Template {
    pub(crate) fn new(sums: &[f32]) -> Option<Self> {
        let frames: [f32; SPAN] = sums.get(..SPAN)?.try_into().ok()?;
        let mut taps = [0.0; TAPS];
        for (t, &x) in taps.iter_mut().zip(frames.iter().step_by(STRIDE)) {
            *t = x;
        }
        let (energy, frames_energy) = (dot(&taps, &taps), dot(&frames, &frames));
        (energy > SILENT).then_some(Self {
            taps,
            energy,
            frames,
            frames_energy,
        })
    }
}

/// Best shift in `-radius..=radius` for candidates `sums` (`SPAN + 2*radius`,
/// nominal at `sums[radius]`), verified at every frame against nominal.
pub(crate) fn best_shift(template: &Template, sums: &[f32], radius: usize) -> isize {
    if radius > RADIUS {
        return 0;
    }
    let (mut even, mut odd) = ([0.0f32; LANE], [0.0f32; LANE]);
    let (pairs, _) = sums.as_chunks::<STRIDE>();
    let pairs = pairs.get(..LANE).unwrap_or(pairs);
    for ((e, o), &[a, b]) in even.iter_mut().zip(odd.iter_mut()).zip(pairs) {
        (*e, *o) = (a, b);
    }
    let lanes = [
        even.get(..pairs.len()).unwrap_or_default(),
        odd.get(..pairs.len()).unwrap_or_default(),
    ];
    let reach = isize::try_from(radius).unwrap_or(0);
    let score = |shift: isize| -> Option<f32> {
        let start = usize::try_from(reach + shift).ok()?;
        let win = lanes
            .get(start % STRIDE)?
            .get(start / STRIDE..start / STRIDE + TAPS)?;
        norm_corr(&template.taps, template.energy, win)
    };
    let (mut best, mut best_score) = (0, score(0).unwrap_or(f32::NEG_INFINITY));
    let mut consider = |shift: isize, best: &mut isize| {
        if shift.abs() <= reach
            && let Some(s) = score(shift)
            && s > best_score + MARGIN
        {
            (*best, best_score) = (shift, s);
        }
    };
    for k in (COARSE..=reach).step_by(COARSE as usize) {
        consider(k, &mut best);
        consider(-k, &mut best);
    }
    let coarse = best;
    for d in 1..COARSE {
        consider(coarse + d, &mut best);
        consider(coarse - d, &mut best);
    }
    if best == 0 {
        return 0;
    }
    // Stride-2 aliases near Fs/4; keep the shift only if every frame agrees.
    let full = |shift: isize| -> Option<f32> {
        let start = usize::try_from(reach + shift).ok()?;
        norm_corr(
            &template.frames,
            template.frames_energy,
            sums.get(start..start + SPAN)?,
        )
    };
    let nominal = full(0).unwrap_or(f32::NEG_INFINITY);
    if full(best).is_some_and(|s| s > nominal + MARGIN) {
        best
    } else {
        0
    }
}

#[inline]
fn norm_corr(a: &[f32], ea: f32, b: &[f32]) -> Option<f32> {
    let eb = dot(b, b);
    (eb > SILENT).then(|| dot(a, b) / (ea * eb).sqrt())
}

#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0.0f32; 16];
    let ((a, _), (b, _)) = (a.as_chunks::<16>(), b.as_chunks::<16>());
    for (x, y) in a.iter().zip(b) {
        for ((s, x), y) in acc.iter_mut().zip(x).zip(y) {
            *s += x * y;
        }
    }
    acc.iter().sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frames: usize, period: f32, phase: f32) -> Vec<f32> {
        (0..frames)
            .map(|i| (std::f32::consts::TAU * (i as f32 + phase) / period).sin())
            .collect()
    }

    /// Smoothed noise from `seed` at `gain`.
    fn noise(frames: usize, seed: u32, gain: f32) -> Vec<f32> {
        let (mut x, mut smooth) = (seed, 0.0f32);
        (0..frames)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                smooth += ((x >> 8) as f32 / 16_777_216.0 - 0.5 - smooth) * 0.3;
                gain * smooth
            })
            .collect()
    }

    #[test]
    fn a_restart_moves_to_meet_the_other_head_in_phase() {
        let radius = 150;
        // The other head plays the period-100 sine from phase 0; the nominal
        // restart is 37 frames along it, so 37 frames back (or 63 on) meets it.
        let template = Template::new(&sine(SPAN, 100.0, 0.0)).unwrap();
        let candidates = sine(SPAN + 2 * radius, 100.0, 37.0 - radius as f32);
        let shift = best_shift(&template, &candidates, radius);
        assert_eq!((shift + 37).rem_euclid(100), 0, "shift {shift}");
        assert!(shift.abs() <= 63, "the nearest match: {shift}");
    }

    #[test]
    fn a_match_already_in_phase_stays_where_it_is() {
        let radius = 64;
        let template = Template::new(&sine(SPAN, 48.0, 5.0)).unwrap();
        let candidates = sine(SPAN + 2 * radius, 48.0, 5.0 - radius as f32);
        assert_eq!(best_shift(&template, &candidates, radius), 0);
    }

    #[test]
    fn silence_matches_nothing_and_keeps_the_nominal_restart() {
        assert!(Template::new(&[0.0; SPAN]).is_none());
        let template = Template::new(&sine(SPAN, 64.0, 0.0)).unwrap();
        assert_eq!(best_shift(&template, &[0.0; SPAN + 64], 32), 0);
        // Too few candidate frames for any shift: none is taken.
        assert_eq!(best_shift(&template, &sine(SPAN / 2, 64.0, 9.0), 32), 0);
    }

    /// Normalised correlation of `a` and `b` at every frame.
    fn correlation(a: &[f32], b: &[f32]) -> f32 {
        let ab: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
        let aa: f32 = a.iter().map(|x| x * x).sum();
        let bb: f32 = b.iter().map(|x| x * x).sum();
        ab / (aa * bb).sqrt()
    }

    #[test]
    fn a_shift_never_meets_the_other_head_worse_than_the_nominal_restart() {
        // A tone near a quarter of the rate aliases in the search's every
        // second frame. Read alone, the search took shifts that met the other
        // head near antiphase (-0.76 where the nominal restart gave 0.99).
        let radius = 96;
        for (low, high, gain) in [(60.0, 4.0, 3.0), (100.0, 4.0, 3.0), (400.0, 4.0, 3.0)]
            .into_iter()
            .chain([(100.0, 3.8, 1.0), (180.0, 4.2, 1.0), (400.0, 4.4, 3.0)])
        {
            for step in 0..24 {
                let offset = step as f32 * 0.37;
                let tone = |n: usize, phase: f32| {
                    let x = n as f32 + phase;
                    (std::f32::consts::TAU * x / low).sin()
                        + gain * (std::f32::consts::TAU * x / high).sin()
                };
                let other: Vec<f32> = (0..SPAN).map(|n| tone(n, 0.0)).collect();
                let candidates: Vec<f32> = (0..SPAN + 2 * radius)
                    .map(|n| tone(n, offset - radius as f32))
                    .collect();
                let shift = best_shift(&Template::new(&other).unwrap(), &candidates, radius);
                let at = (radius as isize + shift) as usize;
                let moved = correlation(&other, &candidates[at..at + SPAN]);
                let nominal = correlation(&other, &candidates[radius..radius + SPAN]);
                assert!(
                    moved >= nominal,
                    "{low}+{high} at {offset}: shift {shift} meets at {moved:.3}, the nominal at {nominal:.3}"
                );
            }
        }
    }

    #[test]
    fn a_quiet_exact_match_beats_louder_chance_matches() {
        // The score is normalised by each window's own energy: a copy of the
        // template at a quarter of its level, among noise four times louder,
        // matches exactly and wins.
        let (radius, shift) = (96, 24);
        let original = noise(SPAN, 7, 1.0);
        let template = Template::new(&original).unwrap();
        let mut candidates = noise(SPAN + 2 * radius, 99, 4.0);
        let at = radius + shift;
        for (c, t) in candidates[at..at + SPAN].iter_mut().zip(&original) {
            *c = 0.25 * t;
        }
        assert_eq!(best_shift(&template, &candidates, radius), shift as isize);
    }
}
