//! Three-band phase-aligned LR4 crossover + per-band [`Compressor`] (`SD3 Multiband Comp`).

use kontra_dsp_core::math::{db_to_gain_f32, gain_to_db_f32};
use kontra_dsp_core::{Biquad, Smoother, flush_f32, high_pass, low_pass};

use crate::compressor::{Compressor, Detector, Settings as CompressorSettings};
use crate::pole;

const SMOOTH_TAU_S: f32 = 0.005;
const SQRT_HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// Noise-floor gate cutoff in dB below which upward compression yields 0 dB boost.
const UPWARD_NOISE_FLOOR_DB: f32 = -72.0;
/// Width in dB of the smoothstep transition above [`UPWARD_NOISE_FLOOR_DB`].
const UPWARD_GATE_KNEE_DB: f32 = 6.0;
/// Linear amplitude corresponding to [`UPWARD_NOISE_FLOOR_DB`] (`10^(-72/20)`).
const UPWARD_NOISE_FLOOR_LIN: f32 = 2.511_886_4e-4;

/// Settings for a single band of [`MultibandComp`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandSettings {
    /// Per-band compressor configuration.
    pub comp: CompressorSettings,
    /// Post-compression band gain in dB (`-24.0..=+24.0`).
    pub gain_db: f32,
    /// Bypass this band's compressor (crossover and band gain still apply).
    pub bypass: bool,
    /// Solo this band (if any band has `solo = true`, only soloed bands play).
    pub solo: bool,
    /// Upward compression threshold in dB (`-60.0..=0.0`, default `-40.0`).
    pub upward_threshold_db: f32,
    /// Upward compression ratio (`1.0` = disabled/bit-identical downward-only, up to `100.0`).
    pub upward_ratio: f32,
    /// Maximum upward boost gain in dB (`0.0..=36.0`, default `18.0`).
    pub upward_max_gain_db: f32,
}

impl Default for BandSettings {
    fn default() -> Self {
        Self {
            comp: CompressorSettings {
                threshold_db: -18.0,
                ratio: 3.0,
                knee_db: 3.0,
                attack_ms: 10.0,
                release_ms: 120.0,
                makeup_db: 0.0,
                link: true,
                mix: 1.0,
                detector: Detector::Input,
                sidechain_hz: None,
            },
            gain_db: 0.0,
            bypass: false,
            solo: false,
            upward_threshold_db: -40.0,
            upward_ratio: 1.0,
            upward_max_gain_db: 18.0,
        }
    }
}

/// Parameters for [`MultibandComp`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultibandSettings {
    /// Low/mid LR4 crossover frequency in Hz.
    pub low_hz: f32,
    /// Mid/high LR4 crossover frequency in Hz.
    pub high_hz: f32,
    /// `[low, mid, high]` band configurations.
    pub bands: [BandSettings; 3],
    /// Global output makeup gain in dB (`-24.0..=+24.0`).
    pub output_db: f32,
    /// Dry/wet parallel mix (`0.0..=1.0`).
    pub mix: f32,
}

impl Default for MultibandSettings {
    fn default() -> Self {
        Self {
            low_hz: 160.0,
            high_hz: 2400.0,
            bands: [BandSettings::default(); 3],
            output_db: 0.0,
            mix: 1.0,
        }
    }
}

