//! Dual nonlinear Sallen-Key filter (`Dual SKF`: series or parallel HP + LP).

use kontra_dsp_core::Smoother;

use crate::sallen_key::SallenKey;

const SKF_CURVE: [f32; 2] = [2.065_561, 1.749_079];
const SMOOTH_TAU_S: f32 = 0.005;
const CHUNK: usize = 64;

/// Routing between the high-pass and low-pass Sallen-Key sections in [`DualSkf`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DualSkfRouting {
    /// High-pass feeds low-pass in series (band-pass when `hp_hz < lp_hz`).
    #[default]
    Series,
    /// High-pass and low-pass run in parallel and blend according to `mix`.
    Parallel,
}

/// Parameters for [`DualSkf`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DualSkfSettings {
    /// High-pass cutoff frequency in Hz.
    pub hp_hz: f32,
    /// Low-pass cutoff frequency in Hz.
    pub lp_hz: f32,
    /// High-pass resonance (`0.0..=1.0`).
    pub hp_res: f32,
    /// Low-pass resonance (`0.0..=1.0`).
    pub lp_res: f32,
    /// Circuit drive into each Sallen-Key saturator (`>= 0.1`).
    pub drive: f32,
    /// Parallel HP-to-LP balance (`0.0` = HP only, `0.5` = equal, `1.0` = LP only).
    pub mix: f32,
    /// Series vs parallel routing.
    pub routing: DualSkfRouting,
    /// Output linear gain.
    pub gain: f32,
}

impl Default for DualSkfSettings {
    fn default() -> Self {
        Self {
            hp_hz: 60.0,
            lp_hz: 12_000.0,
            hp_res: 0.0,
            lp_res: 0.0,
            drive: 1.0,
            mix: 0.5,
            routing: DualSkfRouting::Series,
            gain: 1.0,
        }
    }
}

/// Dual resonant nonlinear Sallen-Key filter (HP + LP in series or parallel).
#[derive(Clone, Debug, PartialEq)]
pub struct DualSkf {
    settings: DualSkfSettings,
    rate: f32,
    hp: SallenKey,
    lp: SallenKey,
    hp_hz: Smoother,
    lp_hz: Smoother,
    hp_res: Smoother,
    lp_res: Smoother,
    drive: Smoother,
    mix: Smoother,
    gain: Smoother,
}

impl DualSkf {
    /// Creates a new [`DualSkf`] initialized at `rate` Hz.
    #[must_use]
    pub fn new(settings: DualSkfSettings, rate: u32) -> Self {
        let rate_f = rate.max(1) as f32;
        let max_hz = (0.48 * rate_f).max(10.0);
        let hp_hz = settings.hp_hz.clamp(10.0, max_hz);
        let lp_hz = settings.lp_hz.clamp(10.0, max_hz);
        let hp_res = settings.hp_res.clamp(0.0, 1.0);
        let lp_res = settings.lp_res.clamp(0.0, 1.0);
        let drive = settings.drive.max(0.05);
        let mix = settings.mix.clamp(0.0, 1.0);
        let gain = settings.gain;

        let mut hp = SallenKey::new(0.0, SKF_CURVE);
        let mut lp = SallenKey::new(1.0, SKF_CURVE);
        hp.tune(f64::from(hp_hz), f64::from(rate_f), f64::from(hp_res));
        lp.tune(f64::from(lp_hz), f64::from(rate_f), f64::from(lp_res));

        Self {
            settings: DualSkfSettings {
                hp_hz,
                lp_hz,
                hp_res,
                lp_res,
                drive,
                mix,
                ..settings
            },
            rate: rate_f,
            hp,
            lp,
            hp_hz: Smoother::new(hp_hz, SMOOTH_TAU_S, rate_f),
            lp_hz: Smoother::new(lp_hz, SMOOTH_TAU_S, rate_f),
            hp_res: Smoother::new(hp_res, SMOOTH_TAU_S, rate_f),
            lp_res: Smoother::new(lp_res, SMOOTH_TAU_S, rate_f),
            drive: Smoother::new(drive, SMOOTH_TAU_S, rate_f),
            mix: Smoother::new(mix, SMOOTH_TAU_S, rate_f),
            gain: Smoother::new(gain, SMOOTH_TAU_S, rate_f),
        }
    }

