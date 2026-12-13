//! Vintage germanium/silicon [`Fuzz`] and cascaded diode [`BigFuzz`] distortion DSP.

use kontra_dsp_core::eq::{Side, shelf};
use kontra_dsp_core::math::{fast_exp2_f32, fast_tanh_f32};
use kontra_dsp_core::{Biquad, Halfband, Smoother, flush_f32 as flush32, high_pass, low_pass};

use crate::stage::DcBlocker;

const SMOOTH_TAU_S: f32 = 0.005;

/// Parameters for [`Fuzz`] (two-transistor vintage Fuzz Face / Tone Bender topology).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FuzzSettings {
    /// Fuzz gain (`0.0..=1.0`).
    pub gain: f32,
    /// Post-fuzz tone low-pass darkening (`0.0` = dark ~900 Hz, `1.0` = open ~7.5 kHz).
    pub tone: f32,
    /// Independent post-fuzz low-shelf EQ in dB (`-18.0..=+18.0`).
    pub bass_db: f32,
    /// Independent post-fuzz high-shelf EQ in dB (`-18.0..=+18.0`).
    pub treble_db: f32,
    /// Transistor bias / voltage-starve gate (`0.0` = smooth, `1.0` = gated sputter).
    pub bias: f32,
    /// Output level (`0.0..=2.0`).
    pub level: f32,
    /// Dry/wet mix (`0.0..=1.0`).
    pub mix: f32,
    /// Collapse stereo input to dual-mono processing.
    pub mono: bool,
}

impl Default for FuzzSettings {
    fn default() -> Self {
        Self {
            gain: 0.7,
            tone: 0.65,
            bass_db: 0.0,
            treble_db: 0.0,
            bias: 0.25,
            level: 1.0,
            mix: 1.0,
            mono: false,
        }
    }
}

/// 2x-oversampled asymmetric transistor fuzz with optional voltage-starved gating.
#[derive(Clone, Debug)]
pub struct Fuzz {
    s: FuzzSettings,
    rate: u32,
    oversample: Halfband,
    pre_hpf: Biquad,
    tone_lpf: Biquad,
    bass_shelf: Biquad,
    treble_shelf: Biquad,
    dc: DcBlocker,
    gain: Smoother,
    bias: Smoother,
    level: Smoother,
    mix: Smoother,
    gain_target: f32,
    bias_target: f32,
    level_target: f32,
    mix_target: f32,
}

impl Fuzz {
    /// Creates a new [`Fuzz`] pedal at `rate` Hz.
    #[must_use]
    pub fn new(s: FuzzSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        let gain_target = 2.0 * fast_exp2_f32(5.5 * s.gain.clamp(0.0, 1.0));
        let bias_target = s.bias.clamp(0.0, 1.0);
        let level_target = s.level.clamp(0.0, 2.0);
        let mix_target = s.mix.clamp(0.0, 1.0);
        Self {
            s,
            rate,
            oversample: Halfband::new(rate),
            pre_hpf: high_pass(45.0, 0.707, rate),
            tone_lpf: low_pass(tone_hz(s.tone), 0.707, rate),
            bass_shelf: shelf(180.0, s.bass_db.clamp(-18.0, 18.0), 0.707, Side::Low, rate),
            treble_shelf: shelf(
                3200.0,
                s.treble_db.clamp(-18.0, 18.0),
                0.707,
                Side::High,
                rate,
            ),
            dc: DcBlocker::new(0.996),
            gain: Smoother::new(gain_target, SMOOTH_TAU_S, rate_f),
            bias: Smoother::new(bias_target, SMOOTH_TAU_S, rate_f),
            level: Smoother::new(level_target, SMOOTH_TAU_S, rate_f),
            mix: Smoother::new(mix_target, SMOOTH_TAU_S, rate_f),
            gain_target,
            bias_target,
            level_target,
            mix_target,
        }
    }