impl MultibandSettings {
    /// Clean-room 3-band OTT (over-the-top upward + downward) multiband dynamics preset.
    ///
    /// `depth` (`0.0..=1.0`) controls parallel wet mix and `time` (`0.1..=10.0`,
    /// `1.0` nominal) scales per-band attack and release ballistics.
    #[must_use]
    pub fn ott(depth: f32, time: f32) -> Self {
        let mix = if depth.is_finite() {
            depth.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let t = if time.is_finite() {
            time.clamp(0.1, 10.0)
        } else {
            1.0
        };
        let make_band =
            |down_thr: f32, up_thr: f32, atk_ms: f32, rel_ms: f32, gain_db: f32| BandSettings {
                comp: CompressorSettings {
                    threshold_db: down_thr,
                    ratio: 4.0,
                    knee_db: 3.0,
                    attack_ms: (atk_ms * t).clamp(0.1, 250.0),
                    release_ms: (rel_ms * t).clamp(2.0, 2000.0),
                    makeup_db: 0.0,
                    link: true,
                    mix: 1.0,
                    detector: Detector::Input,
                    sidechain_hz: None,
                },
                gain_db,
                bypass: false,
                solo: false,
                upward_threshold_db: up_thr,
                upward_ratio: 4.17,
                upward_max_gain_db: 24.0,
            };
        Self {
            low_hz: 88.3,
            high_hz: 2500.0,
            bands: [
                make_band(-33.8, -40.8, 48.0, 280.0, 5.2),
                make_band(-30.2, -41.8, 22.0, 280.0, 5.7),
                make_band(-35.5, -40.8, 13.0, 280.0, 10.3),
            ],
            output_db: 0.0,
            mix,
        }
    }
}

/// 2nd-order Butterworth all-pass matching the phase of an LR4 crossover at `hz`:
/// `H(s) = (s^2 - sqrt(2) s + 1) / (s^2 + sqrt(2) s + 1)`.
fn butterworth_allpass(hz: f32, rate: u32) -> Biquad {
    let rate = f64::from(rate.max(1));
    let fc = f64::from(hz).clamp(5.0, 0.48 * rate);
    let g = (std::f64::consts::PI * fc / rate).tan();
    let k = std::f64::consts::SQRT_2;
    let gg = g * g;
    Biquad::new([
        1.0 - k * g + gg,
        2.0 * (gg - 1.0),
        1.0 + k * g + gg,
        1.0 + k * g + gg,
        2.0 * (gg - 1.0),
        1.0 - k * g + gg,
    ])
}

/// Linkwitz-Riley 4th-order stage pair (two cascaded Q=0.7071 Butterworth sections).
#[derive(Clone, Debug)]
struct Lr4Pair {
    lp: [Biquad; 2],
    hp: [Biquad; 2],
}

impl Lr4Pair {
    fn new(hz: f32, rate: u32) -> Self {
        let c_lp = low_pass(hz, SQRT_HALF, rate);
        let c_hp = high_pass(hz, SQRT_HALF, rate);
        Self {
            lp: [c_lp.clone(), c_lp],
            hp: [c_hp.clone(), c_hp],
        }
    }

    fn retune(&mut self, hz: f32, rate: u32) {
        let c_lp = low_pass(hz, SQRT_HALF, rate);
        let c_hp = high_pass(hz, SQRT_HALF, rate);
        for f in &mut self.lp {
            f.retune(&c_lp);
        }
        for f in &mut self.hp {
            f.retune(&c_hp);
        }
    }

    fn reset(&mut self) {
        for f in &mut self.lp {
            f.reset();
        }
        for f in &mut self.hp {
            f.reset();
        }
    }

