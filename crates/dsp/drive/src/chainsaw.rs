//! Chainsaw high-gain HM-2 style dual-gyrator mid-grind distortion pedal.

use kontra_dsp_core::math::{fast_exp2_f32, fast_tanh_f32};
use kontra_dsp_core::{
    Biquad, Halfband, Side, Smoother, flush_f32 as flush32, high_pass, low_pass, peak, shelf,
};

use crate::stage::DcBlocker;

const SMOOTH_TAU_S: f32 = 0.005;

/// Parameters for [`Chainsaw`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChainsawSettings {
    /// Pre-clipping gain (`0.0..=1.0`).
    pub drive: f32,
    /// Low-end gyrator boost/cut (`-1.0..=+1.0`, centered around 88 Hz).
    pub low: f32,
    /// High-mid dual-gyrator buzzsaw boost/cut (`-1.0..=+1.0`, ~1.15 kHz & 2.05 kHz).
    pub high: f32,
    /// Output level (`0.0..=2.0`).
    pub level: f32,
    /// Dry/wet mix (`0.0..=1.0`).
    pub mix: f32,
    /// Collapse stereo input to dual-mono processing.
    pub mono: bool,
}

impl Default for ChainsawSettings {
    fn default() -> Self {
        Self {
            drive: 0.75,
            low: 0.5,
            high: 0.75,
            level: 1.0,
            mix: 1.0,
            mono: false,
        }
    }
}

#[inline(always)]
fn diode_clip(x: f32) -> f32 {
    // Asymmetric op-amp + silicon clipping pair.
    let pos = if x > 0.0 {
        fast_tanh_f32(x * 1.35) / 1.35
    } else {
        fast_tanh_f32(x * 0.95) / 0.95
    };
    let hard = pos.clamp(-0.85, 0.72);
    0.65 * pos + 0.35 * hard
}

/// 2x-oversampled HM-2 style chainsaw distortion with dual-peak gyrator EQ.
#[derive(Clone, Debug)]
pub struct Chainsaw {
    s: ChainsawSettings,
    rate: u32,
    oversample: Halfband,
    pre_hpf: Biquad,
    pre_emph: Biquad,
    eq_low: Biquad,
    eq_mid1: Biquad,
    eq_mid2: Biquad,
    post_lpf: Biquad,
    dc: DcBlocker,
    drive: Smoother,
    level: Smoother,
    mix: Smoother,
    drive_target: f32,
    level_target: f32,
    mix_target: f32,
}

impl Chainsaw {
    /// Creates a new [`Chainsaw`] pedal at `rate` Hz.
    #[must_use]
    pub fn new(s: ChainsawSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        let drive_target = calc_drive(s.drive);
        let level_target = s.level.clamp(0.0, 2.0);
        let mix_target = s.mix.clamp(0.0, 1.0);
        let mut c = Self {
            s,
            rate,
            oversample: Halfband::new(rate),
            pre_hpf: high_pass(42.0, 0.707, rate),
            pre_emph: peak(1250.0, 0.9, 5.5, rate),
            eq_low: peak(88.0, 1.1, 0.0, rate),
            eq_mid1: peak(1150.0, 2.0, 0.0, rate),
            eq_mid2: shelf(2050.0, 0.0, 0.85, Side::High, rate),
            post_lpf: low_pass(6800.0, 0.75, rate),
            dc: DcBlocker::new(0.996),
            drive: Smoother::new(drive_target, SMOOTH_TAU_S, rate_f),
            level: Smoother::new(level_target, SMOOTH_TAU_S, rate_f),
            mix: Smoother::new(mix_target, SMOOTH_TAU_S, rate_f),
            drive_target,
            level_target,
            mix_target,
        };
        c.retune_eq();
        c
    }

    /// Updates all settings without clearing filter state.
    pub fn set(&mut self, s: ChainsawSettings) {
        use kontra_dsp_core::finite_clamp;
        if self.s == s {
            return;
        }
        self.s = s;
        self.drive_target = calc_drive(finite_clamp(s.drive, 0.0, 1.0, 0.75));
        self.level_target = finite_clamp(s.level, 0.0, 2.0, 1.0);
        self.mix_target = finite_clamp(s.mix, 0.0, 1.0, 1.0);
        self.retune_eq();
    }

