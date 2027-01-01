//! A voice's fade: a gain ramp along a [`FadeCurve`] over its envelope,
//! which keeps running underneath. A stopping fade ends the voice at
//! silence; any other holds where it arrives until the next.

/// The shape `c(t)` of a fade, `t` 0..=1 of its length. Rising, the gain is
/// `from + (to − from)·c(t)`; falling, `to + (from − to)·c(1 − t)`, so a
/// fade out mirrors the fade in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FadeCurve {
    /// `t`.
    #[default]
    Linear,
    /// `sin(πt/2)`: equal power.
    QuarterSine,
    /// `(1 − cos πt)/2`.
    HalfCosine,
    /// `t²`.
    Square,
    /// `1 − (1 − t)²`.
    InverseSquare,
}

impl FadeCurve {
    #[inline(always)]
    #[must_use]
    pub fn at(self, t: f32) -> f32 {
        use std::f32::consts::{FRAC_PI_2, PI};
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::QuarterSine => (FRAC_PI_2 * t).sin(),
            Self::HalfCosine => 0.5 * (1.0 - (PI * t).cos()),
            Self::Square => t * t,
            Self::InverseSquare => {
                let u = 1.0 - t;
                1.0 - u * u
            }
        }
    }
}

/// Where a fade goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FadeTarget {
    /// To silence, where the voice ends.
    End,
    /// To this gain (0 silent, 1 full), where the voice plays on.
    Hold(f32),
    /// To full gain from silence, or from the current gain if already fading in.
    In,
}

/// The fade gain and where it is going.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fade {
    level: f32,
    from: f32,
    to: f32,
    inv_frames: f32,
    frames: u32,
    left: u32,
    stop: bool,
    curve: FadeCurve,
}

impl Fade {
    /// Full level, not moving.
    pub(crate) const NONE: Self = Self {
        level: 1.0,
        from: 1.0,
        to: 1.0,
        inv_frames: 0.0,
        frames: 0,
        left: 0,
        stop: false,
        curve: FadeCurve::Linear,
    };

    /// Silent, not moving: where a voice that fades in from its start begins.
    pub(crate) const SILENT: Self = Self {
        level: 0.0,
        to: 0.0,
        ..Self::NONE
    };

    /// Ramps from where it is to `target` over `frames` (at least 2) along
    /// `curve`. An ending fade is final: a later one may only end it sooner.
    pub(crate) fn start(&mut self, target: FadeTarget, frames: u32, curve: FadeCurve) {
        let frames = frames.max(2);
        let (to, stop) = match target {
            FadeTarget::End => (0.0, true),
            FadeTarget::In => (1.0, false),
            FadeTarget::Hold(level) if level.is_nan() => return,
            FadeTarget::Hold(level) => (level.clamp(0.0, 1.0), false),
        };
        if self.stop && !(stop && frames < self.left) {
            return;
        }
        // Kontakt `fade_in`: starting a fade-in on a
        // voice that is not already mid-fade-in resets its level to 0 first.
        let mid_fade_in = !self.stop && self.left > 0 && self.to > self.from;
        // Already silent when asked to end: finish on the next frame instead
        // of holding the voice slot open for a silent fade-out on rapid repeats.
        if stop && !mid_fade_in && self.level <= 0.0 {
            *self = Self {
                level: 0.0,
                from: 0.0,
                to: 0.0,
                inv_frames: 1.0,
                frames: 1,
                left: 1,
                stop: true,
                curve,
            };
            return;
        }
        let from = if target == FadeTarget::In && !mid_fade_in {
            self.level = 0.0;
            0.0
        } else {
            self.level
        };
        *self = Self {
            from,
            to,
            inv_frames: 1.0 / frames as f32,
            frames,
            left: frames,
            stop,
            curve,
            ..*self
        };
    }

    #[inline(always)]
    pub(crate) fn level(&self) -> f32 {
        self.level
    }