    fn split(&mut self, low: &mut [[f32; 2]], high: &mut [[f32; 2]]) {
        for f in &mut self.lp {
            f.process(low);
        }
        for f in &mut self.hp {
            f.process(high);
        }
    }
}

/// Phase-aligned 3-band Linkwitz-Riley LR4 multiband compressor with optional
/// per-band upward compression (OTT mode).
#[derive(Clone, Debug)]
pub struct MultibandComp {
    s: MultibandSettings,
    rate: u32,
    xover_low: Lr4Pair,
    xover_high: Lr4Pair,
    low_ap: Biquad,
    comps: [Compressor; 3],
    up_env: [f32; 3],
    up_boost_db: [f32; 3],
    up_att: [f32; 3],
    up_rel: [f32; 3],
    band_gain: [Smoother; 3],
    band_gain_target: [f32; 3],
    output: Smoother,
    mix: Smoother,
    output_target: f32,
    mix_target: f32,
}

impl MultibandComp {
    /// Creates a new [`MultibandComp`] at `rate` Hz.
    #[must_use]
    pub fn new(s: MultibandSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        let (low_hz, high_hz) = ordered_xovers(s.low_hz, s.high_hz, rate_f);
        let band_gain_target = s
            .bands
            .map(|b| db_to_gain_f32(b.gain_db.clamp(-24.0, 24.0)));
        let up_att = s.bands.map(|b| pole(b.comp.attack_ms, rate_f));
        let up_rel = s.bands.map(|b| pole(b.comp.release_ms, rate_f));
        let output_target = db_to_gain_f32(s.output_db.clamp(-24.0, 24.0));
        let mix_target = s.mix.clamp(0.0, 1.0);

        Self {
            s: MultibandSettings {
                low_hz,
                high_hz,
                mix: mix_target,
                ..s
            },
            rate,
            xover_low: Lr4Pair::new(low_hz, rate),
            xover_high: Lr4Pair::new(high_hz, rate),
            low_ap: butterworth_allpass(high_hz, rate),
            comps: [
                Compressor::new(s.bands[0].comp, rate),
                Compressor::new(s.bands[1].comp, rate),
                Compressor::new(s.bands[2].comp, rate),
            ],
            up_env: [0.0; 3],
            up_boost_db: [0.0; 3],
            up_att,
            up_rel,
            band_gain: [
                Smoother::new(band_gain_target[0], SMOOTH_TAU_S, rate_f),
                Smoother::new(band_gain_target[1], SMOOTH_TAU_S, rate_f),
                Smoother::new(band_gain_target[2], SMOOTH_TAU_S, rate_f),
            ],
            band_gain_target,
            output: Smoother::new(output_target, SMOOTH_TAU_S, rate_f),
            mix: Smoother::new(mix_target, SMOOTH_TAU_S, rate_f),
            output_target,
            mix_target,
        }
    }

    /// Updates all crossover, band compressor, gain, and mix settings at `rate` Hz.
    pub fn set(&mut self, s: MultibandSettings, rate: u32) {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        if rate != self.rate {
            self.rate = rate;
            for sm in &mut self.band_gain {
                sm.set_tau(SMOOTH_TAU_S, rate_f);
            }
            self.output.set_tau(SMOOTH_TAU_S, rate_f);
            self.mix.set_tau(SMOOTH_TAU_S, rate_f);
        }
        let (low_hz, high_hz) = ordered_xovers(s.low_hz, s.high_hz, rate_f);
        self.s = MultibandSettings {
            low_hz,
            high_hz,
            mix: s.mix.clamp(0.0, 1.0),
            ..s
        };
        self.xover_low.retune(low_hz, rate);
        self.xover_high.retune(high_hz, rate);
        self.low_ap.retune(&butterworth_allpass(high_hz, rate));
        for ((((((band, comp), up_att), up_rel), gain_tgt), up_env), up_boost) in self
            .s
            .bands
            .iter()
            .zip(self.comps.iter_mut())
            .zip(self.up_att.iter_mut())
            .zip(self.up_rel.iter_mut())
            .zip(self.band_gain_target.iter_mut())
            .zip(self.up_env.iter_mut())
            .zip(self.up_boost_db.iter_mut())
        {
            comp.set(band.comp, rate);
            *up_att = pole(band.comp.attack_ms, rate_f);
            *up_rel = pole(band.comp.release_ms, rate_f);
            *gain_tgt = db_to_gain_f32(band.gain_db.clamp(-24.0, 24.0));
            if band.bypass || band.upward_ratio <= 1.0 || band.upward_max_gain_db <= 0.0 {
                *up_env = 0.0;
                *up_boost = 0.0;
            }
        }
        self.output_target = db_to_gain_f32(s.output_db.clamp(-24.0, 24.0));
        self.mix_target = self.s.mix;
    }

    /// Sets crossover frequencies `(low_hz, high_hz)` in Hz.
    pub fn set_crossovers(&mut self, low_hz: f32, high_hz: f32, rate: u32) {
        let mut next = self.s;
        next.low_hz = low_hz;
        next.high_hz = high_hz;
        self.set(next, rate);
    }

    /// Sets configuration for band `idx` (`0` = low, `1` = mid, `2` = high).
    pub fn set_band(&mut self, idx: usize, band: BandSettings, rate: u32) {
        let mut next = self.s;
        if let Some(slot) = next.bands.get_mut(idx) {
            *slot = band;
            self.set(next, rate);
        }
    }

