//! A stereo pitch-detuning widener: a two-pole crossover splits the low band
//! (passed dry) from the high band, which is pitch-shifted down and up in a
//! Hann-windowed dual-tap cubic delay ring, staggered through stereo output
//! delay lines, spread across channels, and blended with the dry input.

use std::f32::consts::TAU;

use kontra_dsp_core::flush_f32 as flush;

/// Settings in physical units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StereoDetuneSettings {
    /// Crossover frequency between dry low band and detuned high band, Hz.
    pub split_hz: f32,
    /// Pitch ratio (`>= 1.0`): left detunes by `1/ratio`, right by `ratio`.
    pub ratio: f32,
    /// Stereo cross-spread, 0..=1.
    pub spread: f32,
    /// Wet/dry blend, 0..=1.
    pub mix: f32,
}

/// Stereo pitch-detuning widener processor. Zero allocations in `set`/`process`.
#[derive(Clone, Debug, PartialEq)]
pub struct StereoDetune {
    rate: f32,
    smooth: f32,
    split_coeff: f32,
    cur_split: f32,
    rates: [f32; 2],
    spread: f32,
    cur_spread: f32,
    mix: f32,
    cur_mix: f32,
    /// Cascaded one-pole crossover state per channel: `[lp1, lp2]`.
    lp: [[f32; 2]; 2],
    /// Main high-band pitch-shift ring and precomputed Hann window.
    grain: Box<[f32]>,
    window: Box<[f32]>,
    grain_write: usize,
    read_pos: [f32; 2],
    /// Stereo output delay rings for spatial decorrelation.
    out_ring: [Box<[f32]>; 2],
    out_write: usize,
    out_lags: [usize; 2],
    last: Option<StereoDetuneSettings>,
}

/// Wraps `pos` into `[0, len_f)` assuming `pos` is already within `[0, 2 * len_f)`.
#[inline(always)]
fn wrap_f32(pos: f32, len_f: f32) -> f32 {
    if pos >= len_f { pos - len_f } else { pos }
}

impl StereoDetune {
    /// Allocates pitch-shift and output delay rings for `rate`. Not real-time.
    #[must_use]
    pub fn new(s: StereoDetuneSettings, rate: u32) -> Self {
        let rate_f = rate.max(1) as f32;
        let grain_len = ((rate_f * 0.011_609_977).floor() as usize).max(16);
        let window: Box<[f32]> = (0..grain_len)
            .map(|i| 0.5 - 0.5 * (TAU * i as f32 / grain_len as f32).cos())
            .collect();
        let out_len = ((rate_f * 0.04).floor() as usize).max(16);
        let lag_long = ((out_len as f32) * 0.45).floor() as usize;
        let lag_short = lag_long / 2;
        let smooth = 1.0 - (-1.0 / (0.005 * rate_f)).exp();
        let mut unit = Self {
            rate: rate_f,
            smooth,
            split_coeff: 0.0,
            cur_split: 0.0,
            rates: [1.0, 1.0],
            spread: 0.5,
            cur_spread: 0.5,
            mix: 0.5,
            cur_mix: 0.5,
            lp: [[0.0; 2]; 2],
            grain: vec![0.0; grain_len].into_boxed_slice(),
            window,
            grain_write: 0,
            read_pos: [0.0, 0.0],
            out_ring: [
                vec![0.0; out_len].into_boxed_slice(),
                vec![0.0; out_len].into_boxed_slice(),
            ],
            out_write: 0,
            out_lags: [lag_short.max(1), lag_long.max(2)],
            last: None,
        };
        unit.set(s);
        unit.cur_split = unit.split_coeff;
        unit.cur_spread = unit.spread;
        unit.cur_mix = unit.mix;
        unit
    }

    /// Updates parameters without allocating.
    pub fn set(&mut self, s: StereoDetuneSettings) {
        if self.last == Some(s) {
            return;
        }
        self.last = Some(s);
        let hz = s.split_hz.clamp(20.0, 0.45 * self.rate);
        self.split_coeff = (TAU * hz / self.rate).clamp(0.0, 0.99);
        let ratio = s.ratio.clamp(1.0, 2.0);
        self.rates = [1.0 / ratio, ratio];
        self.spread = s.spread.clamp(0.0, 1.0);
        self.mix = s.mix.clamp(0.0, 1.0);
    }

    /// Clears all filter and delay state and snaps smoothers.
    pub fn reset(&mut self) {
        self.lp = [[0.0; 2]; 2];
        self.grain.fill(0.0);
        self.grain_write = 0;
        self.read_pos = [0.0, 0.0];
        for r in &mut self.out_ring {
            r.fill(0.0);
        }
        self.out_write = 0;
        self.cur_split = self.split_coeff;
        self.cur_spread = self.spread;
        self.cur_mix = self.mix;
    }

