//! Stereo amplitude tremolo and auto-pan (`Sine`, `Triangle`, `Saw`, `Square`).

use kontra_dsp_core::Smoother;
use kontra_dsp_core::math::fast_sin_cos_cycles_f32;

use crate::slice_buf::flush;

const SMOOTH_TAU_S: f32 = 0.005;

/// LFO waveform for [`Tremolo`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TremoloShape {
    /// Smooth sinusoidal modulation.
    #[default]
    Sine,
    /// Linear symmetric triangle modulation.
    Triangle,
    /// Ramp / sawtooth modulation (softened edges when `smooth > 0`).
    Saw,
    /// Square / pulse modulation (softened edges when `smooth > 0`).
    Square,
}

/// Parameters for [`Tremolo`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TremoloSettings {
    /// LFO waveform shape.
    pub shape: TremoloShape,
    /// LFO frequency in Hz (`0.05..=30.0`).
    pub rate_hz: f32,
    /// Modulation depth (`0.0..=1.0`; `1.0` modulates gain between `1.0` and `0.0`).
    pub depth: f32,
    /// Right-channel LFO phase offset in degrees (`0.0` = mono tremolo, `180.0` = stereo auto-pan).
    pub stereo_phase_deg: f32,
    /// Edge smoothing (`0.0..=1.0`) for square/saw waveforms to prevent clicks.
    pub smooth: f32,
    /// Output linear gain.
    pub gain: f32,
}

impl Default for TremoloSettings {
    fn default() -> Self {
        Self {
            shape: TremoloShape::Sine,
            rate_hz: 4.0,
            depth: 0.5,
            stereo_phase_deg: 0.0,
            smooth: 0.25,
            gain: 1.0,
        }
    }
}

#[inline]
fn eval_lfo(phase: f32, shape: TremoloShape, smooth: f32) -> f32 {
    let p = phase.rem_euclid(1.0);
    let raw = match shape {
        TremoloShape::Sine => {
            let (_, cos_v) = fast_sin_cos_cycles_f32(p);
            0.5 * (1.0 - cos_v)
        }
        TremoloShape::Triangle => {
            if p < 0.5 {
                2.0 * p
            } else {
                2.0 * (1.0 - p)
            }
        }
        TremoloShape::Saw => {
            let edge = 0.06 * smooth.clamp(0.0, 1.0);
            if edge > 1e-4 && p > 1.0 - edge {
                (1.0 - p) / edge
            } else if edge > 1e-4 {
                p / (1.0 - edge)
            } else {
                p
            }
        }
        TremoloShape::Square => {
            let edge = 0.08 * smooth.clamp(0.0, 1.0);
            if edge <= 1e-4 {
                if p < 0.5 { 1.0 } else { 0.0 }
            } else if p < edge {
                0.5 + 0.5 * (p / edge)
            } else if p < 0.5 - edge {
                1.0
            } else if p < 0.5 + edge {
                0.5 * (1.0 - (p - (0.5 - edge)) / (2.0 * edge))
            } else if p < 1.0 - edge {
                0.0
            } else {
                0.5 * ((p - (1.0 - edge)) / edge)
            }
        }
    };
    raw.clamp(0.0, 1.0)
}

/// Stereo amplitude tremolo and auto-pan processor.
#[derive(Clone, Debug, PartialEq)]
pub struct Tremolo {
    s: TremoloSettings,
    inv_rate: f64,
    phase: f64,
    depth: Smoother,
    phase_offset: Smoother,
    gain: Smoother,
    env_l: f32,
    env_r: f32,
    env_c: f32,
    depth_target: f32,
    offset_target: f32,
    gain_target: f32,
}

impl Tremolo {
    /// Creates a new [`Tremolo`] initialized at `rate` Hz.
    #[must_use]
    pub fn new(s: TremoloSettings, rate: u32) -> Self {
        let rate_f = rate.max(1) as f32;
        let depth_target = s.depth.clamp(0.0, 1.0);
        let offset_target = (s.stereo_phase_deg / 360.0).rem_euclid(1.0);
        let gain_target = s.gain;
        Self {
            s: TremoloSettings {
                depth: depth_target,
                rate_hz: s.rate_hz.clamp(0.0, 40.0),
                smooth: s.smooth.clamp(0.0, 1.0),
                ..s
            },
            inv_rate: 1.0 / f64::from(rate_f),
            phase: 0.0,
            depth: Smoother::new(depth_target, SMOOTH_TAU_S, rate_f),
            phase_offset: Smoother::new(offset_target, SMOOTH_TAU_S, rate_f),
            gain: Smoother::new(gain_target, SMOOTH_TAU_S, rate_f),
            env_l: 1.0,
            env_r: 1.0,
            env_c: edge_coeff(s.smooth, rate_f),
            depth_target,
            offset_target,
            gain_target,
        }
    }