    /// Returns per-band gain reduction in dB `[low, mid, high]` (positive attenuation per L/R).
    #[must_use]
    pub fn reduction_db(&self) -> [[f32; 2]; 3] {
        [
            self.comps[0].reduction(),
            self.comps[1].reduction(),
            self.comps[2].reduction(),
        ]
    }

    /// Returns per-band signed dynamics gain change in dB `[low, mid, high]`
    /// (negative when compressing downward, positive during upward OTT boost, `0.0` at rest).
    #[inline]
    #[must_use]
    pub fn band_gain_reduction_db(&self) -> [f32; 3] {
        let mut out = [0.0f32; 3];
        for ((dst, comp), &up) in out
            .iter_mut()
            .zip(self.comps.iter())
            .zip(self.up_boost_db.iter())
        {
            let net = comp.gain_reduction_db() + up;
            *dst = if net.is_finite() { net } else { 0.0 };
        }
        out
    }

    /// Returns aggregate worst-case downward gain reduction in dB (`<= 0.0`, `0.0` at rest).
    #[inline]
    #[must_use]
    pub fn gain_reduction_db(&self) -> f32 {
        self.band_gain_reduction_db()
            .into_iter()
            .fold(0.0_f32, f32::min)
    }

    /// Clears crossover filters and all 3 band compressors.
    pub fn reset(&mut self) {
        self.xover_low.reset();
        self.xover_high.reset();
        self.low_ap.reset();
        for c in &mut self.comps {
            c.reset();
        }
        self.up_env = [0.0; 3];
        self.up_boost_db = [0.0; 3];
        for (sm, &tgt) in self.band_gain.iter_mut().zip(self.band_gain_target.iter()) {
            sm.snap(tgt);
        }
        self.output.snap(self.output_target);
        self.mix.snap(self.mix_target);
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        self.process_inner(io, None);
    }

    /// Processes stereo audio in place with an optional external sidechain `key`.
    pub fn process_sidechain(&mut self, io: &mut [[f32; 2]], key: &[[f32; 2]]) {
        self.process_inner(io, Some(key));
    }

