//! Electric-piano preamp DSP (`Suitcase`, `Mk1`, `Wurli`, `Tube`) with 3-band EQ & stereo vibrato.

use kontra_dsp_core::eq::{Side, shelf};
use kontra_dsp_core::math::{db_to_gain_f32, fast_sin_cos_cycles_f32, fast_tanh_f32};
use kontra_dsp_core::{
    Biquad, Halfband, Smoother, flush_f32 as flush32, high_pass, low_pass, peak,
};

use crate::stage::{DcBlocker, ToneStack3};

const SMOOTH_TAU_S: f32 = 0.005;

/// Preamp circuit voicing for [`EpPreamps`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EpPreampModel {
    /// Warm Suitcase dual-channel FET/op-amp preamp with stereo pan vibrato.
    #[default]
    Suitcase,
    /// Brighter Stage/Mk1 preamp with slight upper-mid chime.
    Mk1,
    /// Reed-piano preamp with 600 Hz bark and odd-harmonic grit.
    Wurli,
    /// Warm vintage tube preamp with even-harmonic bias asymmetry.
    Tube,
}

/// Parameters for [`EpPreamps`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EpPreampsSettings {
    /// Selected preamp circuit model.
    pub model: EpPreampModel,
    /// Hardware EQ circuit selector (`0` = off, `1..=5` = Passive/Suitcase/Mk1/Wurli/Electric-C).
    pub eq_mode: u8,
    /// Tremolo mode selector (`0` = off, `1..=6` = Mono/Suitcase/Wurli/Harmonic/TubeBias/WidePan).
    pub trem_mode: u8,
    /// Tremolo LFO waveform (`0` = Sine, `1` = Triangle, `2` = Square, `3` = SawUp, `4` = SawDown).
    pub trem_wave: u8,
    /// Preamp drive (`0.0..=1.0`).
    pub drive: f32,
    /// Bass shelf in dB (`-15.0..=+15.0`).
    pub bass_db: f32,
    /// Mid bell in dB (`-15.0..=+15.0`).
    pub mid_db: f32,
    /// Treble shelf in dB (`-15.0..=+15.0`).
    pub treble_db: f32,
    /// Passive bass cut/boost in dB (`-15.0..=+15.0`).
    pub passive_bass_db: f32,
    /// Electric-C brilliance high-shelf in dB (`-15.0..=+15.0`).
    pub brilliant_db: f32,
    /// Vibrato / tremolo speed in Hz (`0.1..=16.0`).
    pub trem_rate_hz: f32,
    /// Vibrato / tremolo depth (`0.0..=1.0`).
    pub trem_depth: f32,
    /// Stereo tremolo phase width (`0.0..=1.0`).
    pub trem_width: f32,
    /// True = opposite-phase L/R stereo autopan; false = mono amplitude tremolo.
    pub stereo_pan: bool,
    /// Output level in dB (`-40.0..=+24.0`).
    pub output_db: f32,
    /// Collapse stereo input before processing.
    pub mono: bool,
}

impl Default for EpPreampsSettings {
    fn default() -> Self {
        Self {
            model: EpPreampModel::Suitcase,
            eq_mode: 1,
            trem_mode: 2,
            trem_wave: 0,
            drive: 0.35,
            bass_db: 0.0,
            mid_db: 0.0,
            treble_db: 0.0,
            passive_bass_db: 0.0,
            brilliant_db: 0.0,
            trem_rate_hz: 4.5,
            trem_depth: 0.0,
            trem_width: 0.5,
            stereo_pan: true,
            output_db: 0.0,
            mono: false,
        }
    }
}

/// 2x-oversampled electric piano preamp with 3-band EQ and stereo suitcase vibrato.
#[derive(Clone, Debug)]
pub struct EpPreamps {
    s: EpPreampsSettings,
    rate: u32,
    oversample: Halfband,
    pre_hpf: Biquad,
    voicing_eq: Biquad,
    tonestack: ToneStack3,
    passive_bass: Biquad,
    brilliant_shelf: Biquad,
    harm_lp: Biquad,
    post_lpf: Biquad,
    dc: DcBlocker,
    drive: Smoother,
    depth: Smoother,
    output: Smoother,
    drive_target: f32,
    depth_target: f32,
    output_target: f32,
    phase: f64,
    phase_step: f64,
}