    /// Updates all settings without clearing filter state.
    pub fn set(&mut self, s: FuzzSettings) {
        if self.s == s {
            return;
        }
        self.s = s;
        self.gain_target = 2.0 * fast_exp2_f32(5.5 * s.gain.clamp(0.0, 1.0));
        self.bias_target = s.bias.clamp(0.0, 1.0);
        self.level_target = s.level.clamp(0.0, 2.0);
        self.mix_target = s.mix.clamp(0.0, 1.0);
        self.tone_lpf
            .retune(&low_pass(tone_hz(s.tone), 0.707, self.rate));
        self.bass_shelf.retune(&shelf(
            180.0,
            s.bass_db.clamp(-18.0, 18.0),
            0.707,
            Side::Low,
            self.rate,
        ));
        self.treble_shelf.retune(&shelf(
            3200.0,
            s.treble_db.clamp(-18.0, 18.0),
            0.707,
            Side::High,
            self.rate,
        ));
    }

    /// Sets fuzz gain (`0.0..=1.0`).
    pub fn set_gain(&mut self, gain: f32) {
        self.s.gain = gain;
        self.gain_target = 2.0 * fast_exp2_f32(5.5 * gain.clamp(0.0, 1.0));
    }

    /// Sets tone low-pass openness (`0.0..=1.0`).
    pub fn set_tone(&mut self, tone: f32) {
        self.s.tone = tone;
        self.tone_lpf
            .retune(&low_pass(tone_hz(tone), 0.707, self.rate));
    }

    /// Sets transistor bias/gate asymmetry (`0.0..=1.0`).
    pub fn set_bias(&mut self, bias: f32) {
        self.s.bias = bias;
        self.bias_target = bias.clamp(0.0, 1.0);
    }

    /// Clears internal filter and oversampler states.
    pub fn reset(&mut self) {
        self.oversample.reset();
        self.pre_hpf.reset();
        self.tone_lpf.reset();
        self.bass_shelf.reset();
        self.treble_shelf.reset();
        self.dc.reset();
        self.gain.snap(self.gain_target);
        self.bias.snap(self.bias_target);
        self.level.snap(self.level_target);
        self.mix.snap(self.mix_target);
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        const CHUNK: usize = 64;
        let mut dry = [[0.0f32; 2]; CHUNK];

        for chunk in io.chunks_mut(CHUNK) {
            let n = chunk.len();
            let Some(dry_slice) = dry.get_mut(..n) else {
                continue;
            };
            dry_slice.copy_from_slice(chunk);

            if self.s.mono {
                for f in chunk.iter_mut() {
                    let m = 0.5 * (f[0] + f[1]);
                    *f = [m, m];
                }
            }
            self.pre_hpf.process(chunk);

            let (g_t, b_t) = (self.gain_target, self.bias_target);
            let (g_s, b_s) = (&mut self.gain, &mut self.bias);
            let dc = &mut self.dc;
            let mut sub = 0usize;
            let (mut gain, mut bias) = (g_s.get(), b_s.get());

            self.oversample.process(chunk, |[xl, xr]| {
                if (sub & 1) == 0 {
                    gain = g_s.tick(g_t);
                    bias = b_s.tick(b_t);
                }
                sub += 1;
                let step = |x: f32| -> f32 {
                    let d = x * gain;
                    let gate = bias * 0.45;
                    let asym = 0.15 + bias * 0.55;
                    // Soft dead-zone gate at high bias creates sputtery starved-transistor decay.
                    let gated = if d.abs() < gate {
                        d * 0.12
                    } else {
                        d - d.signum() * (gate * 0.88)
                    };
                    let y = fast_tanh_f32(gated + asym) - fast_tanh_f32(asym);
                    flush32(y * 0.72)
                };
                dc.tick_stereo([step(xl), step(xr)])
            });

            self.tone_lpf.process(chunk);
            if self.s.bass_db.abs() > 1e-4 {
                self.bass_shelf.process(chunk);
            }
            if self.s.treble_db.abs() > 1e-4 {
                self.treble_shelf.process(chunk);
            }
            for (f, d) in chunk.iter_mut().zip(dry_slice.iter()) {
                let lvl = self.level.tick(self.level_target);
                let w = self.mix.tick(self.mix_target);
                let inv = 1.0 - w;
                f[0] = flush32(inv * d[0] + w * f[0] * lvl);
                f[1] = flush32(inv * d[1] + w * f[1] * lvl);
            }
        }
    }
}