    fn process_inner(&mut self, io: &mut [[f32; 2]], sidechain: Option<&[[f32; 2]]>) {
        if io.is_empty() {
            return;
        }
        const CHUNK: usize = 64;
        let mut dry = [[0.0f32; 2]; CHUNK];
        let mut low = [[0.0f32; 2]; CHUNK];
        let mut mid = [[0.0f32; 2]; CHUNK];
        let mut high = [[0.0f32; 2]; CHUNK];
        let mut key_buf = [[0.0f32; 2]; CHUNK];

        let any_solo = self.s.bands.iter().any(|b| b.solo);

        for (blk_idx, chunk) in io.chunks_mut(CHUNK).enumerate() {
            let n = chunk.len();
            let (Some(dry_s), Some(low_s), Some(mid_s), Some(high_s)) = (
                dry.get_mut(..n),
                low.get_mut(..n),
                mid.get_mut(..n),
                high.get_mut(..n),
            ) else {
                continue;
            };
            dry_s.copy_from_slice(chunk);
            low_s.copy_from_slice(chunk);
            mid_s.copy_from_slice(chunk);

            self.xover_low.split(low_s, mid_s);
            self.low_ap.process(low_s);
            high_s.copy_from_slice(mid_s);
            self.xover_high.split(mid_s, high_s);

            if let Some(sc) = sidechain {
                if let Some(ks) = key_buf.get_mut(..n) {
                    let base = blk_idx * CHUNK;
                    for (i, (dst, &aud)) in ks.iter_mut().zip(dry_s.iter()).enumerate() {
                        *dst = sc.get(base + i).copied().unwrap_or(aud);
                    }
                    if !self.s.bands[0].bypass {
                        self.comps[0].process_sidechain(low_s, ks);
                    }
                    if !self.s.bands[1].bypass {
                        self.comps[1].process_sidechain(mid_s, ks);
                    }
                    if !self.s.bands[2].bypass {
                        self.comps[2].process_sidechain(high_s, ks);
                    }
                }
            } else {
                if !self.s.bands[0].bypass {
                    self.comps[0].process(low_s);
                }
                if !self.s.bands[1].bypass {
                    self.comps[1].process(mid_s);
                }
                if !self.s.bands[2].bypass {
                    self.comps[2].process(high_s);
                }
            }

            self.apply_upward_band(0, low_s);
            self.apply_upward_band(1, mid_s);
            self.apply_upward_band(2, high_s);

            let m0 = !any_solo || self.s.bands[0].solo;
            let m1 = !any_solo || self.s.bands[1].solo;
            let m2 = !any_solo || self.s.bands[2].solo;

            for i in 0..n {
                let g0 = if m0 {
                    self.band_gain[0].tick(self.band_gain_target[0])
                } else {
                    0.0
                };
                let g1 = if m1 {
                    self.band_gain[1].tick(self.band_gain_target[1])
                } else {
                    0.0
                };
                let g2 = if m2 {
                    self.band_gain[2].tick(self.band_gain_target[2])
                } else {
                    0.0
                };
                let out_g = self.output.tick(self.output_target);
                let w = self.mix.tick(self.mix_target);
                let inv = 1.0 - w;

                let (Some(dst), Some(d), Some(l), Some(m), Some(h)) = (
                    chunk.get_mut(i),
                    dry_s.get(i),
                    low_s.get(i),
                    mid_s.get(i),
                    high_s.get(i),
                ) else {
                    continue;
                };
                let sum_l = (l[0] * g0 + m[0] * g1 + h[0] * g2) * out_g;
                let sum_r = (l[1] * g0 + m[1] * g1 + h[1] * g2) * out_g;
                dst[0] = flush_f32(inv * d[0] + w * sum_l);
                dst[1] = flush_f32(inv * d[1] + w * sum_r);
            }
        }
    }

    /// Applies clean-room soft-knee upward compression to one crossover band.
    ///
    /// Returns immediately without touching `band_io` when `upward_ratio <= 1.0`,
    /// preserving bit-identical output for all downward-only presets. Signals at
    /// or below [`UPWARD_NOISE_FLOOR_DB`] (`-72 dB`) receive zero boost so
    /// silence stays silent.
    #[inline]
    fn apply_upward_band(&mut self, idx: usize, band_io: &mut [[f32; 2]]) {
        let (Some(&band), Some(&att), Some(&rel), Some(env_slot), Some(boost_slot)) = (
            self.s.bands.get(idx),
            self.up_att.get(idx),
            self.up_rel.get(idx),
            self.up_env.get_mut(idx),
            self.up_boost_db.get_mut(idx),
        ) else {
            return;
        };
        let ratio = if band.upward_ratio.is_finite() {
            band.upward_ratio.clamp(1.0, 100.0)
        } else {
            1.0
        };
        let max_boost_db = if band.upward_max_gain_db.is_finite() {
            band.upward_max_gain_db.clamp(0.0, 36.0)
        } else {
            0.0
        };
        if band.bypass || ratio <= 1.0 || max_boost_db <= 0.0 {
            *env_slot = 0.0;
            *boost_slot = 0.0;
            return;
        }
        let thr_db = if band.upward_threshold_db.is_finite() {
            band.upward_threshold_db.clamp(-60.0, 0.0)
        } else {
            -40.0
        };
        let knee = if band.comp.knee_db.is_finite() {
            band.comp.knee_db.clamp(0.0, 24.0)
        } else {
            0.0
        };
        let half_k = 0.5 * knee;
        let inv_2k = if knee > 0.0 { 0.5 / knee } else { 0.0 };
        let slope = 1.0 - 1.0 / ratio;
        let mut env = *env_slot;
        let mut boost_db = *boost_slot;

        if env == 0.0 && boost_db == 0.0 && band_io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0) {
            return;
        }

