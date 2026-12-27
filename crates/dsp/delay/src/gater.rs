//! Tempo-synced or free rhythmic amplitude gater with edge shaping, stutter
//! subdivision, internal white-noise injection, and input muting.
//!
//! Real-time safe: zero allocations on [`Gater::process`], per-sample parameter
//! smoothing, and deterministic LCG noise generation.

use kontra_dsp_core::math::fast_sin_cos_cycles_f32;

use crate::slice_buf::{BeatClock, Smoother, flush};

/// Settings for [`Gater`] in physical units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GaterSettings {
    /// Step rate in Hz (already resolved from BPM or tempo sync).
    pub rate_hz: f32,
    /// Gate duty cycle and edge smoothness, `0..=1`.
    pub shape: f32,
    /// Internal white-noise level injected before gating, `0..=1`.
    pub noise: f32,
    /// Wet share of the output, `0..=1`.
    pub mix: f32,
    /// Doubles the step rate for stutter accents.
    pub stutter: bool,
    /// Mutes the audio input into the gate so only gated noise passes.
    pub mute_input: bool,
    /// Engages rhythmic gating (when `false`, gate stays open).
    pub active: bool,
}

const SMOOTH_S: f32 = 0.012;
const NOISE_SCALE: f32 = 4.656_613e-10; // 2^-31

/// Real-time rhythmic stereo gater.
#[derive(Clone, Debug)]
pub struct Gater {
    s: GaterSettings,
    rate: f32,
    env_coeff: f32,
    clock: BeatClock,
    shape: Smoother,
    noise: Smoother,
    mix: Smoother,
    input_gain: Smoother,
    active_mix: Smoother,
    env: f32,
    lcg: u32,
    written: f32,
}

impl Gater {
    /// Initializes the gater. Real-time safe (no heap allocations).
    #[must_use]
    pub fn new(s: GaterSettings, rate: u32) -> Self {
        let rate_f = rate.max(1) as f32;
        let env_coeff = 1.0 - (-1.0 / (0.002 * rate_f)).exp();
        Self {
            s,
            rate: rate_f,
            env_coeff,
            clock: BeatClock::new(),
            shape: Smoother::new(s.shape.clamp(0.0, 1.0), SMOOTH_S, rate_f),
            noise: Smoother::new(s.noise.clamp(0.0, 1.0), SMOOTH_S, rate_f),
            mix: Smoother::new(s.mix.clamp(0.0, 1.0), SMOOTH_S, rate_f),
            input_gain: Smoother::new(if s.mute_input { 0.0 } else { 1.0 }, SMOOTH_S, rate_f),
            active_mix: Smoother::new(if s.active { 1.0 } else { 0.0 }, SMOOTH_S, rate_f),
            env: 1.0,
            lcg: 0x1234_5678,
            written: 0.0,
        }
    }

    /// Updates settings without allocation. Real-time.
    pub fn set(&mut self, s: GaterSettings) {
        self.s = s;
    }

    /// Maximum magnitude processed during the last block.
    #[must_use]
    pub fn written(&self) -> f32 {
        self.written
    }

    /// Advances the step clock during silence. Real-time.
    pub fn idle(&mut self, frames: usize) {
        let hz = self.effective_hz();
        self.clock.advance(frames, hz, 1.0 / f64::from(self.rate));
        self.written = 0.0;
    }

    #[inline]
    fn effective_hz(&self) -> f64 {
        let base = f64::from(kontra_dsp_core::finite_clamp(
            self.s.rate_hz,
            0.1,
            100.0,
            4.0,
        ));
        if self.s.stutter { base * 2.0 } else { base }
    }