#[inline]
fn tone_hz(tone: f32) -> f32 {
    900.0 * fast_exp2_f32(3.1 * tone.clamp(0.0, 1.0))
}

/// Parameters for [`BigFuzz`] (Big-Muff-style 4-stage diode clipper + passive mid-scoop tone stack).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BigFuzzSettings {
    /// Sustain / saturation gain (`0.0..=1.0`).
    pub sustain: f32,
    /// Passive tilt-scoop tone (`0.0` = bassy ~350 Hz, `0.5` = classic mid scoop, `1.0` = bright HP).
    pub tone: f32,
    /// Continuous post-tone low-shelf EQ in dB (`-18.0..=+18.0`).
    pub bass_db: f32,
    /// Continuous post-tone high-shelf EQ in dB (`-18.0..=+18.0`).
    pub treble_db: f32,
    /// Optional legacy bass boost switch (+3.5 dB low-end fullness).
    pub bass_boost: bool,
    /// Output level (`0.0..=2.0`).
    pub level: f32,
    /// Dry/wet mix (`0.0..=1.0`).
    pub mix: f32,
    /// Collapse stereo input to dual-mono processing.
    pub mono: bool,
}

impl Default for BigFuzzSettings {
    fn default() -> Self {
        Self {
            sustain: 0.75,
            tone: 0.5,
            bass_db: 0.0,
            treble_db: 0.0,
            bass_boost: false,
            level: 1.0,
            mix: 1.0,
            mono: false,
        }
    }
}

/// 2x-oversampled Big-Muff-style dual-stage diode fuzz with passive mid-scoop tone network.
#[derive(Clone, Debug)]
pub struct BigFuzz {
    s: BigFuzzSettings,
    rate: u32,
    oversample: Halfband,
    pre_hpf: Biquad,
    /// Crossfaded passive tone legs: 380 Hz LP and 1350 Hz HP.
    tone_lp: Biquad,
    tone_hp: Biquad,
    bass_shelf: Biquad,
    treble_shelf: Biquad,
    dc: DcBlocker,
    sustain: Smoother,
    tone: Smoother,
    level: Smoother,
    mix: Smoother,
    sustain_target: f32,
    tone_target: f32,
    level_target: f32,
    mix_target: f32,
    inter_lp: [f32; 2],
    inter_lp_a: f32,
}

impl BigFuzz {
    /// Creates a new [`BigFuzz`] unit at `rate` Hz.
    #[must_use]
    pub fn new(s: BigFuzzSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        let os_rate = 2.0 * rate_f;
        let sustain_target = 2.2 * fast_exp2_f32(5.4 * s.sustain.clamp(0.0, 1.0));
        let tone_target = s.tone.clamp(0.0, 1.0);
        let level_target = s.level.clamp(0.0, 2.0);
        let mix_target = s.mix.clamp(0.0, 1.0);

        let total_bass_db = (s.bass_db + if s.bass_boost { 3.5 } else { 0.0 }).clamp(-18.0, 18.0);
        let hpf_hz = if total_bass_db > 0.0 {
            (52.0 - 2.0 * total_bass_db).clamp(24.0, 52.0)
        } else {
            52.0
        };

        Self {
            s,
            rate,
            oversample: Halfband::new(rate),
            pre_hpf: high_pass(hpf_hz, 0.707, rate),
            tone_lp: low_pass(380.0, 0.707, rate),
            tone_hp: high_pass(1350.0, 0.707, rate),
            bass_shelf: shelf(150.0, total_bass_db, 0.707, Side::Low, rate),
            treble_shelf: shelf(
                3600.0,
                s.treble_db.clamp(-18.0, 18.0),
                0.707,
                Side::High,
                rate,
            ),
            dc: DcBlocker::new(0.996),
            sustain: Smoother::new(sustain_target, SMOOTH_TAU_S, rate_f),
            tone: Smoother::new(tone_target, SMOOTH_TAU_S, rate_f),
            level: Smoother::new(level_target, SMOOTH_TAU_S, rate_f),
            mix: Smoother::new(mix_target, SMOOTH_TAU_S, rate_f),
            sustain_target,
            tone_target,
            level_target,
            mix_target,
            inter_lp: [0.0; 2],
            inter_lp_a: 1.0 - (-std::f32::consts::TAU * 2400.0 / os_rate).exp(),
        }
    }