    /// Reads `grain` with 4-point Catmull-Rom cubic interpolation.
    /// Caller guarantees `pos` is in `[0, grain.len())` and `grain.len() >= 4`.
    #[inline(always)]
    fn cubic_read_wrapped(grain: &[f32], pos: f32) -> f32 {
        let len = grain.len();
        let i1 = (pos as usize).min(len - 1);
        let t = pos - i1 as f32;
        let i0 = if i1 == 0 { len - 1 } else { i1 - 1 };
        let i2 = if i1 + 1 == len { 0 } else { i1 + 1 };
        let i3 = if i2 + 1 == len { 0 } else { i2 + 1 };
        let y0 = grain.get(i0).copied().unwrap_or(0.0);
        let y1 = grain.get(i1).copied().unwrap_or(0.0);
        let y2 = grain.get(i2).copied().unwrap_or(0.0);
        let y3 = grain.get(i3).copied().unwrap_or(0.0);
        let a0 = (-0.5f32)
            .algebraic_mul(y0)
            .algebraic_add(1.5f32.algebraic_mul(y1))
            .algebraic_sub(1.5f32.algebraic_mul(y2))
            .algebraic_add(0.5f32.algebraic_mul(y3));
        let a1 = y0
            .algebraic_sub(2.5f32.algebraic_mul(y1))
            .algebraic_add(2.0f32.algebraic_mul(y2))
            .algebraic_sub(0.5f32.algebraic_mul(y3));
        let a2 = 0.5f32.algebraic_mul(y2.algebraic_sub(y0));
        a0.algebraic_mul(t)
            .algebraic_add(a1)
            .algebraic_mul(t)
            .algebraic_add(a2)
            .algebraic_mul(t)
            .algebraic_add(y1)
    }

    /// Processes stereo audio in place.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        let g_len = self.grain.len();
        let half = g_len / 2;
        let half_f = half as f32;
        let out_len = self.out_ring[0].len();
        if g_len < 4 || out_len < 2 {
            return;
        }
        let smooth = self.smooth;
        let g_len_f = g_len as f32;
        let lag0 = self.out_lags[0] % out_len;
        let lag1 = self.out_lags[1] % out_len;
        let [rate0, rate1] = self.rates;

        let still = |a: f32, b: f32| (a + smooth * (b - a)).to_bits() == a.to_bits();
        let settled = still(self.cur_split, self.split_coeff)
            && still(self.cur_spread, self.spread)
            && still(self.cur_mix, self.mix);

        let mut lp = self.lp;
        let mut grain_write = self.grain_write;
        let mut read_pos = self.read_pos;
        let mut out_write = self.out_write;
        let (out_l_ring, out_r_ring) = {
            let [r0, r1] = &mut self.out_ring;
            (&mut **r0, &mut **r1)
        };

        #[inline(always)]
        #[allow(clippy::too_many_arguments)]
        fn read_tap(
            grain: &[f32],
            window: &[f32],
            pos: &mut f32,
            rate: f32,
            gw_f: f32,
            half: usize,
            half_f: f32,
            g_len: usize,
            g_len_f: f32,
        ) -> f32 {
            let pos_a = *pos;
            let pos_b = wrap_f32(pos_a + half_f, g_len_f);
            let d_f = gw_f - pos_a;
            let dist_a = ((if d_f < 0.0 { d_f + g_len_f } else { d_f }) as usize).min(g_len - 1);
            let dist_b = if dist_a + half >= g_len {
                dist_a + half - g_len
            } else {
                dist_a + half
            };
            let wa = window.get(dist_a).copied().unwrap_or(0.5);
            let wb = window.get(dist_b).copied().unwrap_or(0.5);
            *pos = wrap_f32(pos_a + rate, g_len_f);
            wa.algebraic_mul(StereoDetune::cubic_read_wrapped(grain, pos_a))
                .algebraic_add(wb.algebraic_mul(StereoDetune::cubic_read_wrapped(grain, pos_b)))
        }

