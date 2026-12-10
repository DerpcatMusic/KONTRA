//! Drum playback state: 10 ms choke debounce, held-pressure re-trigger grab,
//! and hi-hat CC4 curve/transmute/chick/splash state machine.
//! Zero audio-thread heap allocations.

/// Hi-hat pedal response curve and clamping parameters (`hatsCtrl`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HatCurve {
    /// Lower input CC floor (`0..=127`).
    pub lo: u8,
    /// Upper input CC ceiling (`0..=127`).
    pub hi: u8,
    /// Tight-zone skip limit (`0..=127`, e.g. `125` skips tight).
    pub lim: u8,
    /// Nonlinear curve exponent (`1.0` = linear, `< 1.0` convex, `> 1.0` concave).
    pub gamma: f32,
    /// Whether higher CC means more closed (`true`: `127` = closed, standard CC4)
    /// or lower CC means more closed (`false`: `0` = closed).
    pub high_is_closed: bool,
}

impl Default for HatCurve {
    fn default() -> Self {
        Self {
            lo: 0,
            hi: 127,
            lim: 127,
            gamma: 1.0,
            high_is_closed: true,
        }
    }
}

impl HatCurve {
    /// Maps raw CC `0..=127` to corrected CC `0..=127` and normalized openness `0.0..=1.0`
    /// (`0.0` = tight/closed, `1.0` = open).
    #[must_use]
    pub fn eval(self, raw_cc: u8) -> (u8, f32) {
        let clamped = raw_cc
            .clamp(self.lo.min(self.hi), self.hi.max(self.lo))
            .min(self.lim);
        let span = f32::from(self.hi.saturating_sub(self.lo).max(1));
        let norm_in = (f32::from(clamped.saturating_sub(self.lo)) / span).clamp(0.0, 1.0);
        let curved = norm_in.powf(self.gamma.max(0.05));
        let shaped_cc = (curved * 127.0).round().clamp(0.0, 127.0) as u8;
        let openness = if self.high_is_closed {
            1.0 - curved
        } else {
            curved
        };
        (shaped_cc, openness)
    }
}

/// Hi-hat pedal synthesis and ringing-voice `TRANSMUTE` crossfade parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HatConfig {
    pub cc: u8,
    pub curve: HatCurve,
    pub transmute_enabled: bool,
    pub transmute_crossfade_ms: f32,
    pub transmute_loss_db: f32,
    pub transmute_match_phase: bool,
    pub chick_enabled: bool,
    pub chick_key: u8,
    pub closed_threshold: u8,
    pub splash_enabled: bool,
    pub splash_key: u8,
    /// Splash sensitivity `0.0..=1.0` (`0.0` disabled, `1.0` most sensitive).
    pub splash_sensitivity: f32,
    /// Held-pressure threshold above which a re-triggered hit immediately grabs.
    pub held_grab_threshold: u8,
}

impl Default for HatConfig {
    fn default() -> Self {
        Self {
            cc: 4,
            curve: HatCurve::default(),
            transmute_enabled: false,
            transmute_crossfade_ms: 35.0,
            transmute_loss_db: 3.0,
            transmute_match_phase: true,
            chick_enabled: false,
            chick_key: 44,
            closed_threshold: 105,
            splash_enabled: false,
            splash_key: 46,
            splash_sensitivity: 0.65,
            held_grab_threshold: 64,
        }
    }
}

/// Event emitted when CC4 movement crosses chick or splash thresholds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PedalAction {
    None,
    Chick { key: u8, velocity: u8 },
    Splash { key: u8, velocity: u8 },
}

/// Per-engine playback law state (10 ms debounce + hi-hat CC4 pedal tracker).
#[derive(Clone, Debug)]
pub struct DrumLaws {
    pub last_note_on: [u64; 128],
    pub hat: HatConfig,
    last_raw_cc: u8,
    last_shaped_cc: u8,
    last_cc_frame: u64,
    was_closed: bool,
    closed_at_frame: Option<u64>,
    peak_close_velocity: u8,
    pub chick_count: u64,
    pub splash_count: u64,
    pub transmute_count: u64,
}

impl Default for DrumLaws {
    fn default() -> Self {
        Self::new()
    }
}