        for frame in band_io.iter_mut() {
            let peak = frame[0].abs().max(frame[1].abs());
            let ec = if peak > env { att } else { rel };
            env += (peak - env) * ec;
            if env < 1e-12 {
                env = 0.0;
            }
            let target_boost = if env <= UPWARD_NOISE_FLOOR_LIN {
                0.0
            } else {
                let level_db = gain_to_db_f32(env);
                let under = thr_db - level_db;
                let eff_under = if knee <= 0.0 {
                    under.max(0.0)
                } else if under <= -half_k {
                    0.0
                } else if under >= half_k {
                    under
                } else {
                    let t = under + half_k;
                    t * t * inv_2k
                };
                let raw_boost = (eff_under * slope).min(max_boost_db);
                let gate = if level_db >= UPWARD_NOISE_FLOOR_DB + UPWARD_GATE_KNEE_DB {
                    1.0
                } else {
                    let t =
                        ((level_db - UPWARD_NOISE_FLOOR_DB) / UPWARD_GATE_KNEE_DB).clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                };
                raw_boost * gate
            };
            let bc = if target_boost > boost_db { att } else { rel };
            boost_db += (target_boost - boost_db) * bc;
            if boost_db < 1e-6 {
                boost_db = 0.0;
            }
            if boost_db > 0.0 {
                let g = db_to_gain_f32(boost_db);
                frame[0] *= g;
                frame[1] *= g;
            }
        }
        *env_slot = env;
        *boost_slot = boost_db;
    }
}

#[inline]
fn ordered_xovers(low_hz: f32, high_hz: f32, rate: f32) -> (f32, f32) {
    let low = low_hz.clamp(20.0, 0.40 * rate);
    let high = high_hz.clamp((low * 1.15).min(0.45 * rate), 0.45 * rate);
    (low, high)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn sine_gain_db(s: MultibandSettings, freq_hz: f64) -> f64 {
        let mut mb = MultibandComp::new(s, 48_000);
        let n = 96_000usize; // 2 s -> integer cycles at 1 s tail for >= 1 Hz probes
        let mut io: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                [0.2 * (std::f64::consts::TAU * freq_hz * i as f64 / 48_000.0).sin() as f32; 2]
            })
            .collect();
        let ref_pow: f64 = io[n / 2..].iter().map(|f| f64::from(f[0]).powi(2)).sum();
        mb.process(&mut io);
        let out_pow: f64 = io[n / 2..].iter().map(|f| f64::from(f[0]).powi(2)).sum();
        10.0 * (out_pow / ref_pow.max(1e-30)).log10()
    }

    #[test]
    fn lr4_three_band_crossover_sums_flat_within_0_01_db() {
        let mut s = MultibandSettings::default();
        for b in &mut s.bands {
            b.bypass = true;
        }
        for hz in [45.0, 160.0, 500.0, 2400.0, 8000.0, 15_000.0] {
            let err = sine_gain_db(s, hz).abs();
            assert!(err < 0.01, "LR4 sum @{hz}Hz err={err:.5} dB");
        }
    }

    #[test]
    fn independent_band_compression_and_solo_isolate_bands() {
        let mut s = MultibandSettings {
            low_hz: 200.0,
            high_hz: 2500.0,
            ..MultibandSettings::default()
        };
        s.bands[0].comp.threshold_db = -30.0;
        s.bands[0].comp.ratio = 10.0;
        s.bands[2].bypass = true;
        s.bands[1].bypass = true;

        // Low tone gets compressed heavily; high tone remains near 0 dB!
        let low_g = sine_gain_db(s, 70.0);
        let high_g = sine_gain_db(s, 6000.0);
        assert!(low_g < -8.0, "low should compress: {low_g:.2} dB");
        assert!(high_g.abs() < 0.25, "high should pass flat: {high_g:.2} dB");

        // Soloing mid band attenuates low & high by > 24 dB.
        s.bands[1].solo = true;
        assert!(sine_gain_db(s, 70.0) < -24.0);
        assert!(sine_gain_db(s, 700.0).abs() < 0.25);
        assert!(sine_gain_db(s, 6000.0) < -24.0);
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "MultibandComp",
            || MultibandComp::new(MultibandSettings::default(), 48_000),
            512,
            1e-5,
        );
    }
}
