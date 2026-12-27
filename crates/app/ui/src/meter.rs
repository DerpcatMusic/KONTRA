//! What a level meter shows over time. Kontakt 8.13's meters (decoded from
//! its binary, scratch/laneJ/meter/FACTS.md) light `1 + log2(peak) / 9` of
//! their length, rise at once, fall 0.4 of the way to the level each GUI
//! tick, hold the peak line 10 ticks and the overload light 25. The 40 ms
//! tick is inferred: 25 ticks of overload make one second, and the value
//! edit's measured arrow repeat waits the same 10 ticks (0.4 s).

pub use kontra_ui_view::Shown;
use morf_kit::AxisScale;

/// Unified console mixer meter floor in dB (`-60 dB`).
pub const MIXER_METER_FLOOR_DB: f64 = -60.0;
/// Unified console mixer meter ceiling in dB (`+12 dB`).
pub const MIXER_METER_CEIL_DB: f64 = 12.0;
/// Linear amplitude floor corresponding to `-120 dB`; below this reads as silence.
const PEAK_SILENCE_FLOOR: f64 = 1e-6;

/// Single canonical dB-to-normalized axis shared by every console mixer fader,
/// meter bar, peak hold, and calibrated dB scale rail (`0.0` at `-60 dB`,
/// `1.0` at `+12 dB`, `0 dB` unity at `60/72`).
pub const MIXER_DB_SCALE: AxisScale = AxisScale::linear(MIXER_METER_FLOOR_DB, MIXER_METER_CEIL_DB);

/// Maps a mixer dB value (`-60..=+12 dB`) onto normalized `0.0..=1.0` bar/fader height.
#[must_use]
pub fn db_to_norm(db: f64) -> f64 {
    MIXER_DB_SCALE.place_in(db)
}

/// Inverse of [`db_to_norm`]: maps normalized `0.0..=1.0` back to `-60..=+12 dB`.
#[must_use]
pub fn norm_to_db(norm: f64) -> f64 {
    MIXER_DB_SCALE.value_in(norm)
}

/// Converts a linear audio peak amplitude (`1.0 == 0 dBFS`) to dB clamped at
/// [`MIXER_METER_FLOOR_DB`].
#[must_use]
pub fn peak_to_db(peak: f64) -> f64 {
    if !peak.is_finite() || peak <= PEAK_SILENCE_FLOOR {
        MIXER_METER_FLOOR_DB
    } else {
        (20.0 * peak.log10()).max(MIXER_METER_FLOOR_DB)
    }
}

/// Maps a linear audio peak amplitude (`1.0 == 0 dBFS`) onto normalized `0.0..=1.0`
/// using the exact same [`MIXER_DB_SCALE`] curve as [`db_to_norm`].
#[must_use]
pub fn peak_to_norm(peak: f64) -> f64 {
    if !peak.is_finite() || peak <= PEAK_SILENCE_FLOOR {
        0.0
    } else {
        db_to_norm(peak_to_db(peak))
    }
}

/// Pixel Y offset from the top of a `fader_h`-tall meter (with top/bottom inset `pad`)
/// where `db` sits, matching `morf_kit_controls::FaderMeter` exactly.
#[must_use]
pub fn db_scale_y(fader_h: f32, pad: f32, db: f64) -> f32 {
    let inner_h = (fader_h - pad * 2.0).max(1.0);
    pad + inner_h * (1.0 - db_to_norm(db) as f32)
}

/// Kontakt's GUI tick, in seconds.
pub const TICK: f64 = 0.04;
const FALL: f64 = 0.4;
const PEAK_HOLD: u32 = 10;
const OVER_HOLD: u32 = 25;
/// Ticks a frame catches up at most: enough to settle any meter.
const CATCH_UP: u32 = 64;

/// How much of a meter a peak lights: linear in dB from −54.2 dB (nine
/// octaves down) to 0 dB.
pub fn fraction(peak: f64) -> f64 {
    (1. + peak.clamp(1e-9, 1.).log2() / 9.).clamp(0., 1.)
}

#[derive(Clone, Copy, Debug, Default)]
struct Channel {
    shown: Shown,
    held: u32,
    /// Ticks the mirrored trough holds.
    held_low: u32,
    over: u32,
    /// The highest peak since the last tick.
    pending: f64,
}

impl Channel {
    fn tick(&mut self) {
        let target = fraction(self.pending);
        let level = self.shown.level;
        self.shown.level = if target >= level {
            target
        } else {
            let fallen = level + (target - level) * FALL;
            if fallen - target < 0.001 {
                target
            } else {
                fallen
            }
        };
        if self.shown.level > self.shown.peak || self.held == 0 {
            self.shown.peak = self.shown.level;
            self.held = PEAK_HOLD;
        } else {
            self.held -= 1;
        }
        // Mirrored for an inverted meter: falls at once, rises 0.4 of the gap.
        let low = self.shown.low;
        self.shown.low = if target <= low {
            target
        } else {
            let risen = low + (target - low) * FALL;
            if target - risen < 0.001 {
                target
            } else {
                risen
            }
        };
        if self.shown.low < self.shown.trough || self.held_low == 0 {
            self.shown.trough = self.shown.low;
            self.held_low = PEAK_HOLD;
        } else {
            self.held_low -= 1;
        }
        self.over = if self.pending >= 1. {
            OVER_HOLD
        } else {
            self.over.saturating_sub(1)
        };
        self.shown.over = self.over > 0;
        self.pending = 0.;
    }

