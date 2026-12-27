//! A peak limiter that works on the dB over its ceiling:
//!
//! 1. the louder channel after input gain, in dB over the ceiling (soft
//!    knee optional), never below 0;
//! 2. a held peak that rises at once and recovers at most 6 dB per release
//!    time (the slew limit);
//! 3. an optional smoother: rising to two thirds in the attack time, falling
//!    to a third in the smoothing time, blended with a fall 100× slower;
//! 4. the largest reduction over the lookahead window, applied to the audio
//!    delayed by that window, so the gain falls before a peak arrives;
//! 5. an optional hard clip at the ceiling for what is left.
//!
//! With no smoothing, lookahead or knee it is a plain peak follower whose
//! held peak halves in the release time.

use std::collections::VecDeque;

use kontra_dsp_core::math::db_to_gain_f32;

use crate::gain;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub input_db: f32,
    pub ceiling_db: f32,
    /// Time for the held peak to halve (6 dB of recovery); 0 = no limit.
    pub release_ms: f32,
    /// Width of the soft knee around the ceiling, dB.
    pub knee_db: f32,
    /// Time a rising reduction takes to cover two thirds of the step.
    pub attack_ms: f32,
    /// Time a falling reduction takes to fall to a third.
    pub smooth_ms: f32,
    /// Share, 0..=1, of a fall 100× slower than `smooth_ms`.
    pub slow: f32,
    /// How far ahead the gain looks; the audio is delayed by this much.
    pub lookahead_ms: f32,
    /// Clip the output at the ceiling.
    pub clip: bool,
}

pub struct Limiter {
    input: f32,
    ceiling_db: f32,
    ceiling: f32,
    knee: f32,
    /// Linear amplitude below which `over()` is guaranteed to return `0.0`.
    knee_floor: f32,
    clip: bool,
    /// Largest fall of the held peak per frame, dB.
    step: f32,
    /// One-pole coefficients: rising, falling, falling slowly.
    attack: f32,
    fast: f32,
    slow: f32,
    blend: f32,
    held: f32,
    smooth: [f32; 3],
    /// The audio waiting for its gain, and the window's falling maxima.
    delay: Vec<[f32; 2]>,
    delay_pos: usize,
    maxima: VecDeque<(usize, f32)>,
    frame: usize,
    quiet_frames: usize,
}

impl Limiter {
    #[must_use]
    pub fn new(s: Settings, rate: u32) -> Self {
        let mut l = Self {
            input: 1.0,
            ceiling_db: 0.0,
            ceiling: 1.0,
            knee: 0.0,
            knee_floor: 1.0,
            clip: true,
            step: f32::INFINITY,
            attack: 0.0,
            fast: 0.0,
            slow: 0.0,
            blend: 0.0,
            held: 0.0,
            smooth: [0.0; 3],
            delay: Vec::new(),
            delay_pos: 0,
            maxima: VecDeque::with_capacity(2),
            frame: 0,
            quiet_frames: usize::MAX,
        };
        l.set(s, rate);
        l
    }

    /// Changes the settings while it plays. Only a new lookahead allocates.
    pub fn set(&mut self, s: Settings, rate: u32) {
        use kontra_dsp_core::finite_clamp as fc;
        let frames = |ms: f32| ms.max(0.0) * 0.001 * rate.max(1) as f32;
        let third = |n: f32| if n > 0.0 { (-3f32.ln() / n).exp() } else { 0.0 };
        self.input = gain(fc(s.input_db, -96.0, 96.0, 0.0));
        self.ceiling_db = fc(s.ceiling_db, -96.0, 24.0, 0.0);
        self.ceiling = gain(self.ceiling_db);
        self.knee = fc(s.knee_db, 0.0, 48.0, 0.0);
        self.knee_floor = db_to_gain_f32(self.ceiling_db - self.knee);
        self.clip = s.clip;
        let release = frames(fc(s.release_ms, 0.0, 10_000.0, 0.0));
        self.step = if release > 0.0 {
            20.0 * std::f32::consts::LOG10_2 / release.max(1.0)
        } else {
            f32::INFINITY
        };
        let smooth_f = frames(fc(s.smooth_ms, 0.0, 10_000.0, 0.0));
        (self.attack, self.fast, self.slow) = (
            third(frames(fc(s.attack_ms, 0.0, 10_000.0, 0.0))),
            third(smooth_f),
            third(100.0 * smooth_f),
        );
        self.blend = fc(s.slow, 0.0, 1.0, 0.0);
        // Even, matching the reference maximizer rounding.
        let window = 2 * (frames(fc(s.lookahead_ms, 0.0, 250.0, 0.0)) * 0.5) as usize;
        if window != self.delay.len() {
            self.delay = vec![[0.0; 2]; window];
            self.delay_pos = 0;
            self.maxima = VecDeque::with_capacity(window + 2);
            self.frame = 0;
            self.quiet_frames = usize::MAX;
        }
    }

    /// Limits `io` in place.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let window = self.delay.len();
        let input_zero = io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0);
        if input_zero
            && self.quiet_frames >= window
            && self.held == 0.0
            && self.smooth == [0.0; 3]
            && self.maxima.front().is_none_or(|&(_, v)| v == 0.0)
        {
            self.frame += io.len();
            if window > 0 {
                self.delay_pos = (self.delay_pos + io.len()) % window;
            }
            self.maxima.clear();
            return;
        }
        kontra_dsp_core::simd::limiter_process_block(
            io,
            &mut self.delay,
            &mut self.delay_pos,
            &mut self.maxima,
            &mut self.frame,
            &mut self.held,
            &mut self.smooth,
            self.input,
            self.ceiling,
            self.ceiling_db,
            self.knee,
            self.knee_floor,
            self.step,
            self.attack,
            self.fast,
            self.slow,
            self.blend,
            self.clip,
        );
        if input_zero {
            self.quiet_frames = self.quiet_frames.saturating_add(io.len());
        } else {
            self.quiet_frames = 0;
        }
    }

    /// Current peak gain reduction in signed dB (`<= 0.0`, `0.0` at rest; zero-alloc).
    #[inline]
    #[must_use]
    pub fn gain_reduction_db(&self) -> f32 {
        let gr = self
            .maxima
            .front()
            .map_or(self.smooth[2], |&(_, v)| v.max(self.smooth[2]));
        if gr > 0.0 && gr.is_finite() { -gr } else { 0.0 }
    }
}