impl EpPreamps {
    /// Creates a new [`EpPreamps`] unit at `rate` Hz.
    #[must_use]
    pub fn new(s: EpPreampsSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        let drive_target = calc_drive(s.model, s.drive);
        let depth_target = s.trem_depth.clamp(0.0, 1.0);
        let output_target = db_to_gain_f32(s.output_db.clamp(-40.0, 24.0));
        let mut ep = Self {
            s,
            rate,
            oversample: Halfband::new(rate),
            pre_hpf: high_pass(32.0, 0.707, rate),
            voicing_eq: peak(600.0, 0.9, 0.0, rate),
            tonestack: ToneStack3::new(110.0, 650.0, 4200.0, rate),
            passive_bass: shelf(130.0, 0.0, 0.707, Side::Low, rate),
            brilliant_shelf: shelf(7200.0, 0.0, 0.707, Side::High, rate),
            harm_lp: low_pass(550.0, 0.707, rate),
            post_lpf: low_pass(14_500.0, 0.707, rate),
            dc: DcBlocker::at_rate(0.996, rate, 2),
            drive: Smoother::new(drive_target, SMOOTH_TAU_S, rate_f),
            depth: Smoother::new(depth_target, SMOOTH_TAU_S, rate_f),
            output: Smoother::new(output_target, SMOOTH_TAU_S, rate_f),
            drive_target,
            depth_target,
            output_target,
            phase: 0.0,
            phase_step: f64::from(s.trem_rate_hz.clamp(0.0, 25.0)) / f64::from(rate_f),
        };
        ep.retune_filters();
        ep
    }

    /// Updates all parameters without clearing audio state.
    pub fn set(&mut self, s: EpPreampsSettings) {
        use kontra_dsp_core::finite_clamp;
        if self.s == s {
            return;
        }
        self.s = s;
        self.drive_target = calc_drive(s.model, finite_clamp(s.drive, 0.0, 1.0, 0.4));
        self.depth_target = finite_clamp(s.trem_depth, 0.0, 1.0, 0.0);
        self.output_target = db_to_gain_f32(finite_clamp(s.output_db, -40.0, 24.0, 0.0));
        self.phase_step =
            f64::from(finite_clamp(s.trem_rate_hz, 0.0, 25.0, 4.0)) / f64::from(self.rate as f32);
        self.retune_filters();
    }

    /// Sets preamp model.
    pub fn set_model(&mut self, model: EpPreampModel) {
        self.s.model = model;
        self.drive_target = calc_drive(model, self.s.drive);
        self.retune_filters();
    }

    /// Sets drive (`0.0..=1.0`).
    pub fn set_drive(&mut self, drive: f32) {
        self.s.drive = drive;
        self.drive_target = calc_drive(self.s.model, drive);
    }

    /// Sets vibrato/tremolo depth (`0.0..=1.0`).
    pub fn set_trem_depth(&mut self, depth: f32) {
        self.s.trem_depth = depth;
        self.depth_target = depth.clamp(0.0, 1.0);
    }