    /// Updates all settings without clearing filter state.
    pub fn set(&mut self, s: BigFuzzSettings) {
        use kontra_dsp_core::finite_clamp;
        if self.s == s {
            return;
        }
        let bass_changed = self.s.bass_boost != s.bass_boost || self.s.bass_db != s.bass_db;
        let treble_changed = self.s.treble_db != s.treble_db;
        self.s = s;
        self.sustain_target = 2.2 * fast_exp2_f32(5.4 * finite_clamp(s.sustain, 0.0, 1.0, 0.75));
        self.tone_target = finite_clamp(s.tone, 0.0, 1.0, 0.5);
        self.level_target = finite_clamp(s.level, 0.0, 2.0, 1.0);
        self.mix_target = finite_clamp(s.mix, 0.0, 1.0, 1.0);
        if bass_changed {
            let total_bass_db = (finite_clamp(s.bass_db, -18.0, 18.0, 0.0)
                + if s.bass_boost { 3.5 } else { 0.0 })
            .clamp(-18.0, 18.0);
            let hpf_hz = if total_bass_db > 0.0 {
                (52.0 - 2.0 * total_bass_db).clamp(24.0, 52.0)
            } else {
                52.0
            };
            self.pre_hpf.retune(&high_pass(hpf_hz, 0.707, self.rate));
            self.bass_shelf
                .retune(&shelf(150.0, total_bass_db, 0.707, Side::Low, self.rate));
        }
        if treble_changed {
            self.treble_shelf.retune(&shelf(
                3600.0,
                finite_clamp(s.treble_db, -18.0, 18.0, 0.0),
                0.707,
                Side::High,
                self.rate,
            ));
        }
    }

    /// Sets sustain drive (`0.0..=1.0`).
    pub fn set_sustain(&mut self, sustain: f32) {
        self.s.sustain = sustain;
        self.sustain_target = 2.2 * fast_exp2_f32(5.4 * sustain.clamp(0.0, 1.0));
    }

    /// Sets passive tone-stack balance (`0.0..=1.0`; `0.5` yields classic ~850 Hz mid scoop).
    pub fn set_tone(&mut self, tone: f32) {
        self.s.tone = tone;
        self.tone_target = tone.clamp(0.0, 1.0);
    }

