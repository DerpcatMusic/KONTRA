//! Where a stretching voice's head restarts: the waveform-similarity
//! overlap-add search (WSOLA, Verhelst and Roelands 1993). A head that
//! restarts at the cursor meets the other head's waveform at an arbitrary
//! phase, and their crossfade dips wherever the two cancel. The restart moves
//! instead, by up to a search radius, to where its first frames best match
//! the other head's next ones: the largest normalised cross-correlation of
//! their mono sums.

/// Output frames of the other head's continuation a restart is matched to.
pub(crate) const SPAN: usize = 128;
/// The farthest a restart moves, output frames either side: 4 ms at 48 kHz,
/// a whole period of any tone down to 125 Hz. The voice's read window
/// narrows it as the pitch rises (188 frames at the recorded pitch, 56 an
/// octave up).
pub(crate) const RADIUS: usize = 192;
/// Under this radius (a steep upward pitch leaves no room in the read
/// window) the head restarts where the cursor is.
pub(crate) const MIN_RADIUS: usize = 8;
/// The candidate frames of the widest search.
pub(crate) const CANDIDATES: usize = SPAN + 2 * RADIUS;
/// The match reads every second frame of [`SPAN`].
const STRIDE: usize = 2;
const TAPS: usize = SPAN / STRIDE;
/// The candidate frames of one parity.
const LANE: usize = CANDIDATES / STRIDE;
/// The search tries every fourth shift, then the shifts around the best.
const COARSE: isize = 4;
/// A shift must match this much better than the best so far, so a stretch
/// with nothing to align (a flat or perfectly periodic stretch) keeps its
/// nominal restart.
const MARGIN: f32 = 1e-3;
/// Template or candidate energy below this is silence: nothing to match.
const SILENT: f32 = 1e-10;

/// The other head's continuation as the match reads it.
pub(crate) struct Template {
    taps: [f32; TAPS],
    energy: f32,
}

impl Template {
    /// The template of `sums`, the mono sums of the other head's next
    /// [`SPAN`] frames; `None` when there are fewer or they are silent.
    pub(crate) fn new(sums: &[f32]) -> Option<Self> {
        if sums.len() < SPAN {
            return None;
        }
        let mut taps = [0.0; TAPS];
        for (tap, &x) in taps.iter_mut().zip(sums.iter().step_by(STRIDE)) {
            *tap = x;
        }
        let energy = dot(&taps, &taps);
        (energy > SILENT).then_some(Self { taps, energy })
    }
}

/// The shift in `-radius..=radius` output frames that best places a restart
/// whose candidates' mono sums are `sums`: `SPAN + 2·radius` of them, the
/// nominal restart at `sums[radius]`. 0 when nothing matches, and for a
/// radius past [`RADIUS`].
pub(crate) fn best_shift(template: &Template, sums: &[f32], radius: usize) -> isize {
    if radius > RADIUS {
        return 0;
    }
    // Split by parity, so the taps of every window lie side by side (an odd
    // last frame is not read).
    let mut even = [0.0f32; LANE];
    let mut odd = [0.0f32; LANE];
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
        let (p, k) = (start % STRIDE, start / STRIDE);
        let window = lanes.get(p)?.get(k..k + TAPS)?;
        let energy = dot(window, window);
        (energy > SILENT).then(|| dot(&template.taps, window) / (template.energy * energy).sqrt())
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
    let mut k = COARSE;
    while k <= reach {
        consider(k, &mut best);
        consider(-k, &mut best);
        k += COARSE;
    }
    let coarse = best;
    for d in 1..COARSE {
        consider(coarse + d, &mut best);
        consider(coarse - d, &mut best);
    }
    best
}

/// `Σ a·b` over the template's taps, in sixteen independent sums so the
/// products need not wait on one another.
#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0.0f32; 16];
    let (a, _) = a.as_chunks::<16>();
    let (b, _) = b.as_chunks::<16>();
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