    /// Updates all parameters at `rate` Hz without resetting LFO phase.
    pub fn set(&mut self, s: TremoloSettings, rate: u32) {
        let rate_f = rate.max(1) as f32;
        let next_inv = 1.0 / f64::from(rate_f);
        if (next_inv - self.inv_rate).abs() > 1e-12 {
            self.inv_rate = next_inv;
            self.depth.set_tau(SMOOTH_TAU_S, rate_f);
            self.phase_offset.set_tau(SMOOTH_TAU_S, rate_f);
            self.gain.set_tau(SMOOTH_TAU_S, rate_f);
        }
        let depth_target = s.depth.clamp(0.0, 1.0);
        let offset_target = (s.stereo_phase_deg / 360.0).rem_euclid(1.0);
        self.s = TremoloSettings {
            depth: depth_target,
            rate_hz: s.rate_hz.clamp(0.0, 40.0),
            smooth: s.smooth.clamp(0.0, 1.0),
            ..s
        };
        self.depth_target = depth_target;
        self.offset_target = offset_target;
        self.gain_target = s.gain;
        self.env_c = edge_coeff(self.s.smooth, rate_f);
    }

    /// Sets the LFO waveform (`Sine`, `Triangle`, `Saw`, `Square`).
    pub fn set_shape(&mut self, shape: TremoloShape) {
        self.s.shape = shape;
    }

    /// Sets LFO rate in Hz.
    pub fn set_rate_hz(&mut self, hz: f32) {
        self.s.rate_hz = hz.clamp(0.0, 40.0);
    }

    /// Sets modulation depth (`0.0..=1.0`).
    pub fn set_depth(&mut self, depth: f32) {
        let d = depth.clamp(0.0, 1.0);
        self.s.depth = d;
        self.depth_target = d;
    }

    /// Convenience helper matching SD3's `panning` toggle (`true` -> 180 deg, `false` -> 0 deg).
    pub fn set_panning(&mut self, panning: bool) {
        let deg = if panning { 180.0 } else { 0.0 };
        self.s.stereo_phase_deg = deg;
        self.offset_target = if panning { 0.5 } else { 0.0 };
    }

    /// Sets explicit LFO phase (`0.0..1.0`).
    pub fn set_phase(&mut self, phase: f64) {
        self.phase = phase.rem_euclid(1.0);
    }

    /// Resets LFO phase and edge smoothers.
    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.depth.snap(self.depth_target);
        self.phase_offset.snap(self.offset_target);
        self.gain.snap(self.gain_target);
        self.env_l = 1.0;
        self.env_r = 1.0;
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let shape = self.s.shape;
        let smooth = self.s.smooth;
        let rate_hz = f64::from(self.s.rate_hz);
        let inv_rate = self.inv_rate;
        let env_c = self.env_c;

        for frame in io {
            let depth = self.depth.tick(self.depth_target);
            let off = self.phase_offset.tick(self.offset_target);
            let gain = self.gain.tick(self.gain_target);
            let ph = self.phase;
            self.phase = (ph + rate_hz * inv_rate).rem_euclid(1.0);

            let mod_l = eval_lfo(ph as f32, shape, smooth);
            let mod_r = eval_lfo((ph as f32) + off, shape, smooth);
            let tgt_l = 1.0 - depth * mod_l;
            let tgt_r = 1.0 - depth * mod_r;
            self.env_l += (tgt_l - self.env_l) * env_c;
            self.env_r += (tgt_r - self.env_r) * env_c;

            frame[0] = flush(frame[0] * self.env_l * gain);
            frame[1] = flush(frame[1] * self.env_r * gain);
        }
    }
}

#[inline]
fn edge_coeff(smooth: f32, rate: f32) -> f32 {
    let tau_s = 0.0002 + 0.004 * smooth.clamp(0.0, 1.0);
    1.0 - (-1.0 / (tau_s * rate)).exp()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    #[test]
    fn shapes_and_auto_pan_modulate_correctly() {
        for shape in [
            TremoloShape::Sine,
            TremoloShape::Triangle,
            TremoloShape::Saw,
            TremoloShape::Square,
        ] {
            let mut tr = Tremolo::new(
                TremoloSettings {
                    shape,
                    rate_hz: 4.0,
                    depth: 1.0,
                    stereo_phase_deg: 180.0,
                    smooth: 0.2,
                    gain: 1.0,
                },
                48_000,
            );
            let mut io = vec![[1.0f32, 1.0f32]; 12_000];
            tr.process(&mut io);
            let min_l = io[1000..]
                .iter()
                .map(|f| f[0])
                .fold(f32::INFINITY, f32::min);
            let max_l = io[1000..]
                .iter()
                .map(|f| f[0])
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                min_l < 0.15 && max_l > 0.85,
                "{shape:?}: min={min_l} max={max_l}"
            );
            // 180-deg offset makes L and R alternate opposite phase.
            let max_lr = io[1000..]
                .iter()
                .map(|f| (f[0] - f[1]).abs())
                .fold(0.0f32, f32::max);
            assert!(max_lr > 0.45, "{shape:?}: pan diff={max_lr}");
        }
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "Tremolo",
            || Tremolo::new(TremoloSettings::default(), 48_000),
            512,
            1e-6,
        );
    }
}