    /// The gain `frame` frames into the ramp, along `curve`.
    #[inline(always)]
    fn gain_at(&self, curve: FadeCurve, frame: u32) -> f32 {
        let t = frame as f32 * self.inv_frames;
        if self.to >= self.from {
            self.from + (self.to - self.from) * curve.at(t)
        } else {
            self.to + (self.from - self.to) * curve.at(1.0 - t)
        }
    }

    /// The gain for the next frame.
    #[inline(always)]
    pub(crate) fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            self.level = match self.left {
                0 => self.to,
                left => self.gain_at(self.curve, self.frames - left),
            };
        }
        self.level
    }

    /// Multiplies `levels` by the gains [`Self::next`] would return, in turn
    /// and bit for bit. A loop per polynomial curve, so each vectorizes.
    pub(crate) fn scale(&mut self, levels: &mut [f32]) {
        match self.curve {
            FadeCurve::Linear => self.scale_along(FadeCurve::Linear, levels),
            FadeCurve::Square => self.scale_along(FadeCurve::Square, levels),
            FadeCurve::InverseSquare => self.scale_along(FadeCurve::InverseSquare, levels),
            curve => self.scale_along(curve, levels),
        }
    }

    #[inline(always)]
    fn scale_along(&mut self, curve: FadeCurve, levels: &mut [f32]) {
        // The ramp's last frame is exactly `to`: that one and any after step.
        let ramp = levels.len().min(self.left.saturating_sub(1) as usize);
        let (head, tail) = levels.split_at_mut(ramp);
        let (fade, played) = (*self, self.frames - self.left);
        for (i, level) in head.iter_mut().enumerate() {
            *level *= fade.gain_at(curve, played + 1 + i as u32);
        }
        if ramp > 0 {
            self.left -= ramp as u32;
            self.level = self.gain_at(curve, self.frames - self.left);
        }
        for level in tail {
            *level *= self.next();
        }
    }

    /// No ramp in flight: each frame returns the same level.
    #[inline(always)]
    pub(crate) fn settled(&self) -> bool {
        self.left == 0
    }

    pub(crate) fn is_ending(&self) -> bool {
        self.stop
    }

    pub(crate) fn live_frames(&self, requested: usize) -> usize {
        if self.stop {
            requested.min(self.left.max(1) as usize)
        } else {
            requested
        }
    }

    /// Whether a stopping fade has reached silence.
    #[inline(always)]
    pub(crate) fn ended(&self) -> bool {
        self.stop && self.left == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(fade: &mut Fade, frames: usize) -> Vec<f32> {
        (0..frames).map(|_| fade.next()).collect()
    }

    #[test]
    fn scaling_a_block_matches_frame_by_frame_playback() {
        use FadeCurve::{HalfCosine, InverseSquare, Linear, QuarterSine, Square};
        for curve in [Linear, QuarterSine, HalfCosine, Square, InverseSquare] {
            for target in [FadeTarget::End, FadeTarget::In, FadeTarget::Hold(0.3)] {
                for frames in [2, 63, 64, 65, 997] {
                    for block in [1, 7, 64] {
                        let mut fast = Fade::NONE;
                        fast.start(target, frames, curve);
                        let mut slow = fast;
                        for _ in 0..frames as usize / block + 2 {
                            let mut got: Vec<f32> =
                                (0..block).map(|i| 0.9 - i as f32 * 0.01).collect();
                            let want: Vec<u32> = got
                                .iter()
                                .map(|level| (level * slow.next()).to_bits())
                                .collect();
                            fast.scale(&mut got);
                            let got: Vec<u32> = got.iter().map(|v| v.to_bits()).collect();
                            assert_eq!(got, want, "{curve:?} {target:?} {frames} {block}");
                            assert_eq!(fast, slow);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn scaling_by_a_settled_fade_of_any_length_holds_its_level() {
        let mut fade = Fade::NONE;
        fade.start(FadeTarget::Hold(0.5), u32::MAX, FadeCurve::Linear);
        (fade.left, fade.level) = (0, fade.to);
        let mut levels = [1.0; 3];
        fade.scale(&mut levels);
        assert_eq!(levels, [0.5; 3]);
    }

    #[test]
    fn a_fade_is_a_straight_line_to_its_end() {
        let mut fade = Fade::NONE;
        fade.start(FadeTarget::Hold(f32::NAN), 4, FadeCurve::Linear);
        fade.start(FadeTarget::End, 4, FadeCurve::Linear);
        assert_eq!(run(&mut fade, 4), [0.75, 0.5, 0.25, 0.0]);
        assert!(fade.ended());
    }

    /// Kontakt's curve tables (built at [ref]): an equal-power fade
    /// out is the fade in read backwards, `cos(πt/2)`; an S-curve fade in
    /// is `(1 − cos πt)/2`.
    #[test]
    fn a_curved_fade_follows_its_table() {
        let mut fade = Fade::NONE;
        fade.start(FadeTarget::End, 4, FadeCurve::QuarterSine);
        let out = run(&mut fade, 4);
        for (got, want) in out
            .iter()
            .zip([0.9239, std::f32::consts::FRAC_1_SQRT_2, 0.3827, 0.0])
        {
            assert!((got - want).abs() < 1e-4, "{out:?}");
        }
        fade = Fade::SILENT;
        fade.start(FadeTarget::Hold(1.0), 4, FadeCurve::HalfCosine);
        let out = run(&mut fade, 4);
        for (got, want) in out.iter().zip([0.1464, 0.5, 0.8536, 1.0]) {
            assert!((got - want).abs() < 1e-4, "{out:?}");
        }
    }

    #[test]
    fn positive_attenuation_ramps_from_full_gain() {
        let mut fade = Fade::NONE;
        fade.start(FadeTarget::Hold(0.5), 4, FadeCurve::Linear);
        assert_eq!(run(&mut fade, 4), [0.875, 0.75, 0.625, 0.5]);
    }

    #[test]
    fn a_held_fade_comes_back_with_a_fade_in() {
        let mut fade = Fade::NONE;
        fade.start(FadeTarget::Hold(0.0), 2, FadeCurve::Linear);
        run(&mut fade, 3);
        assert!(!fade.ended());
        assert_eq!(fade.level(), 0.0);
        fade.start(FadeTarget::Hold(1.0), 4, FadeCurve::Linear);
        assert_eq!(run(&mut fade, 4), [0.25, 0.5, 0.75, 1.0]);
    }

    #[test]
    fn a_stopping_fade_only_ever_ends_sooner() {
        let mut fade = Fade::NONE;
        fade.start(FadeTarget::End, 10, FadeCurve::Linear);
        fade.start(FadeTarget::End, 100, FadeCurve::Linear);
        fade.start(FadeTarget::Hold(1.0), 2, FadeCurve::Linear);
        assert!(run(&mut fade, 10).ends_with(&[0.0]));
        assert!(fade.ended());
        let mut fade = Fade::NONE;
        fade.start(FadeTarget::End, 100, FadeCurve::Linear);
        fade.start(FadeTarget::End, 4, FadeCurve::Linear);
        run(&mut fade, 4);
        assert!(fade.ended());
    }

    #[test]
    fn fade_in_resets_full_voice_to_zero_but_preserves_mid_fade_in() {
        let mut fade = Fade::NONE;
        fade.start(FadeTarget::In, 4, FadeCurve::Linear);
        assert_eq!(run(&mut fade, 2), [0.25, 0.5]);
        // Re-triggering fade_in while already fading in continues smoothly from 0.5.
        fade.start(FadeTarget::In, 4, FadeCurve::Linear);
        assert_eq!(run(&mut fade, 4), [0.625, 0.75, 0.875, 1.0]);
        // Once settled at full level, a new fade_in resets to 0.0 and ramps up.
        fade.start(FadeTarget::In, 4, FadeCurve::Linear);
        assert_eq!(run(&mut fade, 4), [0.25, 0.5, 0.75, 1.0]);
    }

    #[test]
    fn ending_an_already_silent_fade_finishes_on_next_frame() {
        let mut fade = Fade::SILENT;
        fade.start(FadeTarget::End, 256, FadeCurve::Linear);
        assert_eq!(fade.next(), 0.0);
        assert!(fade.ended());
    }
}
