//! Zero-allocation real-time polyBLEP synth oscillator for [`kontra_voice::Voice`].

use std::f32::consts::TAU;

use crate::synth_cores::{SynthCore, SynthWorkBuf, render_synth_core};

/// Cursor units per oscillator cycle (`step / OSC_PERIOD == freq_hz / output_rate`).
pub const OSC_PERIOD: f64 = 64.0;

/// Real-time oscillator waveform or synthesis core specification.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OscWave {
    Sine,
    Saw,
    Ramp,
    Square { width: f32 },
    Triangle,
    Noise,
    Synth(SynthCore),
}

/// Per-voice inline synth oscillator state (zero heap allocations).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oscillator {
    pub wave: OscWave,
    pub phase: f64,
    tri_state: f32,
    seed: u64,
}

#[inline(always)]
fn render_loop(
    phase: &mut f64,
    step_at: impl Fn(u64) -> f64,
    out: &mut [[f32; 2]],
    mut sample_at: impl FnMut(f32, f32) -> f32,
) {
    const INV_PERIOD: f64 = 1.0 / OSC_PERIOD;
    let mut p = *phase;
    for (i, frame) in out.iter_mut().enumerate() {
        let dt = (step_at(i as u64) * INV_PERIOD).clamp(0.0, 0.49);
        let s = sample_at(p as f32, dt as f32);
        *frame = [s, s];
        p += dt;
        if p >= 1.0 {
            p -= 1.0;
        }
    }
    *phase = p;
}

#[inline(always)]
fn render_const_loop(
    phase: &mut f64,
    dt: f64,
    out: &mut [[f32; 2]],
    mut sample_at: impl FnMut(f32) -> f32,
) {
    let mut p = *phase;
    for frame in out.iter_mut() {
        let s = sample_at(p as f32);
        *frame = [s, s];
        p += dt;
        if p >= 1.0 {
            p -= 1.0;
        }
    }
    *phase = p;
}

