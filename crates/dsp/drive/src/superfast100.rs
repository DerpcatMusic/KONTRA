//! Superfast 100 high-gain tube amplifier DSP (`Normal`, `Crunch`, `Overdrive` channels).

use kontra_dsp_core::math::{db_to_gain_f32, fast_tanh_f32};
use kontra_dsp_core::{
    Biquad, Halfband, Side, Smoother, flush_f32 as flush32, high_pass, low_pass, peak, shelf,
};

use crate::stage::{DcBlocker, ToneStack3};

const SMOOTH_TAU_S: f32 = 0.005;

/// Channel voicing mode for [`Superfast100`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SuperfastChannel {
    /// Clean/normal preamp path with single soft triode stage.
    Normal,
    /// Crunch mode on the normal channel (extra gain + tighter bass).
    Crunch,
    /// Lead/overdrive cascading 3-stage 12AX7 high-gain channel.
    #[default]
    Overdrive,
}

/// Parameters for [`Superfast100`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Superfast100Settings {
    /// Active preamp channel.
    pub channel: SuperfastChannel,
    /// Preamp drive (`0.0..=1.0`).
    pub gain: f32,
    /// Master power-amp drive/level (`0.0..=2.0`).
    pub master: f32,
    /// Bright switch (+4.5 dB upper-mid/treble presence boost ahead of preamp).
    pub bright: bool,
    /// Bass tone stack in dB (`-15.0..=+15.0`).
    pub bass_db: f32,
    /// Mid tone stack in dB (`-15.0..=+15.0`).
    pub mid_db: f32,
    /// Treble tone stack in dB (`-15.0..=+15.0`).
    pub treble_db: f32,
    /// Power-amp presence (4 kHz NFB high shelf) in dB (`-15.0..=+15.0`).
    pub presence_db: f32,
    /// Power-amp depth (90 Hz NFB low shelf) in dB (`-15.0..=+15.0`).
    pub depth_db: f32,
    /// Output trim in dB (`-40.0..=+24.0`).
    pub output_db: f32,
    /// Collapse stereo input to dual-mono processing.
    pub mono: bool,
}

impl Default for Superfast100Settings {
    fn default() -> Self {
        Self {
            channel: SuperfastChannel::Overdrive,
            gain: 0.55,
            master: 0.85,
            bright: false,
            bass_db: 0.0,
            mid_db: 0.0,
            treble_db: 0.0,
            presence_db: 0.0,
            depth_db: 0.0,
            output_db: 0.0,
            mono: false,
        }
    }
}

#[inline(always)]
fn triode_asym(x: f32, bias: f32) -> f32 {
    let b = fast_tanh_f32(bias);
    fast_tanh_f32(x + bias) - b
}

#[inline(always)]
fn one_pole_lp(st: &mut f32, x: f32, a: f32) -> f32 {
    let y = flush32(*st + (x - *st) * a);
    *st = y;
    y
}

#[inline(always)]
fn one_pole_hp(st: &mut f32, x: f32, a: f32) -> f32 {
    let lp = one_pole_lp(st, x, a);
    x - lp
}

/// 2x-oversampled SLO-style 100W high-gain tube amplifier simulator.
#[derive(Clone, Debug)]
pub struct Superfast100 {
    s: Superfast100Settings,
    rate: u32,
    oversample: Halfband,
    input_hpf: Biquad,
    bright_shelf: Biquad,
    tonestack: ToneStack3,
    presence: Biquad,
    depth: Biquad,
    post_lpf: Biquad,
    dc: DcBlocker,
    gain_smooth: Smoother,
    master_smooth: Smoother,
    gain_target: f32,
    master_target: f32,
    /// Inter-stage coupling HPF & Miller LPF state inside the 2x oversampled loop.
    os_lp1: [f32; 2],
    os_hp1: [f32; 2],
    os_lp2: [f32; 2],
    os_hp2: [f32; 2],
    os_lp_a: f32,
    os_hp_a: f32,
}