        let mut step_frame =
            |frame: &mut [f32; 2], c: f32, mix: f32, same: f32, cross: f32, dry_only: bool| {
                let [in_l, in_r] = *frame;
                let hp_l = in_l - lp[0][0] - lp[0][1];
                let lp1_l = flush(lp[0][0] + c * hp_l);
                let lp2_l = flush(lp[0][1] + c * lp1_l);
                lp[0] = [lp1_l, lp2_l];

                let hp_r = in_r - lp[1][0] - lp[1][1];
                let lp1_r = flush(lp[1][0] + c * hp_r);
                let lp2_r = flush(lp[1][1] + c * lp1_r);
                lp[1] = [lp1_r, lp2_r];

                if let Some(slot) = self.grain.get_mut(grain_write) {
                    *slot = 0.5 * ((in_l - lp2_l) + (in_r - lp2_r));
                }
                let gw_f = grain_write as f32;
                let sh0 = read_tap(
                    &self.grain,
                    &self.window,
                    &mut read_pos[0],
                    rate0,
                    gw_f,
                    half,
                    half_f,
                    g_len,
                    g_len_f,
                );
                let sh1 = read_tap(
                    &self.grain,
                    &self.window,
                    &mut read_pos[1],
                    rate1,
                    gw_f,
                    half,
                    half_f,
                    g_len,
                    g_len_f,
                );
                grain_write = if grain_write + 1 == g_len {
                    0
                } else {
                    grain_write + 1
                };

                let r_idx0 = if out_write >= lag0 {
                    out_write - lag0
                } else {
                    out_write + out_len - lag0
                };
                let r_idx1 = if out_write >= lag1 {
                    out_write - lag1
                } else {
                    out_write + out_len - lag1
                };
                let w0 = out_l_ring.get(r_idx0).copied().unwrap_or(0.0);
                let w1 = out_r_ring.get(r_idx1).copied().unwrap_or(0.0);
                if let Some(slot) = out_l_ring.get_mut(out_write) {
                    *slot = sh0;
                }
                if let Some(slot) = out_r_ring.get_mut(out_write) {
                    *slot = sh1;
                }
                out_write = if out_write + 1 == out_len {
                    0
                } else {
                    out_write + 1
                };

                if !dry_only {
                    let full_l = lp2_l + (same * w0 + cross * w1);
                    let full_r = lp2_r + (same * w1 + cross * w0);
                    *frame = [in_l + mix * (full_l - in_l), in_r + mix * (full_r - in_r)];
                }
            };

        if settled {
            let (c, mix) = (self.cur_split, self.cur_mix);
            let (same, cross) = (0.5 * (1.0 + self.cur_spread), 0.5 * (1.0 - self.cur_spread));
            let dry_only = mix == 0.0;
            for frame in io {
                step_frame(frame, c, mix, same, cross, dry_only);
            }
        } else {
            for frame in io {
                self.cur_split += smooth * (self.split_coeff - self.cur_split);
                self.cur_spread += smooth * (self.spread - self.cur_spread);
                self.cur_mix += smooth * (self.mix - self.cur_mix);
                let (same, cross) = (0.5 * (1.0 + self.cur_spread), 0.5 * (1.0 - self.cur_spread));
                step_frame(frame, self.cur_split, self.cur_mix, same, cross, false);
            }
        }

        self.lp = lp;
        self.grain_write = grain_write;
        self.read_pos = read_pos;
        self.out_write = out_write;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(split_hz: f32, ratio: f32, spread: f32, mix: f32) -> StereoDetuneSettings {
        StereoDetuneSettings {
            split_hz,
            ratio,
            spread,
            mix,
        }
    }

    #[test]
    fn zero_mix_passes_dry_and_nonzero_mix_widens_mono_highs() {
        let mut unit = StereoDetune::new(settings(200.0, 1.03, 1.0, 0.0), 48_000);
        let mut io: Vec<[f32; 2]> = (0..4096)
            .map(|n| {
                let v = (TAU * 1200.0 * n as f32 / 48_000.0).sin() * 0.5;
                [v, v]
            })
            .collect();
        let dry = io.clone();
        unit.process(&mut io);
        assert_eq!(io, dry, "mix=0 must pass dry identically");

        unit.set(settings(200.0, 1.03, 1.0, 1.0));
        let mut wet = dry.clone();
        unit.process(&mut wet);
        assert!(wet.iter().flatten().all(|v| v.is_finite()));
        let side_energy: f32 = wet[2048..]
            .iter()
            .map(|[l, r]| (l - r).powi(2))
            .sum::<f32>();
        assert!(
            side_energy > 1.0,
            "expected stereo widening, got side_energy={side_energy}"
        );
    }

    #[test]
    fn silence_stays_silent_and_reset_is_deterministic() {
        let mut unit = StereoDetune::new(settings(300.0, 1.02, 0.8, 0.7), 48_000);
        let mut silence = vec![[0.0; 2]; 2048];
        unit.process(&mut silence);
        assert!(silence.iter().flatten().all(|&v| v == 0.0));

        let input: Vec<[f32; 2]> = (0..2048)
            .map(|n| [(TAU * 880.0 * n as f32 / 48_000.0).sin() * 0.3; 2])
            .collect();
        unit.reset();
        let mut a = input.clone();
        unit.process(&mut a);
        unit.reset();
        let mut b = input;
        for chunk in b.chunks_mut(17) {
            unit.process(chunk);
        }
        assert_eq!(a, b, "block-size invariance after reset");
    }
}