    fn settled(&self) -> bool {
        self.shown == Shown::default()
    }
}

/// A face's meters: one per source (the part's output, then each bus) and
/// channel.
#[derive(Debug, Default)]
pub struct Meters {
    channels: Vec<[Channel; 2]>,
    shown: Vec<[Shown; 2]>,
    /// Frame time of the last tick.
    tick: f64,
}

impl Meters {
    /// Folds this frame's `peaks` in at frame time `now`: what the meters
    /// show, and whether one still moves (a frame is owed a tick later).
    pub fn update(&mut self, peaks: &[[f64; 2]], now: f64) -> (&[[Shown; 2]], bool) {
        self.channels.resize(peaks.len(), Default::default());
        for (c, p) in self.channels.iter_mut().zip(peaks) {
            for (c, p) in c.iter_mut().zip(p) {
                c.pending = c.pending.max(*p);
            }
        }
        if now < self.tick || now - self.tick > f64::from(CATCH_UP) * TICK {
            self.tick = now - f64::from(CATCH_UP) * TICK;
        }
        while self.tick + TICK <= now {
            self.tick += TICK;
            self.channels.iter_mut().flatten().for_each(Channel::tick);
        }
        self.shown.clear();
        let shown = self.channels.iter().map(|c| c.map(|c| c.shown));
        self.shown.extend(shown);
        let moving = !self.channels.iter().flatten().all(Channel::settled);
        (&self.shown, moving)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meter_maps_falls_and_holds_as_kontakts_do() {
        // Linear in dB over nine octaves: 0 dB full, -27 dB half, -54 dB dark.
        let at = [1., 2_f64.powf(-4.5), 2_f64.powi(-9), 2.];
        assert_eq!(at.map(fraction), [1., 0.5, 0., 1.]);
        let mut m = Meters::default();
        let mut t = 10.;
        let mut frame = |peak: f64, m: &mut Meters| {
            t += TICK;
            m.update(&[[peak, 0.]], t).0[0][0]
        };
        frame(0., &mut m);
        // Rises at once; a clip lights overload.
        let full = frame(1., &mut m);
        assert_eq!((full.level, full.peak, full.over), (1., 1., true));
        // Falls 0.4 of the gap a tick; the peak line holds.
        let fell = frame(0., &mut m);
        assert!((fell.level - 0.6).abs() < 1e-9 && fell.peak == 1.);
        for _ in 0..9 {
            frame(0., &mut m);
        }
        let held = frame(0., &mut m);
        assert!(held.peak < 1., "the peak line drops after 10 ticks");
        for _ in 0..13 {
            frame(0., &mut m);
        }
        assert!(!frame(0., &mut m).over, "overload holds 25 ticks");
        let (_, moving) = m.update(&[[0., 0.]], t + 10.);
        assert!(!moving, "silence settles");
    }

    #[test]
    fn an_inverted_meter_runs_the_ballistics_mirrored() {
        let mut m = Meters::default();
        let mut t = 10.;
        let mut frame = |peak: f64, m: &mut Meters| {
            t += TICK;
            m.update(&[[peak, 0.]], t).0[0][0]
        };
        frame(0., &mut m);
        // Rises 0.4 of the gap a tick, falls at once, holds its lowest.
        let up = frame(1., &mut m);
        assert!((up.low - 0.4).abs() < 1e-9 && up.level == 1.);
        let down = frame(0., &mut m);
        assert_eq!((down.low, down.trough), (0., 0.));
        let back = frame(1., &mut m);
        assert!((back.low - 0.4).abs() < 1e-9 && back.trough <= back.low);
    }

    #[test]
    fn mixer_db_scale_aligns_linear_peaks_and_tick_marks_exactly() {
        for db in [0.0_f64, -6.0, -12.0, -24.0, -48.0] {
            let linear_peak = 10.0_f64.powf(db / 20.0);
            let from_db = db_to_norm(db);
            let from_peak = peak_to_norm(linear_peak);
            assert!(
                (from_db - from_peak).abs() < 1e-12,
                "mismatch at {db} dB: db_to_norm={from_db} peak_to_norm={from_peak}"
            );
            assert!(
                (norm_to_db(from_db) - db).abs() < 1e-12,
                "round-trip mismatch at {db} dB"
            );
            let fader_h = 180.0_f32;
            let pad = 1.0_f32;
            let bar_y = pad + (fader_h - 2.0 * pad) * (1.0 - from_peak as f32);
            let tick_y = db_scale_y(fader_h, pad, db);
            assert!(
                (bar_y - tick_y).abs() < 1e-5,
                "pixel Y mismatch at {db} dB: bar_y={bar_y} tick_y={tick_y}"
            );
        }
        assert_eq!(peak_to_norm(0.0), 0.0);
        assert_eq!(peak_to_norm(-1.0), 0.0);
        assert_eq!(peak_to_norm(f64::NAN), 0.0);
        assert!((db_to_norm(0.0) - 60.0 / 72.0).abs() < 1e-12);
        assert!((peak_to_norm(10.0_f64.powf(12.0 / 20.0)) - 1.0).abs() < 1e-12);
    }
}