impl Superfast100 {
    /// Creates a new [`Superfast100`] initialized to `s` at `rate` Hz.
    #[must_use]
    pub fn new(s: Superfast100Settings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        let os_rate = 2.0 * rate_f;
        let mut amp = Self {
            s,
            rate,
            oversample: Halfband::new(rate),
            input_hpf: high_pass(72.0, 0.707, rate),
            bright_shelf: peak(3200.0, 0.85, 0.0, rate),
            tonestack: ToneStack3::new(115.0, 620.0, 2200.0, rate),
            presence: shelf(3800.0, 0.0, 0.7, Side::High, rate),
            depth: shelf(90.0, 0.0, 0.7, Side::Low, rate),
            post_lpf: low_pass(9200.0, 0.707, rate),
            dc: DcBlocker::new(0.996),
            gain_smooth: Smoother::new(1.0, SMOOTH_TAU_S, rate_f),
            master_smooth: Smoother::new(1.0, SMOOTH_TAU_S, rate_f),
            gain_target: 1.0,
            master_target: 1.0,
            os_lp1: [0.0; 2],
            os_hp1: [0.0; 2],
            os_lp2: [0.0; 2],
            os_hp2: [0.0; 2],
            os_lp_a: 1.0 - (-std::f32::consts::TAU * 5200.0 / os_rate).exp(),
            os_hp_a: 1.0 - (-std::f32::consts::TAU * 68.0 / os_rate).exp(),
        };
        amp.retune(s);
        amp.gain_smooth.snap(amp.gain_target);
        amp.master_smooth.snap(amp.master_target);
        amp
    }

    /// Updates all parameters at current sample rate without clearing filter states.
    pub fn set(&mut self, s: Superfast100Settings) {
        if self.s == s {
            return;
        }
        self.s = s;
        self.retune(s);
    }

    /// Sets preamp gain (`0.0..=1.0`).
    pub fn set_gain(&mut self, gain: f32) {
        self.s.gain = gain;
        self.retune_gains();
    }

    /// Sets active channel (`Normal`, `Crunch`, `Overdrive`).
    pub fn set_channel(&mut self, channel: SuperfastChannel) {
        self.s.channel = channel;
        self.retune_gains();
    }

    /// Sets master level (`0.0..=2.0`).
    pub fn set_master(&mut self, master: f32) {
        self.s.master = master;
        self.retune_gains();
    }

    fn retune_gains(&mut self) {
        use kontra_dsp_core::finite_clamp;
        let g = finite_clamp(self.s.gain, 0.0, 1.0, 0.55);
        let ch_scale = match self.s.channel {
            SuperfastChannel::Normal => 1.1 * (1.0 + 4.0 * g * g),
            SuperfastChannel::Crunch => 2.4 * (1.0 + 8.0 * g * g),
            SuperfastChannel::Overdrive => 4.2 * (1.0 + 18.0 * g * g),
        };
        self.gain_target = ch_scale;
        self.master_target = finite_clamp(self.s.master, 0.0, 2.0, 0.85)
            * db_to_gain_f32(finite_clamp(self.s.output_db, -40.0, 24.0, 0.0));
    }

    fn retune(&mut self, s: Superfast100Settings) {
        self.retune_gains();
        let bright_db = if s.bright { 4.8 } else { 0.0 };
        self.bright_shelf
            .retune(&peak(3200.0, 0.85, bright_db, self.rate));
        self.tonestack.retune(
            115.0,
            s.bass_db.clamp(-15.0, 15.0),
            620.0,
            0.95,
            s.mid_db.clamp(-15.0, 15.0),
            2200.0,
            s.treble_db.clamp(-15.0, 15.0),
            self.rate,
        );
        self.presence.retune(&shelf(
            3800.0,
            s.presence_db.clamp(-15.0, 15.0),
            0.7,
            Side::High,
            self.rate,
        ));
        self.depth.retune(&shelf(
            90.0,
            s.depth_db.clamp(-15.0, 15.0),
            0.7,
            Side::Low,
            self.rate,
        ));
    }

