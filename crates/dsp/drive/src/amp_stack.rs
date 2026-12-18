//! Multi-stage amplifier and distortion/overdrive pedal processor.
use crate::overdrive::{Overdrive, Voicing};
use crate::stage::{DcBlocker, ToneStack3};
use kontra_dsp_core::math::{
    db_to_gain_f32 as db_to_lin, fast_powf_pos_f32, fast_sin_cos_cycles_f32, fast_tanh_f32,
};
use kontra_dsp_core::{
    Biquad, Halfband, Side, finite_clamp, flush_f32 as flush32, high_pass, low_pass, peak, shelf,
};
use std::borrow::Cow;
#[allow(clippy::indexing_slicing)]
const fn build_od_curve(ceiling: f32, asym: f32) -> [f32; 256] {
    const fn pade_tanh(v: f32) -> f32 {
        let c = if v > 3.0 {
            3.0
        } else if v < -3.0 {
            -3.0
        } else {
            v
        };
        let c2 = c * c;
        c * (27.0 + c2) / (27.0 + 9.0 * c2)
    }
    let mut out = [0.0f32; 256];
    let mut i = 0;
    let base = pade_tanh(asym);
    while i < 256 {
        let u = (i as f32 - 128.0) / 32.0;
        out[i] = (pade_tanh(u / ceiling + asym) - base) * ceiling;
        i += 1;
    }
    out
}
static OD_CURVES: [[f32; 256]; 3] = [
    build_od_curve(0.120, 0.03),
    build_od_curve(0.095, 0.03),
    build_od_curve(0.090, 0.04),
];
fn overdrive_voicing(s: AmpStackSettings, mode: u8) -> Voicing {
    let g = s.preamp_gain.clamp(0.05, 64.0);
    let (clean_mix, bright_hz, curve_idx) = match mode {
        1 => (0.12, 6_500.0, 1),
        2 => (0.14, 5_500.0, 2),
        _ => (0.28, 4_200.0, 0),
    };
    let sat = (g - clean_mix).max(0.05);
    Voicing {
        split_hz: [120.0, 20.6, 4.6],
        smooth_hz: [8.0, bright_hz, s.tone_cut_hz.clamp(1_200.0, 18_000.0)],
        drive: (sat * 34.0).clamp(1.0, 2000.0),
        mix: clean_mix,
        level: 1.0,
        curve: Cow::Borrowed(
            OD_CURVES
                .get(curve_idx)
                .map_or(&OD_CURVES[0], |c| c.as_slice()),
        ),
    }
}
pub const GEQ_BANDS_HZ: [f32; 9] = [
    40.0, 90.0, 180.0, 300.0, 500.0, 1000.0, 2000.0, 4000.0, 10_000.0,
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmpVoicing {
    CleanCombo,
    BritishHighGain,
    ModernHighGain,
    ClassACombo,
    LeadHighGain,
    HardClipPedal,
    BassTube,
    BassInvader,
    MidOverdrive(u8),
}
fn voicing_corners(v: AmpVoicing) -> [f32; 5] {
    match v {
        AmpVoicing::CleanCombo => [35.0, 2200.0, 2200.0, 180.0, 1600.0],
        AmpVoicing::BritishHighGain => [55.0, 1800.0, 850.0, 140.0, 1800.0],
        AmpVoicing::ModernHighGain => [90.0, 1100.0, 2200.0, 130.0, 2000.0],
        AmpVoicing::ClassACombo => [40.0, 1200.0, 2000.0, 140.0, 1800.0],
        AmpVoicing::LeadHighGain => [80.0, 1500.0, 1800.0, 130.0, 2000.0],
        AmpVoicing::HardClipPedal => [165.0, 1000.0, 1800.0, 130.0, 2000.0],
        AmpVoicing::BassTube | AmpVoicing::BassInvader => [55.0, 240.0, 1600.0, 100.0, 2200.0],
        AmpVoicing::MidOverdrive(_) => [135.0, 720.0, 1600.0, 120.0, 1800.0],
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AmpStackSettings {
    pub voicing: AmpVoicing,
    pub preamp_gain: f32,
    pub drive: f32,
    pub master: f32,
    pub high_gain: bool,
    pub bright: bool,
    pub low_boost: bool,
    pub high_boost: bool,
    pub bass_db: f32,
    pub mid_db: f32,
    pub mid_hz: f32,
    pub treble_db: f32,
    pub presence_db: f32,
    pub resonance_db: f32,
    pub tone_cut_hz: f32,
    pub tremolo_hz: f32,
    pub tremolo_depth: f32,
    pub geq_enabled: bool,
    pub geq_db: [f32; 9],
    pub geq_gain_db: f32,
    pub mono: bool,
}
#[derive(Clone, Copy)]
struct SoftStageCoeffs {
    sat_gain: f32,
    clean_mix: f32,
    ceiling: f32,
    inv_ceiling: f32,
    asym: f32,
}
impl SoftStageCoeffs {
    #[inline(always)]
    fn eval(self, x: f32, env: f32) -> f32 {
        let e = env.algebraic_mul(self.sat_gain);
        let shift = self
            .asym
            .algebraic_mul(e)
            .algebraic_mul((e / e.algebraic_add(self.ceiling)).clamp(0.0, 1.0));
        let shaped = fast_tanh_f32(
            x.algebraic_mul(self.sat_gain)
                .algebraic_sub(shift)
                .algebraic_mul(self.inv_ceiling),
        )
        .algebraic_mul(self.ceiling);
        if self.clean_mix == 0.0 {
            shaped
        } else {
            self.clean_mix.algebraic_mul(x).algebraic_add(shaped)
        }
    }
}
#[inline(always)]
fn resolve_soft(s: &AmpStackSettings, preamp: f32, drive: f32) -> SoftStageCoeffs {
    let g = preamp.clamp(0.0, 256.0);
    let d = drive.clamp(0.0, 24.0);
    let (sat_gain, clean_mix, ceiling, asym) = match s.voicing {
        AmpVoicing::CleanCombo => (g, 0.0, 0.220, 0.04),
        AmpVoicing::BritishHighGain => {
            let (boost, c, a) = if s.high_gain {
                (30.0, 0.162, 0.16)
            } else {
                (1.0, 0.26, 0.04)
            };
            (g * boost, 0.0, c, a)
        }
        AmpVoicing::ModernHighGain => {
            let boost = if s.high_gain { 2.65 } else { 1.0 } * if s.low_boost { 1.4 } else { 1.0 };
            (
                g * boost,
                0.0,
                0.420,
                if s.high_boost { 0.15 } else { 0.03 },
            )
        }
        AmpVoicing::ClassACombo => (g, 0.0, 0.210, 0.05),
        AmpVoicing::LeadHighGain => {
            let (boost, a) = if s.high_gain {
                (10.5, 0.18)
            } else {
                (1.0, 0.03)
            };
            (g * boost, 0.0, 0.62, a)
        }
        AmpVoicing::BassTube | AmpVoicing::BassInvader => {
            let drive_pre = 1.0 + 0.38 * (d - 0.5);
            let ceiling = (0.76 - 0.58 * (d - 0.5).max(0.0)).max(0.35);
            (g * drive_pre, 0.0, ceiling, 0.08)
        }
        AmpVoicing::MidOverdrive(mode) => {
            let (clean_mix, ceiling, asym) = match mode {
                1 => (0.12, 0.095, 0.03),
                2 => (0.14, 0.090, 0.04),
                _ => (0.28, 0.130, 0.03),
            };
            ((g - clean_mix).max(0.05), clean_mix, ceiling, asym)
        }
        AmpVoicing::HardClipPedal => (g, 0.0, 0.025, 0.0),
    };
    let c = ceiling.max(1e-3);
    SoftStageCoeffs {
        sat_gain,
        clean_mix,
        ceiling: c,
        inv_ceiling: 1.0 / c,
        asym,
    }
}
#[inline(always)]
fn diode_clip(x: f32, threshold: f32, inv_threshold: f32) -> f32 {
    let u = x.algebraic_mul(inv_threshold);
    let u2 = u.algebraic_mul(u);
    let u6 = u2.algebraic_mul(u2).algebraic_mul(u2);
    (u / fast_powf_pos_f32(1.0 + u6, 1.0 / 6.0)).algebraic_mul(threshold)
}
#[derive(Clone, Debug)]
pub struct AmpStack {
    s: AmpStackSettings,
    rate: u32,
    pre_hp: Biquad,
    bright_shelf: Biquad,
    pre_mid: Biquad,
    tone: ToneStack3,
    presence: Biquad,
    resonance: Biquad,
    tone_cut: Biquad,
    geq: [Biquad; 9],
    dc: DcBlocker,
    bias_env: [f32; 2],
    slew_y: [f32; 2],
    overdrive: Option<Overdrive>,
    preamp_cur: f32,
    drive_cur: f32,
    master_cur: f32,
    trem_depth_cur: f32,
    smooth: f32,
    smooth_os: f32,
    env_att: f32,
    env_rel: f32,
    trem_phase: f64,
    oversample: Halfband,
}
impl AmpStack {
    #[must_use]
    pub fn new(s: AmpStackSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let os_rate = 2.0 * rate as f32;
        let pole = |sec: f32, r: f32| 1.0 - (-1.0 / (sec * r)).exp();
        let overdrive = match s.voicing {
            AmpVoicing::MidOverdrive(mode) => {
                Some(Overdrive::new(overdrive_voicing(s, mode), rate))
            }
            _ => None,
        };
        let mut amp = Self {
            s,
            rate,
            pre_hp: high_pass(60.0, 0.707, rate),
            bright_shelf: shelf(2400.0, 0.0, 0.7, Side::High, rate),
            pre_mid: peak(1000.0, 1.0, 0.0, rate),
            tone: ToneStack3::new(120.0, 1000.0, 3200.0, rate),
            presence: shelf(4200.0, 0.0, 0.7, Side::High, rate),
            resonance: shelf(100.0, 0.0, 0.7, Side::Low, rate),
            tone_cut: low_pass(18_000.0, 0.707, rate),
            geq: GEQ_BANDS_HZ.map(|hz| peak(hz, 1.4, 0.0, rate)),
            dc: DcBlocker::at_rate(0.998, rate, 2),
            bias_env: [0.0; 2],
            slew_y: [0.0; 2],
            overdrive,
            preamp_cur: 0.0,
            drive_cur: 0.0,
            master_cur: 0.0,
            trem_depth_cur: 0.0,
            smooth: pole(0.008, rate as f32),
            smooth_os: pole(0.008, os_rate),
            env_att: pole(0.004, os_rate),
            env_rel: pole(0.040, os_rate),
            trem_phase: 0.0,
            oversample: Halfband::new(rate),
        };
        amp.snap_targets();
        amp.retune_filters(s);
        amp
    }
    fn snap_targets(&mut self) {
        self.preamp_cur = finite_clamp(self.s.preamp_gain, 0.0, 256.0, 1.0);
        self.drive_cur = finite_clamp(self.s.drive, 0.0, 24.0, 0.5);
        self.master_cur = finite_clamp(self.s.master, 0.0, 16.0, 1.0);
        self.trem_depth_cur = finite_clamp(self.s.tremolo_depth, 0.0, 1.0, 0.0);
    }
    pub fn set(&mut self, s: AmpStackSettings) {
        if self.s == s {
            return;
        }
        self.s = s;
        self.retune_filters(s);
    }
    pub fn reset(&mut self) {
        for f in [
            &mut self.pre_hp,
            &mut self.bright_shelf,
            &mut self.pre_mid,
            &mut self.presence,
            &mut self.resonance,
            &mut self.tone_cut,
        ]
        .into_iter()
        .chain(&mut self.geq)
        {
            f.reset();
        }
        self.tone.reset();
        self.dc.reset();
        self.bias_env = [0.0; 2];
        self.slew_y = [0.0; 2];
        if let AmpVoicing::MidOverdrive(mode) = self.s.voicing {
            self.overdrive = Some(Overdrive::new(overdrive_voicing(self.s, mode), self.rate));
        }
        self.snap_targets();
        self.trem_phase = 0.0;
        self.oversample.reset();
    }
    fn retune_filters(&mut self, s: AmpStackSettings) {
        let rate = self.rate;
        let [hp_hz, pre_mid_hz, bright_hz, bass_hz, treble_hz] = voicing_corners(s.voicing);
        let pre_mid_db = match s.voicing {
            AmpVoicing::CleanCombo => 2.1,
            AmpVoicing::BassTube | AmpVoicing::BassInvader if s.low_boost => -3.0,
            _ => 0.0,
        };
        let bright_db = match s.voicing {
            AmpVoicing::CleanCombo => {
                if s.bright {
                    3.0
                } else {
                    0.0
                }
            }
            AmpVoicing::BritishHighGain => {
                (if s.high_gain { 2.5 } else { 14.0 }) + if s.bright { 3.0 } else { 0.0 }
            }
            AmpVoicing::ModernHighGain => {
                if s.bright {
                    4.0
                } else {
                    -2.4
                }
            }
            AmpVoicing::ClassACombo => {
                if s.bright {
                    4.5
                } else {
                    -2.6
                }
            }
            AmpVoicing::LeadHighGain => {
                if s.bright {
                    7.5
                } else {
                    4.5
                }
            }
            AmpVoicing::HardClipPedal => {
                if s.bright {
                    0.0
                } else {
                    -5.8
                }
            }
            AmpVoicing::BassTube | AmpVoicing::BassInvader => {
                5.9 + if s.low_boost { 3.5 } else { 0.0 }
                    + if s.high_boost { 3.8 } else { 0.0 }
                    + if s.bright { 4.0 } else { 0.0 }
            }
            AmpVoicing::MidOverdrive(mode) => {
                (match mode {
                    1 => 6.0,
                    2 => 1.2,
                    _ => -5.0,
                }) + if s.bright { 3.0 } else { 0.0 }
            }
        };
        let low_extra = if s.low_boost {
            match s.voicing {
                AmpVoicing::BassTube | AmpVoicing::BassInvader => 0.0,
                AmpVoicing::ModernHighGain => 2.5,
                _ => 3.5,
            }
        } else {
            0.0
        };
        self.pre_hp.retune(&high_pass(hp_hz, 0.707, rate));
        self.bright_shelf
            .retune(&shelf(bright_hz, bright_db, 0.7, Side::High, rate));
        self.pre_mid
            .retune(&peak(pre_mid_hz, 0.9, pre_mid_db, rate));
        self.tone.retune(
            bass_hz,
            (s.bass_db + low_extra).clamp(-20.0, 20.0),
            s.mid_hz.clamp(160.0, 3600.0),
            0.9,
            s.mid_db.clamp(-20.0, 20.0),
            treble_hz,
            s.treble_db.clamp(-20.0, 20.0),
            rate,
        );
        if matches!(s.voicing, AmpVoicing::BassInvader) {
            self.presence
                .retune(&peak(1050.0, 1.0, s.presence_db.clamp(-14.0, 14.0), rate));
        } else {
            self.presence.retune(&shelf(
                4200.0,
                s.presence_db.clamp(-14.0, 14.0),
                0.7,
                Side::High,
                rate,
            ));
        }
        if let (Some(od), AmpVoicing::MidOverdrive(mode)) = (&mut self.overdrive, s.voicing) {
            od.set(overdrive_voicing(s, mode), rate);
        }
        self.resonance.retune(&shelf(
            105.0,
            s.resonance_db.clamp(-14.0, 14.0),
            0.7,
            Side::Low,
            rate,
        ));
        self.tone_cut.retune(&low_pass(
            s.tone_cut_hz.clamp(400.0, 0.45 * rate as f32),
            0.707,
            rate,
        ));
        if s.geq_enabled {
            for (band, (&hz, &db)) in self.geq.iter_mut().zip(GEQ_BANDS_HZ.iter().zip(&s.geq_db)) {
                band.retune(&peak(hz, 1.4, db.clamp(-16.0, 16.0), rate));
            }
        }
    }
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let geq_on = self.s.geq_enabled;
        let geq_gain = if geq_on {
            db_to_lin(finite_clamp(self.s.geq_gain_db, -24.0, 24.0, 0.0))
        } else {
            1.0
        };
        let use_cut = self.s.tone_cut_hz.is_finite() && self.s.tone_cut_hz < 19_500.0;
        let trem_step =
            f64::from(finite_clamp(self.s.tremolo_hz, 0.0, 25.0, 0.0)) / f64::from(self.rate);
        let (preamp_tgt, drive_tgt, master_tgt, trem_tgt) = (
            finite_clamp(self.s.preamp_gain, 0.0, 256.0, 1.0),
            finite_clamp(self.s.drive, 0.0, 24.0, 0.5),
            finite_clamp(self.s.master, 0.0, 16.0, 1.0),
            finite_clamp(self.s.tremolo_depth, 0.0, 1.0, 0.0),
        );
        let smooth = self.smooth;
        if self.s.mono {
            for frame in io.iter_mut() {
                let m = 0.5 * (frame[0] + frame[1]);
                *frame = [m, m];
            }
        }
        if let Some(od) = &mut self.overdrive {
            self.bright_shelf.process(io);
            od.process(io);
            self.tone.process(io);
            if use_cut {
                self.tone_cut.process(io);
            }
            let out_tgt = master_tgt.clamp(0.0, 4.0);
            for frame in io.iter_mut() {
                self.master_cur += (out_tgt - self.master_cur) * smooth;
                let g = self.master_cur.clamp(0.0, 4.0);
                frame[0] = flush32(frame[0] * g);
                frame[1] = flush32(frame[1] * g);
            }
            return;
        }
        self.pre_hp.process(io);
        self.bright_shelf.process(io);
        self.pre_mid.process(io);
        let (smooth_os, env_att, env_rel, s) = (self.smooth_os, self.env_att, self.env_rel, self.s);
        let still = |a: f32, b: f32, k: f32| (a + (b - a) * k).to_bits() == a.to_bits();
        let os_settled = still(self.preamp_cur, preamp_tgt, smooth_os)
            && still(self.drive_cur, drive_tgt, smooth_os);
        let (preamp_cur, drive_cur, dc, bias_env) = (
            &mut self.preamp_cur,
            &mut self.drive_cur,
            &mut self.dc,
            &mut self.bias_env,
        );
        #[inline(always)]
        fn step_soft(
            [l, r]: [f32; 2],
            coeffs: SoftStageCoeffs,
            dc: &mut DcBlocker,
            bias_env: &mut [f32; 2],
            env_att: f32,
            env_rel: f32,
        ) -> [f32; 2] {
            let (al, ar) = (l.abs(), r.abs());
            let el =
                bias_env[0] + (al - bias_env[0]) * if al > bias_env[0] { env_att } else { env_rel };
            let er =
                bias_env[1] + (ar - bias_env[1]) * if ar > bias_env[1] { env_att } else { env_rel };
            *bias_env = [el, er];
            [
                dc.tick_ch(0, coeffs.eval(l, el)),
                dc.tick_ch(1, coeffs.eval(r, er)),
            ]
        }
        if matches!(s.voicing, AmpVoicing::HardClipPedal) {
            const THRESH: f32 = 0.025;
            const INV_THRESH: f32 = 1.0 / THRESH;
            let rate_scale = 48_000.0 / self.rate as f32;
            let slew_y = &mut self.slew_y;
            let mut step_cat = |[l, r]: [f32; 2], preamp: f32, drv: f32| {
                let d = drv.clamp(0.0, 1.0);
                let g = preamp.clamp(0.0, 256.0);
                let max_slew = 0.012 * rate_scale * (1.0 - 0.72 * d);
                let tl = l * g;
                let tr = r * g;
                slew_y[0] = flush32(slew_y[0] + (tl - slew_y[0]).clamp(-max_slew, max_slew));
                slew_y[1] = flush32(slew_y[1] + (tr - slew_y[1]).clamp(-max_slew, max_slew));
                [
                    dc.tick_ch(0, diode_clip(slew_y[0], THRESH, INV_THRESH)),
                    dc.tick_ch(1, diode_clip(slew_y[1], THRESH, INV_THRESH)),
                ]
            };
            if os_settled {
                let (p, d) = (*preamp_cur, *drive_cur);
                self.oversample.process(io, |x| step_cat(x, p, d));
            } else {
                self.oversample.process(io, |x| {
                    *preamp_cur += (preamp_tgt - *preamp_cur) * smooth_os;
                    *drive_cur += (drive_tgt - *drive_cur) * smooth_os;
                    step_cat(x, *preamp_cur, *drive_cur)
                });
            }
        } else if os_settled {
            let coeffs = resolve_soft(&s, *preamp_cur, *drive_cur);
            self.oversample
                .process(io, |x| step_soft(x, coeffs, dc, bias_env, env_att, env_rel));
            *bias_env = [flush32(bias_env[0]), flush32(bias_env[1])];
        } else {
            self.oversample.process(io, |x| {
                *preamp_cur += (preamp_tgt - *preamp_cur) * smooth_os;
                *drive_cur += (drive_tgt - *drive_cur) * smooth_os;
                step_soft(
                    x,
                    resolve_soft(&s, *preamp_cur, *drive_cur),
                    dc,
                    bias_env,
                    env_att,
                    env_rel,
                )
            });
            *bias_env = [flush32(bias_env[0]), flush32(bias_env[1])];
        }
        self.tone.process(io);
        self.presence.process(io);
        self.resonance.process(io);
        if use_cut {
            self.tone_cut.process(io);
        }
        if geq_on {
            for band in &mut self.geq {
                band.process(io);
            }
        }
        let out_settled = still(self.master_cur, master_tgt, smooth)
            && still(self.trem_depth_cur, trem_tgt, smooth);
        if out_settled && (self.trem_depth_cur <= 1e-5 || trem_step == 0.0) {
            let scaled = self.master_cur * geq_gain * (1.0 / 3.0);
            for frame in io.iter_mut() {
                frame[0] = flush32(3.0 * fast_tanh_f32(frame[0].algebraic_mul(scaled)));
                frame[1] = flush32(3.0 * fast_tanh_f32(frame[1].algebraic_mul(scaled)));
            }
        } else {
            for frame in io.iter_mut() {
                self.master_cur += (master_tgt - self.master_cur) * smooth;
                self.trem_depth_cur += (trem_tgt - self.trem_depth_cur) * smooth;
                let trem = if self.trem_depth_cur > 1e-5 && trem_step > 0.0 {
                    let lfo = 0.5 * (1.0 - fast_sin_cos_cycles_f32(self.trem_phase as f32).1);
                    let next = self.trem_phase + trem_step;
                    self.trem_phase = if next >= 1.0 { next - 1.0 } else { next };
                    1.0 - 0.85 * self.trem_depth_cur * lfo
                } else {
                    1.0
                };
                let scaled = self.master_cur * geq_gain * trem * (1.0 / 3.0);
                frame[0] = flush32(3.0 * fast_tanh_f32(frame[0].algebraic_mul(scaled)));
                frame[1] = flush32(3.0 * fast_tanh_f32(frame[1].algebraic_mul(scaled)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_settings(voicing: AmpVoicing) -> AmpStackSettings {
        AmpStackSettings {
            voicing,
            preamp_gain: 4.0,
            drive: 2.0,
            master: 1.0,
            high_gain: false,
            bright: false,
            low_boost: false,
            high_boost: false,
            bass_db: 0.0,
            mid_db: 0.0,
            mid_hz: 700.0,
            treble_db: 0.0,
            presence_db: 0.0,
            resonance_db: 0.0,
            tone_cut_hz: 20_000.0,
            tremolo_hz: 0.0,
            tremolo_depth: 0.0,
            geq_enabled: false,
            geq_db: [0.0; 9],
            geq_gain_db: 0.0,
            mono: false,
        }
    }

    #[test]
    fn all_voicings_produce_finite_harmonic_output() {
        let voicings = [
            AmpVoicing::CleanCombo,
            AmpVoicing::BritishHighGain,
            AmpVoicing::ModernHighGain,
            AmpVoicing::ClassACombo,
            AmpVoicing::LeadHighGain,
            AmpVoicing::HardClipPedal,
            AmpVoicing::BassTube,
            AmpVoicing::MidOverdrive(0),
            AmpVoicing::MidOverdrive(1),
            AmpVoicing::MidOverdrive(2),
        ];
        for v in voicings {
            let mut amp = AmpStack::new(base_settings(v), 48_000);
            let mut io: Vec<[f32; 2]> = (0..1024)
                .map(|n| [(std::f32::consts::TAU * 220.0 * n as f32 / 48_000.0).sin() * 0.4; 2])
                .collect();
            let dry = io.clone();
            amp.process(&mut io);
            assert!(io.iter().flatten().all(|x| x.is_finite()), "{v:?}");
            assert_ne!(io, dry, "{v:?} must alter input");
        }
    }
}
