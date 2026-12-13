//! 2D Surround Panner (`azimuth`, `distance`, `x/y`, `size`, `divergence`, `LFE`) + stereo downmix.

use kontra_dsp_core::math::db_to_gain_f32;
use kontra_dsp_core::{Smoother, flush_f32};

const SMOOTH_TAU_S: f32 = 0.008;

/// Parameters for [`SurroundPanner`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurroundPannerSettings {
    /// Horizontal pan (`-1.0` = hard left, `0.0` = center, `+1.0` = hard right).
    pub offset_x: f32,
    /// Front/back pan (`-1.0` = rear/surround, `0.0` = center, `+1.0` = front).
    pub offset_y: f32,
    /// Radial distance (`0.0..=1.0`); scales `(x, y)` or acts in polar mode with `azimuth`.
    pub distance: f32,
    /// Angular azimuth offset (`-1.0..=+1.0`, maps `-180..+180` deg clockwise from front).
    pub azimuth: f32,
    /// When `true`, position uses `(azimuth, distance)` polar coordinates; otherwise `(offset_x, offset_y)`.
    pub polar: bool,
    /// Source spatial size / spread (`0.0..=1.0`).
    pub size: f32,
    /// Front/center/surround divergence bleed (`0.0..=1.0`).
    pub divergence: f32,
    /// LFE sub-send volume in dB (`-96.0..=+36.0`; `<= -95.0` mutes LFE).
    pub lfe_db: f32,
    /// Linear output gain.
    pub gain: f32,
}

impl Default for SurroundPannerSettings {
    fn default() -> Self {
        Self {
            offset_x: 0.0,
            offset_y: 1.0,
            distance: 1.0,
            azimuth: 0.0,
            polar: false,
            size: 0.1,
            divergence: 0.0,
            lfe_db: -96.0,
            gain: 1.0,
        }
    }
}

/// Computes discrete 5.1 speaker gains `[FL, FR, C, LFE, SL, SR]` from panner settings.
#[must_use]
pub fn compute_5_1_gains(s: SurroundPannerSettings) -> [f32; 6] {
    use kontra_dsp_core::finite_clamp;
    let dist = finite_clamp(s.distance, 0.0, 1.0, 1.0);
    let az = finite_clamp(s.azimuth, -1.0, 1.0, 0.0);
    let ox = finite_clamp(s.offset_x, -1.0, 1.0, 0.0);
    let oy = finite_clamp(s.offset_y, -1.0, 1.0, 1.0);
    let div = finite_clamp(s.divergence, 0.0, 1.0, 0.0);
    let size = finite_clamp(s.size, 0.0, 1.0, 0.5);
    let gain = finite_clamp(s.gain, 0.0, 16.0, 1.0);
    let lfe_db = finite_clamp(s.lfe_db, -96.0, 36.0, -96.0);
    let (px, py) = if s.polar {
        let rad = az * std::f32::consts::PI;
        (dist * rad.sin(), dist * rad.cos())
    } else {
        ((ox * dist).clamp(-1.0, 1.0), (oy * dist).clamp(-1.0, 1.0))
    };

    // Map (px, py) in [-1, 1]^2 onto front/rear and L/R constant-power axes.
    let lr = 0.5 * (px + 1.0); // 0 = left, 1 = right
    let fb = 0.5 * (py + 1.0); // 0 = rear, 1 = front

    let pan_l = (1.0 - lr).clamp(0.0, 1.0).sqrt();
    let pan_r = lr.clamp(0.0, 1.0).sqrt();
    let w_front = fb.clamp(0.0, 1.0).sqrt();
    let w_rear = (1.0 - fb).clamp(0.0, 1.0).sqrt();

    let center_focus = (1.0 - div) * (1.0 - size) * (1.0 - px.abs()).max(0.0);
    let fl_raw = pan_l * w_front * (1.0 - 0.5 * center_focus);
    let fr_raw = pan_r * w_front * (1.0 - 0.5 * center_focus);
    let c_raw = std::f32::consts::FRAC_1_SQRT_2 * w_front * center_focus;
    let sl_raw = pan_l * w_rear;
    let sr_raw = pan_r * w_rear;

    // Divergence & size smear energy evenly across the 5 main speakers.
    let spread = (0.35 * div + 0.35 * size).clamp(0.0, 0.9);
    let omni = spread / 5.0_f32.sqrt();
    let keep = (1.0 - spread * spread).max(0.0).sqrt();

    let fl = fl_raw * keep + omni;
    let fr = fr_raw * keep + omni;
    let c = c_raw * keep + omni;
    let sl = sl_raw * keep + omni;
    let sr = sr_raw * keep + omni;

    // Normalize 5-channel main energy to unity, then apply global output gain.
    let energy = (fl * fl + fr * fr + c * c + sl * sl + sr * sr)
        .sqrt()
        .max(1e-6);
    let norm = gain / energy;
    let lfe = if lfe_db <= -95.0 {
        0.0
    } else {
        db_to_gain_f32(lfe_db.clamp(-95.0, 36.0)) * gain
    };

    [fl * norm, fr * norm, c * norm, lfe, sl * norm, sr * norm]
}

/// 2D Surround Panner supporting both discrete 5.1 output and ITU-R stereo downmix.
#[derive(Clone, Debug, PartialEq)]
pub struct SurroundPanner {
    s: SurroundPannerSettings,
    gains: [Smoother; 6],
    targets: [f32; 6],
}

impl SurroundPanner {
    /// Creates a new [`SurroundPanner`] at `rate` Hz.
    #[must_use]
    pub fn new(s: SurroundPannerSettings, rate: u32) -> Self {
        let rate_f = rate.max(1) as f32;
        let targets = compute_5_1_gains(s);
        Self {
            s,
            gains: targets.map(|g| Smoother::new(g, SMOOTH_TAU_S, rate_f)),
            targets,
        }
    }