impl DrumLaws {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            last_note_on: [u64::MAX; 128],
            hat: HatConfig {
                cc: 4,
                curve: HatCurve {
                    lo: 0,
                    hi: 127,
                    lim: 127,
                    gamma: 1.0,
                    high_is_closed: true,
                },
                transmute_enabled: false,
                transmute_crossfade_ms: 35.0,
                transmute_loss_db: 3.0,
                transmute_match_phase: true,
                chick_enabled: false,
                chick_key: 44,
                closed_threshold: 105,
                splash_enabled: false,
                splash_key: 46,
                splash_sensitivity: 0.65,
                held_grab_threshold: 64,
            },
            last_raw_cc: 0,
            last_shaped_cc: 0,
            last_cc_frame: 0,
            was_closed: false,
            closed_at_frame: None,
            peak_close_velocity: 0,
            chick_count: 0,
            splash_count: 0,
            transmute_count: 0,
        }
    }

    /// Records the sample timestamp when `key` was triggered.
    pub fn record_note_on(&mut self, key: u8, frame: u64) {
        if let Some(slot) = self.last_note_on.get_mut(usize::from(key)) {
            *slot = frame;
        }
    }

    /// Returns `true` if `key` was triggered less than 10 ms before `now`.
    #[must_use]
    pub fn within_choke_debounce(&self, key: u8, now: u64, rate: u32) -> bool {
        let Some(&at) = self.last_note_on.get(usize::from(key)) else {
            return false;
        };
        if at == u64::MAX || now < at {
            return false;
        }
        let debounce_frames = u64::from((rate / 100).max(1));
        now.saturating_sub(at) < debounce_frames
    }

    /// Current corrected CC value (`0..=127`) and normalized openness (`0.0..=1.0`).
    #[must_use]
    pub fn hat_openness(&self) -> (u8, f32) {
        self.hat.curve.eval(self.last_raw_cc)
    }

    /// Processes a hi-hat pedal CC move, returning `(shaped_cc, delta_closed, PedalAction)`.
    /// `delta_closed` is positive when the hat moved further toward closed.
    pub fn process_hat_cc(&mut self, raw_cc: u8, now: u64, rate: u32) -> (u8, f32, PedalAction) {
        let prev_shaped = self.last_shaped_cc;
        let (_, prev_open) = self.hat.curve.eval(self.last_raw_cc);
        let (shaped, next_open) = self.hat.curve.eval(raw_cc);
        let dt_s = (now.saturating_sub(self.last_cc_frame).max(1) as f32) / (rate.max(1) as f32);
        let speed = f32::from(shaped.abs_diff(prev_shaped)) / dt_s.max(0.001);

        let closed_now = if self.hat.curve.high_is_closed {
            shaped >= self.hat.closed_threshold
        } else {
            shaped <= 127u8.saturating_sub(self.hat.closed_threshold)
        };
        let open_again = if self.hat.curve.high_is_closed {
            shaped < self.hat.closed_threshold.saturating_sub(25)
        } else {
            shaped
                > 127u8
                    .saturating_sub(self.hat.closed_threshold)
                    .saturating_add(25)
        };

        let mut action = PedalAction::None;
        let vel = ((speed / 1800.0).clamp(0.15, 1.0) * 127.0).round() as u8;

        if !self.was_closed && closed_now {
            self.was_closed = true;
            self.closed_at_frame = Some(now);
            self.peak_close_velocity = vel;
            if self.hat.chick_enabled && speed >= 220.0 {
                self.chick_count += 1;
                action = PedalAction::Chick {
                    key: self.hat.chick_key,
                    velocity: vel.clamp(1, 127),
                };
            }
        } else if self.was_closed && open_again {
            self.was_closed = false;
            if self.hat.splash_enabled
                && self.hat.splash_sensitivity > 0.0
                && let Some(closed_frame) = self.closed_at_frame.take()
            {
                let dwell_ms =
                    (now.saturating_sub(closed_frame) as f32 * 1000.0) / (rate.max(1) as f32);
                let max_dwell_ms = 70.0 + self.hat.splash_sensitivity.clamp(0.0, 1.0) * 160.0;
                if dwell_ms <= max_dwell_ms && speed >= 150.0 {
                    self.splash_count += 1;
                    let splash_vel = (f32::from(self.peak_close_velocity.max(vel))
                        * self.hat.splash_sensitivity.clamp(0.2, 1.0))
                    .round()
                    .clamp(1.0, 127.0) as u8;
                    action = PedalAction::Splash {
                        key: self.hat.splash_key,
                        velocity: splash_vel,
                    };
                }
            }
        }

        self.last_raw_cc = raw_cc;
        self.last_shaped_cc = shaped;
        self.last_cc_frame = now;
        (shaped, prev_open - next_open, action)
    }
}