    /// Resets all filter and oversampler states.
    pub fn reset(&mut self) {
        self.oversample.reset();
        self.pre_hpf.reset();
        self.tone_lp.reset();
        self.tone_hp.reset();
        self.bass_shelf.reset();
        self.treble_shelf.reset();
        self.dc.reset();
        self.inter_lp = [0.0; 2];
        self.sustain.snap(self.sustain_target);
        self.tone.snap(self.tone_target);
        self.level.snap(self.level_target);
        self.mix.snap(self.mix_target);
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        const CHUNK: usize = 64;
        let mut dry = [[0.0f32; 2]; CHUNK];
        let mut lp_buf = [[0.0f32; 2]; CHUNK];
        let mut hp_buf = [[0.0f32; 2]; CHUNK];

        for chunk in io.chunks_mut(CHUNK) {
            let n = chunk.len();
            let (Some(dry_s), Some(lp_s), Some(hp_s)) =
                (dry.get_mut(..n), lp_buf.get_mut(..n), hp_buf.get_mut(..n))
            else {
                continue;
            };
            dry_s.copy_from_slice(chunk);

            if self.s.mono {
                for f in chunk.iter_mut() {
                    let m = 0.5 * (f[0] + f[1]);
                    *f = [m, m];
                }
            }
            self.pre_hpf.process(chunk);

            let s_t = self.sustain_target;
            let s_sm = &mut self.sustain;
            let inter_lp = &mut self.inter_lp;
            let a = self.inter_lp_a;
            let dc = &mut self.dc;
            let mut sub = 0usize;
            let mut drv = s_sm.get();

            self.oversample.process(chunk, |[xl, xr]| {
                if (sub & 1) == 0 {
                    drv = s_sm.tick(s_t);
                }
                sub += 1;
                let mut out = [0.0f32; 2];
                for (ch, x) in [xl, xr].into_iter().enumerate() {
                    let Some(st) = inter_lp.get_mut(ch) else {
                        continue;
                    };
                    // Stage 1 hard-soft op-amp diode pair -> inter-stage LPF -> Stage 2 clip.
                    let y1 = fast_tanh_f32(x * drv);
                    *st = flush32(*st + (y1 - *st) * a);
                    let y2 = fast_tanh_f32(*st * 3.8);
                    if let Some(slot) = out.get_mut(ch) {
                        *slot = y2 * 0.85;
                    }
                }
                dc.tick_stereo(out)
            });

            lp_s.copy_from_slice(chunk);
            hp_s.copy_from_slice(chunk);
            self.tone_lp.process(lp_s);
            self.tone_hp.process(hp_s);

            for ((f, lp), hp) in chunk.iter_mut().zip(lp_s.iter()).zip(hp_s.iter()) {
                let t = self.tone.tick(self.tone_target);
                f[0] = (1.0 - t) * lp[0] + t * hp[0];
                f[1] = (1.0 - t) * lp[1] + t * hp[1];
            }
            if (self.s.bass_db + if self.s.bass_boost { 3.5 } else { 0.0 }).abs() > 1e-4 {
                self.bass_shelf.process(chunk);
            }
            if self.s.treble_db.abs() > 1e-4 {
                self.treble_shelf.process(chunk);
            }
            for (f, d) in chunk.iter_mut().zip(dry_s.iter()) {
                let lvl = self.level.tick(self.level_target) * 1.45;
                let w = self.mix.tick(self.mix_target);
                let inv = 1.0 - w;
                f[0] = flush32(inv * d[0] + w * f[0] * lvl);
                f[1] = flush32(inv * d[1] + w * f[1] * lvl);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn sine_rms<F: FnMut(&mut [[f32; 2]])>(mut proc_fn: F, hz: f64, amp: f32) -> f64 {
        let mut io: Vec<[f32; 2]> = (0..16_384)
            .map(|i| [amp * (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin() as f32; 2])
            .collect();
        proc_fn(&mut io);
        let tail = &io[8192..];
        (tail.iter().map(|f| f64::from(f[0]).powi(2)).sum::<f64>() / tail.len() as f64).sqrt()
    }

    #[test]
    fn fuzz_bias_gates_quiet_signals_and_big_fuzz_scoops_mids_at_noon() {
        let mut smooth_fuzz = Fuzz::new(
            FuzzSettings {
                gain: 0.3,
                bias: 0.0,
                ..FuzzSettings::default()
            },
            48_000,
        );
        let mut gated_fuzz = Fuzz::new(
            FuzzSettings {
                gain: 0.3,
                bias: 1.0,
                ..FuzzSettings::default()
            },
            48_000,
        );
        let r_smooth = sine_rms(|b| smooth_fuzz.process(b), 300.0, 0.03);
        let r_gated = sine_rms(|b| gated_fuzz.process(b), 300.0, 0.03);
        assert!(
            r_gated < r_smooth * 0.4,
            "gated={r_gated} smooth={r_smooth}"
        );

        let mut bf_low = BigFuzz::new(
            BigFuzzSettings {
                sustain: 0.0,
                tone: 0.5,
                ..BigFuzzSettings::default()
            },
            48_000,
        );
        let mut bf_mid = bf_low.clone();
        let mut bf_high = bf_low.clone();
        let low = sine_rms(|b| bf_low.process(b), 120.0, 0.02);
        let mid = sine_rms(|b| bf_mid.process(b), 750.0, 0.02);
        let high = sine_rms(|b| bf_high.process(b), 4000.0, 0.02);
        assert!(
            low > mid * 1.3 && high > mid * 1.3,
            "low={low} mid={mid} high={high}"
        );
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "Fuzz",
            || Fuzz::new(FuzzSettings::default(), 48_000),
            512,
            1e-5,
        );
        assert_block_invariant_and_finite(
            "BigFuzz",
            || BigFuzz::new(BigFuzzSettings::default(), 48_000),
            512,
            1e-5,
        );
    }
}