    #[inline(always)]
    fn next_noise(&mut self) -> f32 {
        // Classic 32-bit LCG (x = x * 1103515245 + 12345).
        self.lcg = self.lcg.wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039);
        (self.lcg as i32) as f32 * NOISE_SCALE
    }

    /// Processes stereo audio in place. Zero allocations, real-time safe.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        let inv_rate = 1.0 / f64::from(self.rate);
        let env_coeff = self.env_coeff;
        let step_hz = self.effective_hz();
        let shape_t = kontra_dsp_core::finite_clamp(self.s.shape, 0.0, 1.0, 0.5);
        let noise_t = kontra_dsp_core::finite_clamp(self.s.noise, 0.0, 1.0, 0.0);
        let mix_t = kontra_dsp_core::finite_clamp(self.s.mix, 0.0, 1.0, 1.0);
        let in_t = if self.s.mute_input { 0.0 } else { 1.0 };
        let act_t = if self.s.active { 1.0 } else { 0.0 };

        let settled = (self.shape.get() - shape_t).abs() <= 1e-7
            && (self.noise.get() - noise_t).abs() <= 1e-7
            && (self.mix.get() - mix_t).abs() <= 1e-7
            && (self.input_gain.get() - in_t).abs() <= 1e-7
            && (self.active_mix.get() - act_t).abs() <= 1e-7;

        let mut peak = 0.0f32;

        if settled {
            let duty = 0.15 + 0.70 * shape_t;
            let r = (0.03 + 0.12 * shape_t)
                .min(0.45 * duty)
                .min(0.45 * (1.0 - duty))
                .max(1e-4);
            let fall_end = (duty + r).min(1.0);
            let inv_r = 0.5 / r;
            let inv_fall = 0.5 / (fall_end - duty).max(1e-4);
            let has_noise = noise_t > 1e-6;
            let noise_scale = noise_t * 0.25;
            let dry_g = 1.0 - mix_t;
            let mut env = self.env;

            if !has_noise && act_t == 1.0 && in_t == 1.0 && mix_t == 1.0 {
                for frame in io {
                    let (phase_f64, _) = self.clock.tick(step_hz, inv_rate);
                    let target =
                        gate_trapezoid_fast(phase_f64 as f32, duty, r, fall_end, inv_r, inv_fall);
                    env = flush(
                        env.algebraic_add((target.algebraic_sub(env)).algebraic_mul(env_coeff)),
                    );
                    let out_l = flush(frame[0].algebraic_mul(env));
                    let out_r = flush(frame[1].algebraic_mul(env));
                    peak = peak.max(out_l.abs()).max(out_r.abs());
                    *frame = [out_l, out_r];
                }
            } else if !has_noise {
                let wet_in = in_t * mix_t;
                for frame in io {
                    let [dry_l, dry_r] = *frame;
                    let (phase_f64, _) = self.clock.tick(step_hz, inv_rate);
                    let target =
                        gate_trapezoid_fast(phase_f64 as f32, duty, r, fall_end, inv_r, inv_fall);
                    env = flush(
                        env.algebraic_add((target.algebraic_sub(env)).algebraic_mul(env_coeff)),
                    );
                    let gate = 1.0 + (env - 1.0) * act_t;
                    let total_g = dry_g.algebraic_add(wet_in.algebraic_mul(gate));
                    let out_l = flush(dry_l.algebraic_mul(total_g));
                    let out_r = flush(dry_r.algebraic_mul(total_g));
                    peak = peak.max(out_l.abs()).max(out_r.abs());
                    *frame = [out_l, out_r];
                }
            } else {
                for frame in io {
                    let [dry_l, dry_r] = *frame;
                    let (phase_f64, _) = self.clock.tick(step_hz, inv_rate);
                    let target =
                        gate_trapezoid_fast(phase_f64 as f32, duty, r, fall_end, inv_r, inv_fall);
                    env = flush(
                        env.algebraic_add((target.algebraic_sub(env)).algebraic_mul(env_coeff)),
                    );
                    let gate = 1.0 + (env - 1.0) * act_t;
                    let n_l = self.next_noise() * noise_scale;
                    let n_r = self.next_noise() * noise_scale;
                    let wet_l = (dry_l * in_t + n_l) * gate;
                    let wet_r = (dry_r * in_t + n_r) * gate;
                    let out_l = flush(dry_l + (wet_l - dry_l) * mix_t);
                    let out_r = flush(dry_r + (wet_r - dry_r) * mix_t);
                    peak = peak.max(out_l.abs()).max(out_r.abs());
                    *frame = [out_l, out_r];
                }
            }
            self.env = env;
            self.written = peak;
            return;
        }

        for frame in io {
            let [dry_l, dry_r] = *frame;
            let (phase_f64, _) = self.clock.tick(step_hz, inv_rate);
            let phase = phase_f64 as f32;

            let shape = self.shape.tick(shape_t);
            let noise_amt = self.noise.tick(noise_t);
            let mix = self.mix.tick(mix_t);
            let in_gain = self.input_gain.tick(in_t);
            let act = self.active_mix.tick(act_t);

            let duty = 0.15 + 0.70 * shape;
            let r = (0.03 + 0.12 * shape)
                .min(0.45 * duty)
                .min(0.45 * (1.0 - duty))
                .max(1e-4);
            let fall_end = (duty + r).min(1.0);
            let target_gate = gate_trapezoid_fast(
                phase,
                duty,
                r,
                fall_end,
                0.5 / r,
                0.5 / (fall_end - duty).max(1e-4),
            );

            self.env = flush(self.env + (target_gate - self.env) * env_coeff);
            let gate = 1.0 + (self.env - 1.0) * act;

            let (n_l, n_r) = if noise_amt > 1e-6 {
                let s = noise_amt * 0.25;
                (self.next_noise() * s, self.next_noise() * s)
            } else {
                (0.0, 0.0)
            };

            let wet_l = (dry_l * in_gain + n_l) * gate;
            let wet_r = (dry_r * in_gain + n_r) * gate;

            let out_l = flush(dry_l + (wet_l - dry_l) * mix);
            let out_r = flush(dry_r + (wet_r - dry_r) * mix);
            peak = peak.max(out_l.abs()).max(out_r.abs());
            *frame = [out_l, out_r];
        }
        self.written = peak;
    }
}