/// Second-order polynomial band-limited step residual around a discontinuity at `t = 0`.
#[inline(always)]
fn poly_blep_inv(t: f32, dt: f32, inv_dt: f32) -> f32 {
    if dt <= 0.0 {
        0.0
    } else if t < dt {
        let x = t * inv_dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) * inv_dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

#[inline(always)]
pub(crate) fn poly_blep(t: f32, dt: f32) -> f32 {
    poly_blep_inv(t, dt, if dt > 0.0 { 1.0 / dt } else { 0.0 })
}

#[inline(always)]
fn pulse_blep_inv(t: f32, dt: f32, inv_dt: f32, w: f32) -> f32 {
    let mut v = if t < w { 1.0 } else { -1.0 };
    v += poly_blep_inv(t, dt, inv_dt);
    let tw = if t >= w { t - w } else { t - w + 1.0 };
    v - poly_blep_inv(tw, dt, inv_dt)
}

#[inline(always)]
fn pulse_blep(t: f32, dt: f32, w: f32) -> f32 {
    pulse_blep_inv(t, dt, if dt > 0.0 { 1.0 / dt } else { 0.0 }, w)
}

impl Oscillator {
    /// Creates an oscillator starting at `phase` cycles (wrapped to `[0, 1)`).
    #[must_use]
    pub fn new(wave: OscWave, phase: f32) -> Self {
        let p = if phase.is_finite() {
            f64::from(phase).rem_euclid(1.0)
        } else {
            0.0
        };
        let seed = 0x9E37_79B9_7F4A_7C15_u64 ^ p.to_bits().rotate_left(17) | 1;
        Self {
            wave,
            phase: p,
            tri_state: 0.0,
            seed,
        }
    }

    /// Fast constant-step renderer dispatched to 8-wide branchless AVX2+FMA
    /// (Sine/Saw/Ramp) or hoisted-reciprocal constant-step loops (Square/Triangle/Noise).
    #[inline]
    pub fn render_const(&mut self, step: f64, out: &mut [[f32; 2]]) {
        const INV_PERIOD: f64 = 1.0 / OSC_PERIOD;
        let dt = (step * INV_PERIOD).clamp(0.0, 0.49);
        match self.wave {
            OscWave::Sine => {
                self.phase = kontra_dsp_core::simd::osc_sine_const(self.phase, dt, out)
            }
            OscWave::Saw => {
                self.phase = kontra_dsp_core::simd::osc_saw_const(self.phase, dt, out, false)
            }
            OscWave::Ramp => {
                self.phase = kontra_dsp_core::simd::osc_saw_const(self.phase, dt, out, true)
            }
            OscWave::Square { width } => {
                let (w, dt32) = (width.clamp(0.01, 0.99), dt as f32);
                let inv_dt = if dt32 > 0.0 { 1.0 / dt32 } else { 0.0 };
                render_const_loop(&mut self.phase, dt, out, |p| {
                    pulse_blep_inv(p, dt32, inv_dt, w)
                });
            }
            OscWave::Triangle => {
                let dt32 = dt as f32;
                let inv_dt = if dt32 > 0.0 { 1.0 / dt32 } else { 0.0 };
                let (leak, scale, mut tri) =
                    ((1.0 - dt32).clamp(0.95, 0.9999), 4.0 * dt32, self.tri_state);
                render_const_loop(&mut self.phase, dt, out, |p| {
                    let sq = pulse_blep_inv(p, dt32, inv_dt, 0.5);
                    tri = (tri * leak + scale * sq).clamp(-1.0, 1.0);
                    tri
                });
                self.tri_state = tri;
            }
            OscWave::Noise => {
                for frame in out.iter_mut() {
                    let s = self.next_noise();
                    *frame = [s, s];
                }
                self.phase = (self.phase + dt * out.len() as f64).rem_euclid(1.0);
            }
            _ => {
                self.phase = kontra_dsp_core::simd::osc_sine_const(self.phase, dt, out);
            }
        }
    }

    /// Renders `out.len()` stereo frames with pre-allocated [`SynthWorkBuf`] state
    /// and host sample rate `sr` (zero heap allocations).
    #[inline]
    pub fn render_const_with_work(
        &mut self,
        work: &mut SynthWorkBuf,
        sr: f32,
        step: f64,
        out: &mut [[f32; 2]],
    ) {
        if let OscWave::Synth(core) = self.wave {
            render_synth_core(core, work, |_| step, sr, out);
        } else {
            self.render_const(step, out);
        }
    }

    /// Renders `out.len()` stereo frames with per-frame `step_at(i)`, pre-allocated
    /// [`SynthWorkBuf`] state, and host sample rate `sr` (zero heap allocations).
    pub fn render_with_work(
        &mut self,
        work: &mut SynthWorkBuf,
        sr: f32,
        step_at: impl Fn(u64) -> f64,
        out: &mut [[f32; 2]],
    ) {
        if let OscWave::Synth(core) = self.wave {
            render_synth_core(core, work, step_at, sr, out);
        } else {
            self.render(step_at, out);
        }
    }

    /// Renders `out.len()` stereo frames using per-frame voice step `step_at(i)`.
    pub fn render(&mut self, step_at: impl Fn(u64) -> f64, out: &mut [[f32; 2]]) {
        let mut phase = self.phase;
        match self.wave {
            OscWave::Sine => render_loop(&mut phase, step_at, out, |t, _| fast_sin_unit(t)),
            OscWave::Ramp => render_loop(&mut phase, step_at, out, |t, dt| {
                (2.0 * t - 1.0) - poly_blep(t, dt)
            }),
            OscWave::Saw => render_loop(&mut phase, step_at, out, |t, dt| {
                (1.0 - 2.0 * t) + poly_blep(t, dt)
            }),
            OscWave::Square { width } => {
                let w = width.clamp(0.01, 0.99);
                render_loop(&mut phase, step_at, out, |t, dt| pulse_blep(t, dt, w));
            }
            OscWave::Triangle => {
                let mut tri = self.tri_state;
                render_loop(&mut phase, step_at, out, |t, dt| {
                    let sq = pulse_blep(t, dt, 0.5);
                    let leak = (1.0 - dt).clamp(0.95, 0.9999);
                    tri = (tri * leak + 4.0 * dt * sq).clamp(-1.0, 1.0);
                    tri
                });
                self.tri_state = tri;
            }
            OscWave::Noise => render_loop(&mut phase, step_at, out, |_, _| self.next_noise()),
            _ => render_loop(&mut phase, step_at, out, |t, _| fast_sin_unit(t)),
        }
        self.phase = phase;
    }

    #[inline(always)]
    fn next_noise(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed = x;
        let unit = ((x >> 40) as f32) * (1.0 / ((1u32 << 24) as f32));
        unit * 2.0 - 1.0
    }
}

/// Quarter-wave Estrin polynomial for `sin(2*pi*t)` with `t in [0, 1)`.
#[inline(always)]
fn fast_sin_unit(t: f32) -> f32 {
    let mut u = if t >= 0.5 { t - 1.0 } else { t };
    if u > 0.25 {
        u = 0.5 - u;
    } else if u < -0.25 {
        u = -0.5 - u;
    }
    let x = u * TAU;
    let x2 = x * x;
    let x4 = x2 * x2;
    let lo = (-1.0 / 6.0) * x2 + 1.0;
    let mid = (-1.0 / 5_040.0) * x2 + (1.0 / 120.0);
    let hi = (-1.0 / 39_916_800.0) * x2 + (1.0 / 362_880.0);
    x * (lo + x4 * (mid + x4 * hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_oscillator_hits_target_frequency_and_unit_amplitude() {
        let rate = 48_000.0;
        let hz = 440.0;
        let step = hz / rate * OSC_PERIOD;
        let mut osc = Oscillator::new(OscWave::Sine, 0.0);
        let mut buf = [[0.0; 2]; 4800];
        osc.render(|_| step, &mut buf);

        let peak = buf.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        assert!((peak - 1.0).abs() < 1e-3, "peak {peak}");

        // Count rising zero crossings over 0.1 s (expected 44 cycles).
        let crossings = buf
            .windows(2)
            .filter(|w| w[0][0] <= 0.0 && w[1][0] > 0.0)
            .count();
        assert!((43..=45).contains(&crossings), "crossings {crossings}");
    }

    #[test]
    fn polyblep_waves_and_noise_produce_bounded_non_silent_audio() {
        let step = 440.0 / 48_000.0 * OSC_PERIOD;
        for wave in [
            OscWave::Saw,
            OscWave::Ramp,
            OscWave::Square { width: 0.25 },
            OscWave::Triangle,
            OscWave::Noise,
        ] {
            let mut osc = Oscillator::new(wave, 0.0);
            let mut buf = [[0.0; 2]; 512];
            osc.render(|_| step, &mut buf);
            let peak = buf.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
            assert!(peak > 0.2 && peak <= 1.05, "{wave:?}: peak {peak}");
            assert!(buf.iter().all(|f| f[0].is_finite() && f[0] == f[1]));
        }
    }
}