    /// Updates all settings at `rate` Hz without clearing state.
    pub fn set(&mut self, settings: DualSkfSettings, rate: u32) {
        let rate_f = rate.max(1) as f32;
        if (rate_f - self.rate).abs() > 0.5 {
            self.rate = rate_f;
            self.hp_hz.set_tau(SMOOTH_TAU_S, rate_f);
            self.lp_hz.set_tau(SMOOTH_TAU_S, rate_f);
            self.hp_res.set_tau(SMOOTH_TAU_S, rate_f);
            self.lp_res.set_tau(SMOOTH_TAU_S, rate_f);
            self.drive.set_tau(SMOOTH_TAU_S, rate_f);
            self.mix.set_tau(SMOOTH_TAU_S, rate_f);
            self.gain.set_tau(SMOOTH_TAU_S, rate_f);
        }
        let max_hz = (0.48 * rate_f).max(10.0);
        self.settings = DualSkfSettings {
            hp_hz: settings.hp_hz.clamp(10.0, max_hz),
            lp_hz: settings.lp_hz.clamp(10.0, max_hz),
            hp_res: settings.hp_res.clamp(0.0, 1.0),
            lp_res: settings.lp_res.clamp(0.0, 1.0),
            drive: settings.drive.max(0.05),
            mix: settings.mix.clamp(0.0, 1.0),
            ..settings
        };
    }

    /// Sets the high-pass cutoff in Hz.
    pub fn set_hp_hz(&mut self, hz: f32, rate: u32) {
        let mut s = self.settings;
        s.hp_hz = hz;
        self.set(s, rate);
    }

    /// Sets the low-pass cutoff in Hz.
    pub fn set_lp_hz(&mut self, hz: f32, rate: u32) {
        let mut s = self.settings;
        s.lp_hz = hz;
        self.set(s, rate);
    }

    /// Sets the high-pass resonance (`0.0..=1.0`).
    pub fn set_hp_res(&mut self, res: f32) {
        self.settings.hp_res = res.clamp(0.0, 1.0);
    }

    /// Sets the low-pass resonance (`0.0..=1.0`).
    pub fn set_lp_res(&mut self, res: f32) {
        self.settings.lp_res = res.clamp(0.0, 1.0);
    }

    /// Sets the nonlinear circuit drive.
    pub fn set_drive(&mut self, drive: f32) {
        self.settings.drive = drive.max(0.05);
    }

    /// Sets the routing mode (`Series` or `Parallel`).
    pub fn set_routing(&mut self, routing: DualSkfRouting) {
        self.settings.routing = routing;
    }

    fn is_settled(&self) -> bool {
        (self.hp_hz.get() - self.settings.hp_hz).abs() < 1e-4
            && (self.lp_hz.get() - self.settings.lp_hz).abs() < 1e-4
            && (self.hp_res.get() - self.settings.hp_res).abs() < 1e-5
            && (self.lp_res.get() - self.settings.lp_res).abs() < 1e-5
            && (self.drive.get() - self.settings.drive).abs() < 1e-5
            && (self.mix.get() - self.settings.mix).abs() < 1e-5
            && (self.gain.get() - self.settings.gain).abs() < 1e-5
    }

    fn process_block(&mut self, chunk: &mut [[f32; 2]], p: DualSkfSettings) {
        self.hp.tune(
            f64::from(p.hp_hz),
            f64::from(self.rate),
            f64::from(p.hp_res),
        );
        self.lp.tune(
            f64::from(p.lp_hz),
            f64::from(self.rate),
            f64::from(p.lp_res),
        );
        let drive = f64::from(p.drive);

        match p.routing {
            DualSkfRouting::Series => {
                self.hp.process(chunk, drive);
                self.lp.process(chunk, drive);
                if (p.gain - 1.0).abs() > 1e-6 {
                    for frame in chunk {
                        frame[0] *= p.gain;
                        frame[1] *= p.gain;
                    }
                }
            }
            DualSkfRouting::Parallel => {
                let mut lp_buf = [[0.0f32; 2]; CHUNK];
                let n = chunk.len();
                if let Some(dst) = lp_buf.get_mut(..n) {
                    dst.copy_from_slice(chunk);
                    self.hp.process(chunk, drive);
                    self.lp.process(dst, drive);
                    let w_lp = p.mix * p.gain;
                    let w_hp = (1.0 - p.mix) * p.gain;
                    for (h, l) in chunk.iter_mut().zip(dst.iter()) {
                        h[0] = h[0] * w_hp + l[0] * w_lp;
                        h[1] = h[1] * w_hp + l[1] * w_lp;
                    }
                }
            }
        }
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let settled = self.is_settled();
        if settled && self.is_silent() && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0) {
            return;
        }