/// Smooth raised-cosine trapezoidal gate on `phase` in `[0, 1)` whose
/// half-amplitude width equals `duty`, using `fast_sin_cos_cycles_f32` (`cos(pi*u) = cos(2*pi*(0.5*u))`).
#[inline(always)]
fn gate_trapezoid_fast(
    phase: f32,
    duty: f32,
    r: f32,
    fall_end: f32,
    inv_r_half: f32,
    inv_fall_half: f32,
) -> f32 {
    if phase < r {
        0.5 * (1.0 - fast_sin_cos_cycles_f32(phase * inv_r_half).1)
    } else if phase < duty {
        1.0
    } else if phase < fall_end {
        let c = fast_sin_cos_cycles_f32((phase - duty) * inv_fall_half).1;
        0.5 * (1.0 + c)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gater_enforces_exact_tempo_locked_duty_cycle() {
        let mut g = Gater::new(
            GaterSettings {
                rate_hz: 2.0,
                shape: 0.5,
                noise: 0.0,
                mix: 1.0,
                stutter: false,
                mute_input: false,
                active: true,
            },
            48_000,
        );
        let mut io = vec![[1.0f32; 2]; 48_000];
        g.process(&mut io);
        assert!(io[30_000][0] > 0.95, "open {}", io[30_000][0]);
        assert!(io[42_000][0] < 0.02, "closed {}", io[42_000][0]);
        let open_count = io[24_000..48_000].iter().filter(|f| f[0] > 0.5).count();
        let ratio = open_count as f32 / 24_000.0;
        assert!((ratio - 0.5).abs() < 0.05, "duty ratio {ratio}");
    }

    #[test]
    fn stutter_doubles_gater_pulse_rate() {
        let mut g = Gater::new(
            GaterSettings {
                rate_hz: 2.0,
                shape: 0.5,
                noise: 0.0,
                mix: 1.0,
                stutter: true,
                mute_input: false,
                active: true,
            },
            48_000,
        );
        let mut io = vec![[1.0f32; 2]; 48_000];
        g.process(&mut io);
        let rising_edges = io
            .windows(2)
            .filter(|w| w[0][0] <= 0.5 && w[1][0] > 0.5)
            .count();
        assert!((3..=4).contains(&rising_edges), "edges {rising_edges}");
    }
}