    fn retune_filters(&mut self) {
        let (hz, q, db) = match self.s.model {
            EpPreampModel::Suitcase => (160.0, 0.7, 2.0),
            EpPreampModel::Mk1 => (2400.0, 0.8, 2.8),
            EpPreampModel::Wurli => (620.0, 1.1, 3.8),
            EpPreampModel::Tube => (220.0, 0.65, 2.4),
        };
        self.voicing_eq.retune(&peak(hz, q, db, self.rate));
        // 5 distinct hardware EQ circuit voicings (`eq_mode 1..=5`; `0` = bypassed flat).
        let (bass_hz, mid_hz, mid_q, treble_hz, bass_gain, mid_gain, treble_gain, pass_db, bril_db) =
            match self.s.eq_mode {
                0 => (110.0, 650.0, 0.85, 4200.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                1 => (
                    120.0,
                    600.0,
                    0.75,
                    3200.0,
                    self.s.bass_db,
                    self.s.mid_db * 0.7,
                    self.s.treble_db,
                    self.s.passive_bass_db,
                    0.0,
                ),
                2 => (
                    85.0,
                    480.0,
                    0.9,
                    4600.0,
                    self.s.bass_db * 1.15,
                    self.s.mid_db,
                    self.s.treble_db * 1.1,
                    self.s.passive_bass_db * 0.5,
                    0.0,
                ),
                3 => (
                    115.0,
                    780.0,
                    1.25,
                    2900.0,
                    self.s.bass_db,
                    self.s.mid_db * 1.1,
                    self.s.treble_db,
                    self.s.passive_bass_db * 0.5,
                    0.0,
                ),
                4 => (
                    155.0,
                    1050.0,
                    1.1,
                    5400.0,
                    self.s.bass_db * 0.9,
                    self.s.mid_db * 1.2,
                    self.s.treble_db * 1.05,
                    self.s.passive_bass_db * 0.4,
                    self.s.brilliant_db * 0.35,
                ),
                _ => (
                    95.0,
                    1350.0,
                    1.35,
                    3800.0,
                    self.s.bass_db,
                    self.s.mid_db,
                    self.s.treble_db,
                    self.s.passive_bass_db * 0.6,
                    self.s.brilliant_db,
                ),
            };
        self.tonestack.retune(
            bass_hz,
            bass_gain.clamp(-15.0, 15.0),
            mid_hz,
            mid_q,
            mid_gain.clamp(-15.0, 15.0),
            treble_hz,
            treble_gain.clamp(-15.0, 15.0),
            self.rate,
        );
        self.passive_bass.retune(&shelf(
            130.0,
            pass_db.clamp(-15.0, 15.0),
            0.707,
            Side::Low,
            self.rate,
        ));
        self.brilliant_shelf.retune(&shelf(
            7200.0,
            bril_db.clamp(-15.0, 15.0),
            0.707,
            Side::High,
            self.rate,
        ));
    }

    /// Resets filter, oversampler, and LFO states.
    pub fn reset(&mut self) {
        self.oversample.reset();
        self.pre_hpf.reset();
        self.voicing_eq.reset();
        self.tonestack.reset();
        self.passive_bass.reset();
        self.brilliant_shelf.reset();
        self.harm_lp.reset();
        self.post_lpf.reset();
        self.dc.reset();
        self.phase = 0.0;
        self.drive.snap(self.drive_target);
        self.depth.snap(self.depth_target);
        self.output.snap(self.output_target);
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        if self.s.mono {
            for f in io.iter_mut() {
                let m = 0.5 * (f[0] + f[1]);
                *f = [m, m];
            }
        }
        self.pre_hpf.process(io);
        self.voicing_eq.process(io);

        let bias = match self.s.model {
            EpPreampModel::Suitcase => 0.12,
            EpPreampModel::Mk1 => 0.06,
            EpPreampModel::Wurli => 0.22,
            EpPreampModel::Tube => 0.28,
        };
        let bias_offset = fast_tanh_f32(bias);
        let d_tgt = self.drive_target;
        let d_sm = &mut self.drive;
        let dc = &mut self.dc;
        let mut sub = 0usize;
        let mut drv = d_sm.get();

        self.oversample.process(io, |[xl, xr]| {
            if (sub & 1) == 0 {
                drv = d_sm.tick(d_tgt);
            }
            sub += 1;
            let inv = 1.0 / drv.max(1.0);
            let nl = (fast_tanh_f32(xl * drv + bias) - bias_offset) * inv;
            let nr = (fast_tanh_f32(xr * drv + bias) - bias_offset) * inv;
            dc.tick_stereo([flush32(nl), flush32(nr)])
        });

        self.tonestack.process(io);
        if self.s.eq_mode != 0 && self.s.passive_bass_db.abs() > 1e-4 {
            self.passive_bass.process(io);
        }
        if self.s.eq_mode >= 4 && self.s.brilliant_db.abs() > 1e-4 {
            self.brilliant_shelf.process(io);
        }
        self.post_lpf.process(io);

        let stereo_pan = self.s.stereo_pan;
        let trem_mode = self.s.trem_mode;
        let trem_wave = self.s.trem_wave;
        let width = self.s.trem_width.clamp(0.0, 1.0);
        for f in io {
            let dp = self.depth.tick(self.depth_target);
            let out = self.output.tick(self.output_target);
            if trem_mode != 0 && dp > 1e-5 && self.phase_step > 0.0 {
                let p_l = self.phase as f32;
                let phase_offset = match trem_mode {
                    1 | 3 | 5 => 0.0,
                    2 => 0.5 * width.max(0.15),
                    4 => 0.5 * width,
                    6 => 0.5 * (0.35 + 0.65 * width),
                    _ if stereo_pan => 0.5 * width.max(0.15),
                    _ => 0.0,
                };
                let p_r = (p_l + phase_offset).fract();
                let next = self.phase + self.phase_step;
                self.phase = if next >= 1.0 { next - 1.0 } else { next };
                let l_mod = eval_trem_wave(trem_wave, p_l);
                let r_mod = eval_trem_wave(trem_wave, p_r);
                match trem_mode {
                    // Optical harmonic tremolo: split lows and highs with opposite-phase modulation.
                    4 => {
                        let mut low = [*f];
                        self.harm_lp.process(&mut low);
                        let lo = low[0];
                        let hi = [f[0] - lo[0], f[1] - lo[1]];
                        let gl_lo = 1.0 - dp * 0.85 * l_mod;
                        let gl_hi = 1.0 - dp * 0.85 * (1.0 - l_mod);
                        let gr_lo = 1.0 - dp * 0.85 * r_mod;
                        let gr_hi = 1.0 - dp * 0.85 * (1.0 - r_mod);
                        f[0] = flush32((lo[0] * gl_lo + hi[0] * gl_hi) * out);
                        f[1] = flush32((lo[1] * gr_lo + hi[1] * gr_hi) * out);
                    }
                    // Wurli reed tremolo: gentler depth ceiling (~65%).
                    3 => {
                        let gl = 1.0 - dp * 0.65 * l_mod;
                        let gr = 1.0 - dp * 0.65 * r_mod;
                        f[0] = flush32(f[0] * gl * out);
                        f[1] = flush32(f[1] * gr * out);
                    }
                    // Tube bias tremolo: asymmetric squared-depth sag.
                    5 => {
                        let gl = 1.0 - dp * 0.90 * (l_mod * l_mod);
                        let gr = 1.0 - dp * 0.90 * (r_mod * r_mod);
                        f[0] = flush32(f[0] * gl * out);
                        f[1] = flush32(f[1] * gr * out);
                    }
                    // Wide stereo pan (mode 6) or Suitcase autopan (mode 2) or Mono amp (mode 1).
                    6 => {
                        let gl = 1.0 - dp * 0.95 * l_mod;
                        let gr = 1.0 - dp * 0.95 * r_mod;
                        f[0] = flush32(f[0] * gl * out);
                        f[1] = flush32(f[1] * gr * out);
                    }
                    _ => {
                        let gl = 1.0 - dp * 0.85 * l_mod;
                        let gr = 1.0 - dp * 0.85 * r_mod;
                        f[0] = flush32(f[0] * gl * out);
                        f[1] = flush32(f[1] * gr * out);
                    }
                }
            } else {
                f[0] = flush32(f[0] * out);
                f[1] = flush32(f[1] * out);
            }
        }
    }
}

/// Evaluates unipolar (`0.0..=1.0`) tremolo waveform for `wave in 0..=4` at `phase in 0.0..1.0`.
#[inline]
fn eval_trem_wave(wave: u8, phase: f32) -> f32 {
    let p = phase.fract();
    match wave {
        // Triangle
        1 => {
            if p < 0.5 {
                2.0 * p
            } else {
                2.0 * (1.0 - p)
            }
        }
        // Softened square / pulse
        2 => {
            let (s, _) = fast_sin_cos_cycles_f32(p);
            0.5 + 0.5 * fast_tanh_f32(6.0 * s)
        }
        // Saw up (ramp)
        3 => p,
        // Saw down (decay)
        4 => 1.0 - p,
        // Sine (0)
        _ => {
            let (_, c) = fast_sin_cos_cycles_f32(p);
            0.5 * (1.0 - c)
        }
    }
}

#[inline]
fn calc_drive(model: EpPreampModel, drive: f32) -> f32 {
    let base = match model {
        EpPreampModel::Suitcase => 1.2,
        EpPreampModel::Mk1 => 1.1,
        EpPreampModel::Wurli => 1.6,
        EpPreampModel::Tube => 1.8,
    };
    base * (1.0 + 5.5 * drive.clamp(0.0, 1.0).powi(2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    #[test]
    fn suitcase_stereo_vibrato_pans_between_left_and_right() {
        let mut ep = EpPreamps::new(
            EpPreampsSettings {
                model: EpPreampModel::Suitcase,
                drive: 0.4,
                trem_rate_hz: 4.0,
                trem_depth: 1.0,
                stereo_pan: true,
                ..EpPreampsSettings::default()
            },
            48_000,
        );
        let mut io: Vec<[f32; 2]> = (0..12_000)
            .map(|i| [0.3 * (std::f64::consts::TAU * 440.0 * i as f64 / 48_000.0).sin() as f32; 2])
            .collect();
        ep.process(&mut io);
        let max_lr = io[2000..]
            .iter()
            .map(|f| (f[0] - f[1]).abs())
            .fold(0.0f32, f32::max);
        assert!(max_lr > 0.15, "expected stereo pan diff, got {max_lr}");
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "EpPreamps",
            || EpPreamps::new(EpPreampsSettings::default(), 48_000),
            512,
            1e-5,
        );
    }
}