    /// Updates all panner settings at `rate` Hz without clicking.
    pub fn set(&mut self, s: SurroundPannerSettings, rate: u32) {
        let rate_f = rate.max(1) as f32;
        for sm in &mut self.gains {
            sm.set_tau(SMOOTH_TAU_S, rate_f);
        }
        self.s = s;
        self.targets = compute_5_1_gains(s);
    }

    /// Sets horizontal and front/back Cartesian offsets (`-1.0..=+1.0`).
    pub fn set_xy(&mut self, x: f32, y: f32) {
        self.s.polar = false;
        self.s.offset_x = x;
        self.s.offset_y = y;
        self.targets = compute_5_1_gains(self.s);
    }

    /// Sets polar azimuth (`-1.0..=+1.0`) and distance (`0.0..=1.0`).
    pub fn set_polar(&mut self, azimuth: f32, distance: f32) {
        self.s.polar = true;
        self.s.azimuth = azimuth;
        self.s.distance = distance;
        self.targets = compute_5_1_gains(self.s);
    }

    /// Sets divergence (`0.0..=1.0`).
    pub fn set_divergence(&mut self, divergence: f32) {
        self.s.divergence = divergence;
        self.targets = compute_5_1_gains(self.s);
    }

    /// Sets source spatial size (`0.0..=1.0`).
    pub fn set_size(&mut self, size: f32) {
        self.s.size = size;
        self.targets = compute_5_1_gains(self.s);
    }

    /// Sets LFE sub-send volume in dB (`-96.0..=+36.0`).
    pub fn set_lfe_db(&mut self, lfe_db: f32) {
        self.s.lfe_db = lfe_db;
        self.targets = compute_5_1_gains(self.s);
    }

    /// Returns target 5.1 speaker gains `[FL, FR, C, LFE, SL, SR]`.
    #[must_use]
    pub fn speaker_gains(&self) -> [f32; 6] {
        self.targets
    }

    /// Snaps gain smoothers to their current target values.
    pub fn reset(&mut self) {
        for (sm, &tgt) in self.gains.iter_mut().zip(self.targets.iter()) {
            sm.snap(tgt);
        }
    }

    /// Renders stereo input `io` into discrete 6-channel `[FL, FR, C, LFE, SL, SR]` frames.
    pub fn process_5_1(&mut self, io: &[[f32; 2]], out: &mut [[f32; 6]]) {
        for (src, dst) in io.iter().zip(out.iter_mut()) {
            let mono = 0.5 * (src[0] + src[1]);
            let fl = self.gains[0].tick(self.targets[0]);
            let fr = self.gains[1].tick(self.targets[1]);
            let c = self.gains[2].tick(self.targets[2]);
            let lfe = self.gains[3].tick(self.targets[3]);
            let sl = self.gains[4].tick(self.targets[4]);
            let sr = self.gains[5].tick(self.targets[5]);
            *dst = [
                flush_f32(src[0] * fl),
                flush_f32(src[1] * fr),
                flush_f32(mono * c),
                flush_f32(mono * lfe),
                flush_f32(src[0] * sl),
                flush_f32(src[1] * sr),
            ];
        }
    }

    /// Processes stereo audio in place via ITU-R 5.1->stereo downmix (`C * 0.707`, `SL/SR * 0.707`, `LFE * 0.5`).
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        const INV_SQRT2: f32 = std::f32::consts::FRAC_1_SQRT_2;
        for frame in io {
            let [l, r] = *frame;
            let mono = 0.5 * (l + r);
            let fl = self.gains[0].tick(self.targets[0]);
            let fr = self.gains[1].tick(self.targets[1]);
            let c = self.gains[2].tick(self.targets[2]);
            let lfe = self.gains[3].tick(self.targets[3]);
            let sl = self.gains[4].tick(self.targets[4]);
            let sr = self.gains[5].tick(self.targets[5]);

            let shared = mono * (c * INV_SQRT2 + lfe * 0.5);
            frame[0] = flush_f32(l * (fl + sl * INV_SQRT2) + shared);
            frame[1] = flush_f32(r * (fr + sr * INV_SQRT2) + shared);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    #[test]
    fn cartesian_polar_divergence_and_lfe_behave_cleanly() {
        let hard_left = compute_5_1_gains(SurroundPannerSettings {
            offset_x: -1.0,
            offset_y: 1.0,
            divergence: 0.0,
            size: 0.0,
            lfe_db: -96.0,
            ..SurroundPannerSettings::default()
        });
        assert!(hard_left[0] > 0.99 && hard_left[1] < 1e-4 && hard_left[3] == 0.0);

        let rear_right = compute_5_1_gains(SurroundPannerSettings {
            polar: true,
            azimuth: 0.75, // +135 deg -> rear right
            distance: 1.0,
            divergence: 0.0,
            size: 0.0,
            lfe_db: 0.0,
            ..SurroundPannerSettings::default()
        });
        assert!(rear_right[5] > rear_right[4] * 2.0);
        assert!(rear_right[5] > rear_right[1]);
        assert!((rear_right[3] - 1.0).abs() < 1e-4);

        let mut p = SurroundPanner::new(SurroundPannerSettings::default(), 48_000);
        let mut s6 = [[0.0f32; 6]; 16];
        p.process_5_1(&[[0.5, 0.5]; 16], &mut s6);
        assert!(s6.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "SurroundPanner",
            || SurroundPanner::new(SurroundPannerSettings::default(), 48_000),
            512,
            1e-6,
        );
    }
}
