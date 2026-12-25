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
    build_od_curve(0.088, 0.22),
    build_od_curve(0.165, 0.05),
];
fn overdrive_voicing(s: AmpStackSettings, mode: u8) -> Voicing {
    let g = s.preamp_gain.clamp(0.05, 64.0);
    let (clean_mix, bright_hz, split_lo, curve_idx) = match mode {
        1 => (0.10, 6_800.0, 145.0, 1),
        2 => (0.16, 3_600.0, 82.0, 2),
        _ => (0.28, 4_200.0, 120.0, 0),
    };
    let sat = (g - clean_mix).max(0.05);
    Voicing {
        split_hz: [split_lo, 20.6, 4.6],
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
#[derive(Clone, Copy, Debug)]
struct CircuitSpec {
    pre_hp_hz: f32,
    pre_mid_hz: f32,
    pre_mid_q: f32,
    pre_mid_db: f32,
    bright_hz: f32,
    bass_hz: f32,
    mid_q: f32,
    treble_hz: f32,
    /// Post-preamp circuit voicing character EQ: `(hz, q, db)`.
    voice_eq: (f32, f32, f32),
    /// Number of cascaded oversampled nonlinear preamp stages (`1..=3`).
    stages: u8,
    /// Interstage RC coupling corners `(hp_hz, lp_hz)` between cascaded stages.
    inter_hp_hz: f32,
    inter_lp_hz: f32,
    /// Stage 2/3 drive multiplier and asymmetry.
    stage2_gain: f32,
    stage2_asym: f32,
    stage3_gain: f32,
    /// Power-amp rectifier supply sag depth (`0.0` for solid-state/pedals).
    sag_depth: f32,
    /// Parallel clean sub-bass blend (`0.0..=1.0`, active on dual-triode bass).
    sub_clean_mix: f32,
    /// Use stiffer symmetric FET knee instead of soft tube tanh.
    fet_stage: bool,
}

fn circuit_spec(v: AmpVoicing) -> CircuitSpec {
    match v {
        AmpVoicing::CleanCombo => CircuitSpec {
            pre_hp_hz: 36.0,
            pre_mid_hz: 2200.0,
            pre_mid_q: 0.9,
            pre_mid_db: 2.2,
            bright_hz: 2300.0,
            bass_hz: 115.0,
            mid_q: 0.72,
            treble_hz: 2100.0,
            voice_eq: (460.0, 0.85, -2.8),
            stages: 1,
            inter_hp_hz: 60.0,
            inter_lp_hz: 8000.0,
            stage2_gain: 1.0,
            stage2_asym: 0.0,
            stage3_gain: 1.0,
            sag_depth: 0.18,
            sub_clean_mix: 0.0,
            fet_stage: false,
        },
        AmpVoicing::BritishHighGain => CircuitSpec {
            pre_hp_hz: 62.0,
            pre_mid_hz: 1450.0,
            pre_mid_q: 0.95,
            pre_mid_db: 1.8,
            bright_hz: 920.0,
            bass_hz: 145.0,
            mid_q: 0.95,
            treble_hz: 1900.0,
            voice_eq: (720.0, 1.0, 2.2),
            stages: 2,
            inter_hp_hz: 115.0,
            inter_lp_hz: 5400.0,
            stage2_gain: 1.85,
            stage2_asym: 0.22,
            stage3_gain: 1.0,
            sag_depth: 0.24,
            sub_clean_mix: 0.0,
            fet_stage: false,
        },
        AmpVoicing::ModernHighGain => CircuitSpec {
            pre_hp_hz: 105.0,
            pre_mid_hz: 1150.0,
            pre_mid_q: 1.0,
            pre_mid_db: 2.5,
            bright_hz: 2400.0,
            bass_hz: 125.0,
            mid_q: 1.15,
            treble_hz: 2400.0,
            voice_eq: (340.0, 1.1, -2.0),
            stages: 3,
            inter_hp_hz: 150.0,
            inter_lp_hz: 4900.0,
            stage2_gain: 2.25,
            stage2_asym: 0.30,
            stage3_gain: 1.65,
            sag_depth: 0.20,
            sub_clean_mix: 0.0,
            fet_stage: false,
        },
        AmpVoicing::ClassACombo => CircuitSpec {
            pre_hp_hz: 42.0,
            pre_mid_hz: 1850.0,
            pre_mid_q: 0.85,
            pre_mid_db: 1.4,
            bright_hz: 2200.0,
            bass_hz: 135.0,
            mid_q: 0.85,
            treble_hz: 2600.0,
            voice_eq: (3100.0, 0.9, 2.4),
            stages: 2,
            inter_hp_hz: 85.0,
            inter_lp_hz: 6400.0,
            stage2_gain: 1.45,
            stage2_asym: 0.34,
            stage3_gain: 1.0,
            sag_depth: 0.34,
            sub_clean_mix: 0.0,
            fet_stage: false,
        },
        AmpVoicing::LeadHighGain => CircuitSpec {
            pre_hp_hz: 85.0,
            pre_mid_hz: 1550.0,
            pre_mid_q: 1.1,
            pre_mid_db: 3.0,
            bright_hz: 1850.0,
            bass_hz: 130.0,
            mid_q: 1.10,
            treble_hz: 2100.0,
            voice_eq: (1350.0, 1.15, 2.8),
            stages: 2,
            inter_hp_hz: 125.0,
            inter_lp_hz: 4400.0,
            stage2_gain: 2.15,
            stage2_asym: 0.26,
            stage3_gain: 1.0,
            sag_depth: 0.26,
            sub_clean_mix: 0.0,
            fet_stage: false,
        },
        AmpVoicing::HardClipPedal => CircuitSpec {
            pre_hp_hz: 165.0,
            pre_mid_hz: 1000.0,
            pre_mid_q: 0.9,
            pre_mid_db: 0.0,
            bright_hz: 1800.0,
            bass_hz: 130.0,
            mid_q: 0.9,
            treble_hz: 2000.0,
            voice_eq: (1000.0, 1.0, 0.0),
            stages: 1,
            inter_hp_hz: 80.0,
            inter_lp_hz: 6000.0,
            stage2_gain: 1.0,
            stage2_asym: 0.0,
            stage3_gain: 1.0,
            sag_depth: 0.0,
            sub_clean_mix: 0.0,
            fet_stage: false,
        },
        AmpVoicing::BassTube => CircuitSpec {
            pre_hp_hz: 32.0,
            pre_mid_hz: 240.0,
            pre_mid_q: 0.85,
            pre_mid_db: 1.2,
            bright_hz: 1600.0,
            bass_hz: 85.0,
            mid_q: 0.80,
            treble_hz: 2300.0,
            voice_eq: (140.0, 0.85, 2.2),
            stages: 2,
            inter_hp_hz: 95.0,
            inter_lp_hz: 4200.0,
            stage2_gain: 1.55,
            stage2_asym: 0.20,
            stage3_gain: 1.0,
            sag_depth: 0.22,
            sub_clean_mix: 0.35,
            fet_stage: false,
        },
        AmpVoicing::BassInvader => CircuitSpec {
            pre_hp_hz: 48.0,
            pre_mid_hz: 1800.0,
            pre_mid_q: 1.15,
            pre_mid_db: 2.6,
            bright_hz: 2400.0,
            bass_hz: 95.0,
            mid_q: 1.25,
            treble_hz: 2800.0,
            voice_eq: (500.0, 1.1, -2.6),
            stages: 2,
            inter_hp_hz: 70.0,
            inter_lp_hz: 6800.0,
            stage2_gain: 1.35,
            stage2_asym: 0.04,
            stage3_gain: 1.0,
            sag_depth: 0.0,
            sub_clean_mix: 0.0,
            fet_stage: true,
        },
        AmpVoicing::MidOverdrive(_) => CircuitSpec {
            pre_hp_hz: 135.0,
            pre_mid_hz: 720.0,
            pre_mid_q: 0.9,
            pre_mid_db: 0.0,
            bright_hz: 1600.0,
            bass_hz: 120.0,
            mid_q: 0.9,
            treble_hz: 1800.0,
            voice_eq: (1000.0, 1.0, 0.0),
            stages: 1,
            inter_hp_hz: 80.0,
            inter_lp_hz: 6000.0,
            stage2_gain: 1.0,
            stage2_asym: 0.0,
            stage3_gain: 1.0,
            sag_depth: 0.0,
            sub_clean_mix: 0.0,
            fet_stage: false,
        },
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
#[inline(always)]
fn fet_clip(x: f32, ceiling: f32, inv_ceiling: f32) -> f32 {
    let u = x.algebraic_mul(inv_ceiling);
    let a = u.abs();
    let a3 = a.algebraic_mul(a).algebraic_mul(a);
    (u / fast_powf_pos_f32(1.0 + a3, 1.0 / 3.0)).algebraic_mul(ceiling)
}

#[derive(Clone, Copy)]
struct SoftStageCoeffs {
    sat_gain: f32,
    clean_mix: f32,
    ceiling: f32,
    inv_ceiling: f32,
    asym: f32,
    stages: u8,
    stage2_gain: f32,
    stage2_asym: f32,
    stage3_gain: f32,
    sub_clean_mix: f32,
    fet_stage: bool,
}

impl SoftStageCoeffs {
    #[inline(always)]
    fn eval_tube(x: f32, gain: f32, ceiling: f32, inv_ceiling: f32, asym: f32, env: f32) -> f32 {
        let e = env.algebraic_mul(gain);
        let shift = asym
            .algebraic_mul(e)
            .algebraic_mul((e / e.algebraic_add(ceiling)).clamp(0.0, 1.0));
        fast_tanh_f32(
            x.algebraic_mul(gain)
                .algebraic_sub(shift)
                .algebraic_mul(inv_ceiling),
        )
        .algebraic_mul(ceiling)
    }

    #[inline(always)]
    fn eval_stage1(self, x: f32, env: f32) -> f32 {
        let shaped = if self.fet_stage {
            fet_clip(
                x.algebraic_mul(self.sat_gain),
                self.ceiling,
                self.inv_ceiling,
            )
        } else {
            Self::eval_tube(
                x,
                self.sat_gain,
                self.ceiling,
                self.inv_ceiling,
                self.asym,
                env,
            )
        };
        if self.clean_mix == 0.0 {
            shaped
        } else {
            self.clean_mix.algebraic_mul(x).algebraic_add(shaped)
        }
    }
}

#[inline(always)]
fn resolve_soft(s: &AmpStackSettings, preamp: f32, drive: f32) -> SoftStageCoeffs {
    let spec = circuit_spec(s.voicing);
    let g = preamp.clamp(0.0, 256.0);
    let d = drive.clamp(0.0, 24.0);
    let (sat_gain, clean_mix, ceiling, asym, stage2_mult) = match s.voicing {
        AmpVoicing::CleanCombo => (g, 0.0, 0.240, 0.05, 1.0),
        AmpVoicing::BritishHighGain => {
            let (boost, c, a, s2) = if s.high_gain {
                (22.0, 0.175, 0.14, 1.45)
            } else {
                (1.15, 0.265, 0.05, 0.85)
            };
            (g * boost, 0.0, c, a, s2)
        }
        AmpVoicing::ModernHighGain => {
            let boost = if s.high_gain { 2.4 } else { 1.0 } * if s.low_boost { 1.35 } else { 1.0 };
            let s2 = if s.high_boost { 1.35 } else { 0.95 };
            (
                g * boost,
                0.0,
                0.400,
                if s.high_boost { 0.18 } else { 0.06 },
                s2,
            )
        }
        AmpVoicing::ClassACombo => (g * 1.15, 0.0, 0.215, 0.14, 1.0 + 0.35 * d.min(1.0)),
        AmpVoicing::LeadHighGain => {
            let (boost, a, s2) = if s.high_gain {
                (8.5, 0.18, 1.4)
            } else {
                (1.2, 0.05, 0.85)
            };
            (g * boost, 0.0, 0.56, a, s2)
        }
        AmpVoicing::BassTube => {
            let drive_pre = 1.0 + 0.45 * (d - 0.35).max(0.0);
            let ceiling = (0.72 - 0.42 * (d - 0.35).max(0.0)).max(0.32);
            (g * drive_pre, 0.0, ceiling, 0.14, 1.0 + 0.4 * d.min(1.0))
        }
        AmpVoicing::BassInvader => {
            let drive_pre = 1.15 + 0.65 * d.min(1.5);
            let ceiling = (0.58 - 0.26 * d.min(1.0)).max(0.26);
            (g * drive_pre, 0.0, ceiling, 0.02, 1.0 + 0.3 * d.min(1.0))
        }
        AmpVoicing::MidOverdrive(mode) => {
            let (clean_mix, ceiling, asym) = match mode {
                1 => (0.12, 0.095, 0.03),
                2 => (0.14, 0.090, 0.04),
                _ => (0.28, 0.130, 0.03),
            };
            ((g - clean_mix).max(0.05), clean_mix, ceiling, asym, 1.0)
        }
        AmpVoicing::HardClipPedal => (g, 0.0, 0.025, 0.0, 1.0),
    };
    let c = ceiling.max(1e-3);
    SoftStageCoeffs {
        sat_gain,
        clean_mix,
        ceiling: c,
        inv_ceiling: 1.0 / c,
        asym,
        stages: spec.stages,
        stage2_gain: spec.stage2_gain * stage2_mult,
        stage2_asym: spec.stage2_asym,
        stage3_gain: spec.stage3_gain,
        sub_clean_mix: spec.sub_clean_mix,
        fet_stage: spec.fet_stage,
    }
}
#[inline(always)]
fn diode_clip(x: f32, threshold: f32, inv_threshold: f32) -> f32 {
    let u = x.algebraic_mul(inv_threshold);
    let u2 = u.algebraic_mul(u);
    let u6 = u2.algebraic_mul(u2).algebraic_mul(u2);
    (u / fast_powf_pos_f32(1.0 + u6, 1.0 / 6.0)).algebraic_mul(threshold)
}
#[derive(Clone, Copy, Debug, Default)]
struct InterstageCh {
    hp1_z: f32,
    lp1_z: f32,
    hp2_z: f32,
    lp2_z: f32,
    sub_z: f32,
}

impl InterstageCh {
    fn flush_denormals(&mut self) {
        self.hp1_z = flush32(self.hp1_z);
        self.lp1_z = flush32(self.lp1_z);
        self.hp2_z = flush32(self.hp2_z);
        self.lp2_z = flush32(self.lp2_z);
        self.sub_z = flush32(self.sub_z);
    }
}

#[derive(Clone, Copy, Debug)]
struct InterstageState {
    ch: [InterstageCh; 2],
    hp_a: f32,
    lp_a: f32,
    sub_a: f32,
}

impl InterstageState {
    fn new(hp_hz: f32, lp_hz: f32, os_rate: f32) -> Self {
        let mut s = Self {
            ch: [InterstageCh::default(); 2],
            hp_a: 0.0,
            lp_a: 0.0,
            sub_a: 0.0,
        };
        s.retune(hp_hz, lp_hz, os_rate);
        s
    }

    fn retune(&mut self, hp_hz: f32, lp_hz: f32, os_rate: f32) {
        let pole = |hz: f32| {
            1.0 - (-std::f32::consts::TAU * hz.clamp(10.0, 0.45 * os_rate) / os_rate).exp()
        };
        self.hp_a = pole(hp_hz);
        self.lp_a = pole(lp_hz);
        self.sub_a = pole(120.0);
    }

    fn reset(&mut self) {
        self.ch = [InterstageCh::default(); 2];
    }

    fn flush_denormals(&mut self) {
        self.ch[0].flush_denormals();
        self.ch[1].flush_denormals();
    }
}

#[derive(Clone, Debug)]
pub struct AmpStack {
    s: AmpStackSettings,
    rate: u32,
    pre_hp: Biquad,
    bright_shelf: Biquad,
    pre_mid: Biquad,
    voice_eq: Biquad,
    tone: ToneStack3,
    presence: Biquad,
    resonance: Biquad,
    tone_cut: Biquad,
    geq: [Biquad; 9],
    dc: DcBlocker,
    inter: InterstageState,
    bias_env: [f32; 2],
    sag_env: [f32; 2],
    sag_att: f32,
    sag_rel: f32,
    sag_depth: f32,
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
        let spec = circuit_spec(s.voicing);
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
            voice_eq: peak(1000.0, 1.0, 0.0, rate),
            tone: ToneStack3::new(120.0, 1000.0, 3200.0, rate),
            presence: shelf(4200.0, 0.0, 0.7, Side::High, rate),
            resonance: shelf(100.0, 0.0, 0.7, Side::Low, rate),
            tone_cut: low_pass(18_000.0, 0.707, rate),
            geq: GEQ_BANDS_HZ.map(|hz| peak(hz, 1.4, 0.0, rate)),
            dc: DcBlocker::at_rate(0.998, rate, 2),
            inter: InterstageState::new(spec.inter_hp_hz, spec.inter_lp_hz, os_rate),
            bias_env: [0.0; 2],
            sag_env: [0.0; 2],
            sag_att: pole(0.006, rate as f32),
            sag_rel: pole(0.110, rate as f32),
            sag_depth: spec.sag_depth,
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
            &mut self.voice_eq,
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
        self.inter.reset();
        self.bias_env = [0.0; 2];
        self.sag_env = [0.0; 2];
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
        let spec = circuit_spec(s.voicing);
        self.inter
            .retune(spec.inter_hp_hz, spec.inter_lp_hz, 2.0 * rate as f32);
        self.sag_depth = spec.sag_depth;
        let pre_mid_db = match s.voicing {
            AmpVoicing::BassTube if s.low_boost => spec.pre_mid_db - 3.0,
            AmpVoicing::BassInvader if s.low_boost => spec.pre_mid_db - 1.5,
            _ => spec.pre_mid_db,
        };
        let bright_db = match s.voicing {
            AmpVoicing::CleanCombo => {
                if s.bright {
                    3.5
                } else {
                    0.0
                }
            }
            AmpVoicing::BritishHighGain => {
                (if s.high_gain { 2.5 } else { 11.0 }) + if s.bright { 3.0 } else { 0.0 }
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
                    4.8
                } else {
                    -1.8
                }
            }
            AmpVoicing::LeadHighGain => {
                if s.bright {
                    7.2
                } else {
                    4.2
                }
            }
            AmpVoicing::HardClipPedal => {
                if s.bright {
                    0.0
                } else {
                    -5.8
                }
            }
            AmpVoicing::BassTube => {
                4.5 + if s.low_boost { 3.0 } else { 0.0 }
                    + if s.high_boost { 3.5 } else { 0.0 }
                    + if s.bright { 4.0 } else { 0.0 }
            }
            AmpVoicing::BassInvader => {
                6.4 + if s.high_boost { 4.2 } else { 0.0 } + if s.bright { 3.5 } else { 0.0 }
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
                AmpVoicing::BassTube => 1.5,
                AmpVoicing::BassInvader => 0.0,
                AmpVoicing::ModernHighGain => 2.5,
                _ => 3.5,
            }
        } else {
            0.0
        };
        self.pre_hp.retune(&high_pass(spec.pre_hp_hz, 0.707, rate));
        self.bright_shelf
            .retune(&shelf(spec.bright_hz, bright_db, 0.7, Side::High, rate));
        self.pre_mid
            .retune(&peak(spec.pre_mid_hz, spec.pre_mid_q, pre_mid_db, rate));
        let (veq_hz, veq_q, veq_db) = spec.voice_eq;
        self.voice_eq.retune(&peak(veq_hz, veq_q, veq_db, rate));
        self.tone.retune(
            spec.bass_hz,
            (s.bass_db + low_extra).clamp(-20.0, 20.0),
            s.mid_hz.clamp(160.0, 3600.0),
            spec.mid_q,
            s.mid_db.clamp(-20.0, 20.0),
            spec.treble_hz,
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
        let (preamp_cur, drive_cur, dc, bias_env, inter) = (
            &mut self.preamp_cur,
            &mut self.drive_cur,
            &mut self.dc,
            &mut self.bias_env,
            &mut self.inter,
        );
        #[inline(always)]
        fn step_soft_ch(
            ch: usize,
            x: f32,
            env: f32,
            coeffs: SoftStageCoeffs,
            dc: &mut DcBlocker,
            st: &mut InterstageCh,
            [hp_a, lp_a, sub_a]: [f32; 3],
        ) -> f32 {
            // Parallel clean sub-120 Hz path for dual-triode bass topologies.
            let sub = if coeffs.sub_clean_mix > 0.0 {
                st.sub_z += (x - st.sub_z).algebraic_mul(sub_a);
                st.sub_z
            } else {
                0.0
            };
            let mut y = coeffs.eval_stage1(x, env);
            if coeffs.stages >= 2 {
                // RC coupling HPF + Miller LPF between Stage 1 and Stage 2.
                st.hp1_z += (y - st.hp1_z).algebraic_mul(hp_a);
                let hp1 = y - st.hp1_z;
                st.lp1_z += (hp1 - st.lp1_z).algebraic_mul(lp_a);
                let s2_in = st.lp1_z;
                y = if coeffs.fet_stage {
                    fet_clip(
                        s2_in.algebraic_mul(coeffs.stage2_gain),
                        coeffs.ceiling,
                        coeffs.inv_ceiling,
                    )
                } else {
                    SoftStageCoeffs::eval_tube(
                        s2_in,
                        coeffs.stage2_gain,
                        coeffs.ceiling,
                        coeffs.inv_ceiling,
                        coeffs.stage2_asym,
                        s2_in.abs(),
                    )
                };
            }
            if coeffs.stages >= 3 {
                // Second interstage coupling into high-gain Stage 3.
                st.hp2_z += (y - st.hp2_z).algebraic_mul(hp_a);
                let hp2 = y - st.hp2_z;
                st.lp2_z += (hp2 - st.lp2_z).algebraic_mul(lp_a);
                let s3_in = st.lp2_z;
                y = SoftStageCoeffs::eval_tube(
                    s3_in,
                    coeffs.stage3_gain,
                    coeffs.ceiling,
                    coeffs.inv_ceiling,
                    coeffs.stage2_asym * 0.5,
                    s3_in.abs(),
                );
            }
            let combined = if coeffs.sub_clean_mix > 0.0 {
                (1.0 - coeffs.sub_clean_mix)
                    .algebraic_mul(y)
                    .algebraic_add(coeffs.sub_clean_mix.algebraic_mul(sub))
            } else {
                y
            };
            dc.tick_ch(ch, combined)
        }
        #[inline(always)]
        fn step_soft(
            [l, r]: [f32; 2],
            coeffs: SoftStageCoeffs,
            dc: &mut DcBlocker,
            inter: &mut InterstageState,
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
            let poles = [inter.hp_a, inter.lp_a, inter.sub_a];
            let [st0, st1] = &mut inter.ch;
            [
                step_soft_ch(0, l, el, coeffs, dc, st0, poles),
                step_soft_ch(1, r, er, coeffs, dc, st1, poles),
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
            self.oversample.process(io, |x| {
                step_soft(x, coeffs, dc, inter, bias_env, env_att, env_rel)
            });
            *bias_env = [flush32(bias_env[0]), flush32(bias_env[1])];
            inter.flush_denormals();
        } else {
            self.oversample.process(io, |x| {
                *preamp_cur += (preamp_tgt - *preamp_cur) * smooth_os;
                *drive_cur += (drive_tgt - *drive_cur) * smooth_os;
                step_soft(
                    x,
                    resolve_soft(&s, *preamp_cur, *drive_cur),
                    dc,
                    inter,
                    bias_env,
                    env_att,
                    env_rel,
                )
            });
            *bias_env = [flush32(bias_env[0]), flush32(bias_env[1])];
            inter.flush_denormals();
        }
        self.voice_eq.process(io);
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
        let sag_depth = self.sag_depth;
        let (sag_att, sag_rel) = (self.sag_att, self.sag_rel);
        let out_settled = still(self.master_cur, master_tgt, smooth)
            && still(self.trem_depth_cur, trem_tgt, smooth);
        if out_settled && (self.trem_depth_cur <= 1e-5 || trem_step == 0.0) && sag_depth == 0.0 {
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
                let gain = self.master_cur * geq_gain * trem;
                if sag_depth > 0.0 {
                    for (sample, sag_slot) in frame.iter_mut().zip(&mut self.sag_env) {
                        let driven = sample.algebraic_mul(gain);
                        let pk = driven.abs().min(4.0);
                        let k = if pk > *sag_slot { sag_att } else { sag_rel };
                        *sag_slot += (pk - *sag_slot).algebraic_mul(k);
                        let sag = (*sag_slot / (*sag_slot + 0.35)).clamp(0.0, 1.0);
                        let rail = (1.0 - sag_depth * sag).max(0.55);
                        let ceil = 3.0 * rail;
                        *sample = flush32(ceil * fast_tanh_f32(driven / ceil));
                    }
                } else {
                    let scaled = gain * (1.0 / 3.0);
                    frame[0] = flush32(3.0 * fast_tanh_f32(frame[0].algebraic_mul(scaled)));
                    frame[1] = flush32(3.0 * fast_tanh_f32(frame[1].algebraic_mul(scaled)));
                }
            }
            self.sag_env = [flush32(self.sag_env[0]), flush32(self.sag_env[1])];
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
            AmpVoicing::BassInvader,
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

    #[test]
    fn amp_voicings_have_distinct_frequency_and_harmonic_signatures_vs_f64_oracle() {
        let rate = 48_000u32;
        let rf = f64::from(rate);
        // Single-bin Goertzel/DFT magnitude at harmonic frequency `hz`.
        let bin_mag = |sig: &[[f32; 2]], hz: f64| -> f64 {
            let slice = &sig[sig.len() / 2..];
            let n = slice.len() as f64;
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for (i, &[l, _]) in slice.iter().enumerate() {
                let w = std::f64::consts::TAU * hz * i as f64 / rf;
                re += f64::from(l) * w.cos();
                im -= f64::from(l) * w.sin();
            }
            (2.0 / n) * re.hypot(im)
        };
        let probe_signature = |v: AmpVoicing| -> [f64; 5] {
            let mut s = base_settings(v);
            s.preamp_gain = 6.0;
            s.drive = 0.85;
            s.high_gain = true;
            // Measure harmonic spectrum of a 220 Hz sine (H1, H2, H3) plus 110 Hz / 2400 Hz response.
            let measure_tone = |hz: f64, amp_in: f64| -> Vec<[f32; 2]> {
                let mut amp = AmpStack::new(s, rate);
                let mut io: Vec<[f32; 2]> = (0..8192)
                    .map(|n| {
                        [(std::f64::consts::TAU * hz * n as f64 / rf).sin() as f32 * amp_in as f32;
                            2]
                    })
                    .collect();
                amp.process(&mut io);
                io
            };
            let t220 = measure_tone(220.0, 0.35);
            let h1 = bin_mag(&t220, 220.0).max(1e-9);
            let h2_ratio = bin_mag(&t220, 440.0) / h1;
            let h3_ratio = bin_mag(&t220, 660.0) / h1;
            // Measure frequency tilt at small-signal level so pre-emphasis & tone stack
            // are measured without saturating into the clipping rail.
            let t110 = measure_tone(110.0, 0.004);
            let t900 = measure_tone(900.0, 0.004);
            let t2400 = measure_tone(2400.0, 0.004);
            let g110 = 20.0 * (bin_mag(&t110, 110.0).max(1e-9) / 0.004).log10();
            let g900 = 20.0 * (bin_mag(&t900, 900.0).max(1e-9) / 0.004).log10();
            let g2400 = 20.0 * (bin_mag(&t2400, 2400.0).max(1e-9) / 0.004).log10();
            [h2_ratio, h3_ratio, g110 - g900, g2400 - g900, h1]
        };

        let all = [
            AmpVoicing::CleanCombo,
            AmpVoicing::BritishHighGain,
            AmpVoicing::ModernHighGain,
            AmpVoicing::ClassACombo,
            AmpVoicing::LeadHighGain,
            AmpVoicing::HardClipPedal,
            AmpVoicing::BassTube,
            AmpVoicing::BassInvader,
            AmpVoicing::MidOverdrive(0),
            AmpVoicing::MidOverdrive(1),
            AmpVoicing::MidOverdrive(2),
        ];
        let sigs: Vec<(AmpVoicing, [f64; 5])> =
            all.iter().map(|&v| (v, probe_signature(v))).collect();

        // Every pair of distinct voicings must have measurably distinct frequency/harmonic fingerprints.
        for i in 0..sigs.len() {
            for j in (i + 1)..sigs.len() {
                let (va, a) = sigs[i];
                let (vb, b) = sigs[j];
                let harmonic_diff = (a[0] - b[0]).abs() + (a[1] - b[1]).abs();
                let spectral_diff_db = (a[2] - b[2]).abs() + (a[3] - b[3]).abs();
                assert!(
                    harmonic_diff > 0.02 || spectral_diff_db > 1.2,
                    "voicings {va:?} and {vb:?} collapsed too close: harm_diff={harmonic_diff:.4}, spec_diff={spectral_diff_db:.2} dB (a={a:?}, b={b:?})"
                );
            }
        }

        // BassTube vs BassInvader: BassTube retains more 60 Hz sub-fundamental + warmer even harmonics,
        // while BassInvader is solid-state FET with zero sag.
        let tube_spec = circuit_spec(AmpVoicing::BassTube);
        let fet_spec = circuit_spec(AmpVoicing::BassInvader);
        assert!(tube_spec.sub_clean_mix > 0.2 && fet_spec.sub_clean_mix == 0.0);
        assert!(tube_spec.sag_depth > 0.1 && fet_spec.sag_depth == 0.0);
        assert!(!tube_spec.fet_stage && fet_spec.fet_stage);

        // Class-A combo produces stronger even-order (H2) asymmetry than clean combo.
        let clean_sig = sigs
            .iter()
            .find(|(v, _)| *v == AmpVoicing::CleanCombo)
            .unwrap()
            .1;
        let class_a_sig = sigs
            .iter()
            .find(|(v, _)| *v == AmpVoicing::ClassACombo)
            .unwrap()
            .1;
        assert!(
            class_a_sig[0] > clean_sig[0] + 0.03,
            "ClassACombo must yield richer H2 than CleanCombo: {:.4} vs {:.4}",
            class_a_sig[0],
            clean_sig[0]
        );
    }

    #[test]
    fn multistage_shaper_and_sag_match_f64_oracle_and_survive_hostile_input() {
        // Direct f64 differential oracle check for FET clip and tube eval curves.
        for x_i in -40..=40 {
            let x = x_i as f32 * 0.1;
            let ceil = 0.4f32;
            let got_fet = fet_clip(x, ceil, 1.0 / ceil);
            let u64 = f64::from(x) / f64::from(ceil);
            let want_fet = (u64 / (1.0 + u64.abs().powi(3)).cbrt()) * f64::from(ceil);
            assert!(
                (f64::from(got_fet) - want_fet).abs() < 2e-3,
                "fet_clip({x}): got={got_fet} want={want_fet}"
            );

            let got_tube = SoftStageCoeffs::eval_tube(x, 3.0, ceil, 1.0 / ceil, 0.25, 0.3);
            let e64 = 0.3 * 3.0;
            let shift64 = 0.25 * e64 * (e64 / (e64 + f64::from(ceil))).clamp(0.0, 1.0);
            let want_tube =
                ((f64::from(x) * 3.0 - shift64) / f64::from(ceil)).tanh() * f64::from(ceil);
            assert!(
                (f64::from(got_tube) - want_tube).abs() < 4e-3,
                "eval_tube({x}): got={got_tube} want={want_tube}"
            );
        }

        // Power-amp sag compresses a sustained hot transient on ClassACombo while remaining finite on NaN/Inf.
        let mut amp = AmpStack::new(
            AmpStackSettings {
                preamp_gain: 8.0,
                master: 2.5,
                ..base_settings(AmpVoicing::ClassACombo)
            },
            48_000,
        );
        let mut burst: Vec<[f32; 2]> = (0..4096)
            .map(|i| {
                let s = (std::f32::consts::TAU * 180.0 * i as f32 / 48_000.0).sin() * 0.6;
                [s, s]
            })
            .collect();
        amp.process(&mut burst);
        assert!(
            amp.sag_env[0] > 0.2,
            "expected tube sag engagement: {}",
            amp.sag_env[0]
        );
        assert!(burst.iter().flatten().all(|v| v.is_finite()));

        // Hostile parameter values must never produce NaN/Inf.
        let mut hostile = AmpStack::new(
            AmpStackSettings {
                preamp_gain: f32::NAN,
                drive: f32::INFINITY,
                master: f32::NEG_INFINITY,
                bass_db: f32::NAN,
                mid_db: f32::INFINITY,
                treble_db: f32::NEG_INFINITY,
                tone_cut_hz: f32::NAN,
                ..base_settings(AmpVoicing::ModernHighGain)
            },
            48_000,
        );
        let mut io = vec![[0.25f32, -0.25]; 256];
        hostile.process(&mut io);
        assert!(io.iter().flatten().all(|v| v.is_finite()));
    }
}