    /// Sets pre-clipping drive (`0.0..=1.0`).
    pub fn set_drive(&mut self, drive: f32) {
        self.s.drive = drive;
        self.drive_target = calc_drive(drive);
    }

    /// Sets low gyrator EQ (`-1.0..=+1.0`).
    pub fn set_low(&mut self, low: f32) {
        self.s.low = low;
        self.retune_eq();
    }

    /// Sets high-mid dual-gyrator EQ (`-1.0..=+1.0`).
    pub fn set_high(&mut self, high: f32) {
        self.s.high = high;
        self.retune_eq();
    }

    fn retune_eq(&mut self) {
        let low_db = kontra_dsp_core::finite_clamp(self.s.low, -1.0, 1.0, 0.0) * 16.0;
        let high = kontra_dsp_core::finite_clamp(self.s.high, -1.0, 1.0, 0.0);
        self.eq_low.retune(&peak(88.0, 1.1, low_db, self.rate));
        self.eq_mid1
            .retune(&peak(1150.0, 2.0, high * 15.0, self.rate));
        self.eq_mid2
            .retune(&shelf(2050.0, high * 10.0, 0.85, Side::High, self.rate));
    }

    /// Resets all internal filters and oversampler buffers.
    pub fn reset(&mut self) {
        self.oversample.reset();
        self.pre_hpf.reset();
        self.pre_emph.reset();
        self.eq_low.reset();
        self.eq_mid1.reset();
        self.eq_mid2.reset();
        self.post_lpf.reset();
        self.dc.reset();
        self.drive.snap(self.drive_target);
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
            self.pre_emph.process(chunk);

            let d_tgt = self.drive_target;
            let d_sm = &mut self.drive;
            let dc = &mut self.dc;
            let mut sub = 0usize;
            let mut drive = d_sm.get();
            self.oversample.process(chunk, |[xl, xr]| {
                if (sub & 1) == 0 {
                    drive = d_sm.tick(d_tgt);
                }
                sub += 1;
                dc.tick_stereo([
                    flush32(diode_clip(xl * drive)),
                    flush32(diode_clip(xr * drive)),
                ])
            });

            self.eq_low.process(chunk);
            self.eq_mid1.process(chunk);
            self.eq_mid2.process(chunk);
            self.post_lpf.process(chunk);

            for (f, d) in chunk.iter_mut().zip(dry_slice.iter()) {
                let lvl = self.level.tick(self.level_target) * 0.45;
                let w = self.mix.tick(self.mix_target);
                let inv = 1.0 - w;
                f[0] = flush32(inv * d[0] + w * f[0] * lvl);
                f[1] = flush32(inv * d[1] + w * f[1] * lvl);
            }
        }
    }
}

#[inline]
fn calc_drive(drive: f32) -> f32 {
    1.8 * fast_exp2_f32(5.2 * drive.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn sine_rms(s: ChainsawSettings, hz: f64) -> f64 {
        let mut p = Chainsaw::new(s, 48_000);
        let mut io: Vec<[f32; 2]> = (0..16_384)
            .map(|i| [0.2 * (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin() as f32; 2])
            .collect();
        p.process(&mut io);
        let tail = &io[8192..];
        (tail.iter().map(|f| f64::from(f[0]).powi(2)).sum::<f64>() / tail.len() as f64).sqrt()
    }

    #[test]
    fn chainsaw_gyrator_eq_boosts_signature_1k1_grind_and_88hz_thump() {
        let flat = ChainsawSettings {
            drive: 0.1,
            low: 0.0,
            high: 0.0,
            level: 1.0,
            mix: 1.0,
            mono: false,
        };
        let boosted = ChainsawSettings {
            low: 1.0,
            high: 1.0,
            ..flat
        };
        assert!(sine_rms(boosted, 1150.0) > sine_rms(flat, 1150.0) * 3.0);
        assert!(sine_rms(boosted, 88.0) > sine_rms(flat, 88.0) * 3.0);
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "Chainsaw",
            || Chainsaw::new(ChainsawSettings::default(), 48_000),
            512,
            1e-5,
        );
    }
}