    /// Clears all amp filter and oversampler states.
    pub fn reset(&mut self) {
        self.oversample.reset();
        self.input_hpf.reset();
        self.bright_shelf.reset();
        self.tonestack.reset();
        self.presence.reset();
        self.depth.reset();
        self.post_lpf.reset();
        self.dc.reset();
        self.os_lp1 = [0.0; 2];
        self.os_hp1 = [0.0; 2];
        self.os_lp2 = [0.0; 2];
        self.os_hp2 = [0.0; 2];
        self.gain_smooth.snap(self.gain_target);
        self.master_smooth.snap(self.master_target);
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
        self.input_hpf.process(io);
        if self.s.bright {
            self.bright_shelf.process(io);
        }

        let channel = self.s.channel;
        let lp_a = self.os_lp_a;
        let hp_a = self.os_hp_a;
        let gain_tgt = self.gain_target;
        let gain_sm = &mut self.gain_smooth;
        let lp1 = &mut self.os_lp1;
        let hp1 = &mut self.os_hp1;
        let lp2 = &mut self.os_lp2;
        let hp2 = &mut self.os_hp2;
        let dc = &mut self.dc;
        let mut sub = 0usize;
        let mut drive = gain_sm.get();

        self.oversample.process(io, |[xl, xr]| {
            if (sub & 1) == 0 {
                drive = gain_sm.tick(gain_tgt);
            }
            sub += 1;
            let mut out = [0.0f32; 2];
            for (ch, x) in [xl, xr].into_iter().enumerate() {
                let Some(((l1, h1), (l2, h2))) = lp1
                    .get_mut(ch)
                    .zip(hp1.get_mut(ch))
                    .zip(lp2.get_mut(ch).zip(hp2.get_mut(ch)))
                else {
                    continue;
                };
                let s1 = triode_asym(x * drive, 0.14);
                let y = match channel {
                    SuperfastChannel::Normal => s1 * 0.65,
                    SuperfastChannel::Crunch => {
                        let c1 = one_pole_hp(h1, one_pole_lp(l1, s1, lp_a), hp_a);
                        triode_asym(c1 * 2.2, -0.18) * 0.55
                    }
                    SuperfastChannel::Overdrive => {
                        let c1 = one_pole_hp(h1, one_pole_lp(l1, s1, lp_a), hp_a);
                        let s2 = triode_asym(c1 * 3.1, -0.22);
                        let c2 = one_pole_hp(h2, one_pole_lp(l2, s2, lp_a), hp_a);
                        triode_asym(c2 * 2.4, 0.12) * 0.50
                    }
                };
                if let Some(slot) = out.get_mut(ch) {
                    *slot = flush32(y);
                }
            }
            dc.tick_stereo(out)
        });

        self.tonestack.process(io);
        self.depth.process(io);
        self.presence.process(io);
        self.post_lpf.process(io);

        let m_tgt = self.master_target;
        for f in io {
            let m = self.master_smooth.tick(m_tgt) * 0.55;
            f[0] = flush32(fast_tanh_f32(f[0] * m) * 1.6);
            f[1] = flush32(fast_tanh_f32(f[1] * m) * 1.6);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn sine_metrics(s: Superfast100Settings, hz: f64, amp: f32) -> (f64, f64) {
        let mut amp_dsp = Superfast100::new(s, 48_000);
        let n = 16_384usize;
        let mut io: Vec<[f32; 2]> = (0..n)
            .map(|i| [amp * (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin() as f32; 2])
            .collect();
        amp_dsp.process(&mut io);
        let tail = &io[8192..];
        let rms =
            (tail.iter().map(|f| f64::from(f[0]).powi(2)).sum::<f64>() / tail.len() as f64).sqrt();
        // Second + third harmonic power via simple DFT.
        let mag_at = |target_hz: f64| -> f64 {
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            for (k, f) in tail.iter().enumerate() {
                let ph = std::f64::consts::TAU * target_hz * k as f64 / 48_000.0;
                re += f64::from(f[0]) * ph.cos();
                im += f64::from(f[0]) * ph.sin();
            }
            (re * re + im * im).sqrt() / tail.len() as f64
        };
        let thd =
            (mag_at(2.0 * hz).powi(2) + mag_at(3.0 * hz).powi(2)).sqrt() / mag_at(hz).max(1e-12);
        (rms, thd)
    }

    #[test]
    fn channel_progression_increases_saturation_and_tonestack_shapes_spectrum() {
        let normal = sine_metrics(
            Superfast100Settings {
                channel: SuperfastChannel::Normal,
                gain: 0.5,
                ..Superfast100Settings::default()
            },
            220.0,
            0.25,
        );
        let crunch = sine_metrics(
            Superfast100Settings {
                channel: SuperfastChannel::Crunch,
                gain: 0.5,
                ..Superfast100Settings::default()
            },
            220.0,
            0.25,
        );
        let od = sine_metrics(
            Superfast100Settings {
                channel: SuperfastChannel::Overdrive,
                gain: 0.7,
                ..Superfast100Settings::default()
            },
            220.0,
            0.25,
        );
        assert!(
            crunch.1 > normal.1,
            "crunch thd {} > normal {}",
            crunch.1,
            normal.1
        );
        assert!(od.1 > crunch.1, "od thd {} > crunch {}", od.1, crunch.1);

        let dark = sine_metrics(
            Superfast100Settings {
                channel: SuperfastChannel::Normal,
                gain: 0.1,
                presence_db: -12.0,
                treble_db: -12.0,
                ..Superfast100Settings::default()
            },
            4000.0,
            0.1,
        );
        let bright = sine_metrics(
            Superfast100Settings {
                channel: SuperfastChannel::Normal,
                gain: 0.1,
                bright: true,
                presence_db: 12.0,
                treble_db: 12.0,
                ..Superfast100Settings::default()
            },
            4000.0,
            0.1,
        );
        assert!(bright.0 > dark.0 * 4.0);
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "Superfast100",
            || Superfast100::new(Superfast100Settings::default(), 48_000),
            512,
            1e-5,
        );
    }
}