        if settled {
            let s = self.settings;
            for chunk in io.chunks_mut(CHUNK) {
                self.process_block(chunk, s);
            }
            return;
        }

        // Control-rate sub-blocks when sweeping so block sizes stay coherent yet click-free.
        for frame in io.chunks_mut(1) {
            let p = DualSkfSettings {
                hp_hz: self.hp_hz.tick(self.settings.hp_hz),
                lp_hz: self.lp_hz.tick(self.settings.lp_hz),
                hp_res: self.hp_res.tick(self.settings.hp_res),
                lp_res: self.lp_res.tick(self.settings.lp_res),
                drive: self.drive.tick(self.settings.drive),
                mix: self.mix.tick(self.settings.mix),
                routing: self.settings.routing,
                gain: self.gain.tick(self.settings.gain),
            };
            self.process_block(frame, p);
        }
    }

    /// Returns `true` when both Sallen-Key stages are quiet.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.hp.is_silent() && self.lp.is_silent()
    }

    /// Clears both filter stages.
    pub fn reset(&mut self) {
        self.hp.reset();
        self.lp.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn sine_gain_db(settings: DualSkfSettings, freq_hz: f64, level: f32) -> f64 {
        let mut f = DualSkf::new(settings, 48_000);
        let n = 24_000usize;
        let mut buf: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                [level * (std::f64::consts::TAU * freq_hz * i as f64 / 48_000.0).sin() as f32; 2]
            })
            .collect();
        let ref_pow: f64 = buf[n / 2..].iter().map(|s| f64::from(s[0]).powi(2)).sum();
        f.process(&mut buf);
        let out_pow: f64 = buf[n / 2..].iter().map(|s| f64::from(s[0]).powi(2)).sum();
        10.0 * (out_pow / ref_pow.max(1e-30)).log10()
    }

    #[test]
    fn series_forms_resonant_bandpass_and_parallel_creates_notch_between_cutoffs() {
        let series = DualSkfSettings {
            hp_hz: 300.0,
            lp_hz: 3000.0,
            hp_res: 0.75,
            lp_res: 0.75,
            drive: 1.0,
            mix: 0.5,
            routing: DualSkfRouting::Series,
            gain: 1.0,
        };
        let pass = sine_gain_db(series, 1000.0, 0.01);
        let low = sine_gain_db(series, 40.0, 0.01);
        let high = sine_gain_db(series, 16_000.0, 0.01);
        assert!(pass > low + 18.0, "pass={pass} low={low}");
        assert!(pass > high + 18.0, "pass={pass} high={high}");

        let parallel = DualSkfSettings {
            hp_hz: 4000.0,
            lp_hz: 250.0,
            hp_res: 0.0,
            lp_res: 0.0,
            drive: 1.0,
            mix: 0.5,
            routing: DualSkfRouting::Parallel,
            gain: 1.0,
        };
        let par_low = sine_gain_db(parallel, 60.0, 0.01);
        let par_mid = sine_gain_db(parallel, 1000.0, 0.01);
        let par_high = sine_gain_db(parallel, 12_000.0, 0.01);
        assert!(par_low > par_mid + 8.0, "low={par_low} mid={par_mid}");
        assert!(par_high > par_mid + 8.0, "high={par_high} mid={par_mid}");
    }

    #[test]
    fn nonlinear_drive_compresses_loud_resonance() {
        let s = DualSkfSettings {
            hp_hz: 200.0,
            lp_hz: 1000.0,
            hp_res: 0.2,
            lp_res: 0.85,
            drive: 3.0,
            mix: 0.5,
            routing: DualSkfRouting::Series,
            gain: 1.0,
        };
        let small = sine_gain_db(s, 1000.0, 0.01);
        let loud = sine_gain_db(s, 1000.0, 1.5);
        assert!(small > loud + 2.0, "small={small} loud={loud}");
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "DualSkf",
            || DualSkf::new(DualSkfSettings::default(), 48_000),
            512,
            1e-6,
        );
    }
}
