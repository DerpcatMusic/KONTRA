//! Ten-character harmonic saturator with bass-preserving crossover and 3-band EQ.
use crate::stage::{DcBlocker, ToneStack3};
use kontra_dsp_core::Halfband;
use kontra_dsp_core::math::{
    db_to_gain_f32 as db_to_lin, fast_exp_f32, fast_exp2_f32, fast_powf_pos_f32,
    fast_sin_cos_cycles_f32, fast_tanh_f32,
};
use kontra_dsp_core::simd::drive::blend_stereo_settled;
use kontra_dsp_core::{Biquad, finite_clamp, flush_f32 as flush32, high_pass, low_pass};
const DC_R: f32 = 0.998;
const MIX_CHUNK: usize = 256;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorSatSettings {
    pub character: u8,
    pub drive: f32,
    pub boost: bool,
    pub boost_db: f32,
    pub bass_saver: f32,
    pub lpf_hz: f32,
    pub hpf_hz: f32,
    pub bass_db: f32,
    pub mid_db: f32,
    pub mid_hz: f32,
    pub mid_q: f32,
    pub treble_db: f32,
    pub mix: f32,
}
#[inline(always)]
fn dc_tick_stereo(st: &mut [[f32; 2]; 2], [xl, xr]: [f32; 2], dc_r: f32) -> [f32; 2] {
    let yl = flush32((xl - st[0][0]).algebraic_add(dc_r.algebraic_mul(st[0][1])));
    let yr = flush32((xr - st[1][0]).algebraic_add(dc_r.algebraic_mul(st[1][1])));
    *st = [[xl, yl], [xr, yr]];
    [yl, yr]
}
#[inline(always)]
fn curve<const CHAR: u8>(x: f32, g: f32) -> f32 {
    let u = x * g;
    match CHAR {
        0 => fast_tanh_f32(u * (1.0 / 0.47)) * 0.47,
        1 => {
            let u2 = u * 2.0;
            (u * 1.05) / (1.0 + u2 * u2).sqrt()
        }
        2 => {
            const B: f32 = 0.32;
            const C: f32 = 0.47;
            const S: f32 = 1.051_636_2;
            const SCALE: f32 = 1.12 * S * S / C;
            (fast_tanh_f32(u * SCALE + B) - fast_tanh_f32(B)) * C
        }
        3 => {
            const C: f32 = 0.44;
            const INV_C: f32 = 1.15 / C;
            const INV_P: f32 = 1.0 / 2.2;
            let a = u * INV_C;
            (a / fast_powf_pos_f32(1.0 + fast_powf_pos_f32(a.abs(), 2.2), INV_P)) * C
        }
        4 => {
            // Subtract exact zero-input offsets at both stages so pure silence produces 0.0 (zero DC step pop).
            let s1 = fast_tanh_f32(u * 1.2 + 0.18) - fast_tanh_f32(0.18);
            (fast_tanh_f32(s1 * 1.4 - 0.08) - fast_tanh_f32(-0.08)) * 0.46
        }
        5 => {
            const C: f32 = 0.42;
            const SCALE: f32 = 1.22 / C;
            let a = u * SCALE;
            let e = fast_exp_f32(-a.abs().min(20.0));
            let v = if a < 0.0 { e - 1.0 } else { 1.0 - e };
            v * C
        }
        6 => fast_tanh_f32(u * 2.0) * 0.50,
        7 => {
            let v = if u >= 0.0 {
                fast_tanh_f32(u * 2.4)
            } else {
                fast_tanh_f32(u * 1.7)
            };
            v * 0.44
        }
        8 => {
            let s = fast_tanh_f32(u * 2.4);
            let (sin_pi_s, _) = fast_sin_cos_cycles_f32(0.5 * s);
            (s - 0.14 * sin_pi_s) * 0.44
        }
        _ => {
            let t = if u >= 0.0 { 0.27 } else { 0.34 };
            let r = (u * 1.18) / t;
            (r / (1.0 + r * r).sqrt()) * t
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
struct DualStageState {
    hpf_lp: [f32; 2],
    tilt_lp: [f32; 2],
    dc_st: [[f32; 2]; 2],
}
#[derive(Clone, Copy)]
struct DualStageParams {
    mode: u8,
    gain: f32,
    amount: f32,
    bias: f32,
    tilt_lo: f32,
    tilt_hi: f32,
    safety: bool,
}
#[inline(always)]
fn dual_shape(mode: u8, u: f32, bias: f32) -> f32 {
    match mode {
        1 => {
            let a = u * 2.2 + bias;
            let a2 = a * a;
            let b2 = bias * bias;
            (a / (1.0 + a2 * a2).sqrt().sqrt() - bias / (1.0 + b2 * b2).sqrt().sqrt()) * 0.55
        }
        2 => {
            let s = fast_tanh_f32(u * 2.5 + bias) - fast_tanh_f32(bias);
            let (wf, _) = fast_sin_cos_cycles_f32(0.75 * s);
            (s - 0.38 * wf) * 0.50
        }
        _ => (fast_tanh_f32(u * 1.45 + bias) - fast_tanh_f32(bias)) * 0.62,
    }
}
#[inline(always)]
fn run_dual_stage(
    st: &mut DualStageState,
    p: DualStageParams,
    [mut xl, mut xr]: [f32; 2],
    hpf_c: f32,
    tilt_c: f32,
    dc_r: f32,
) -> [f32; 2] {
    let raw = [xl, xr];
    if p.safety {
        st.hpf_lp[0] = flush32(st.hpf_lp[0] + (xl - st.hpf_lp[0]) * hpf_c);
        st.hpf_lp[1] = flush32(st.hpf_lp[1] + (xr - st.hpf_lp[1]) * hpf_c);
        xl -= st.hpf_lp[0];
        xr -= st.hpf_lp[1];
    }
    st.tilt_lp[0] = flush32(st.tilt_lp[0] + (xl - st.tilt_lp[0]) * tilt_c);
    st.tilt_lp[1] = flush32(st.tilt_lp[1] + (xr - st.tilt_lp[1]) * tilt_c);
    let tl = p.tilt_lo * st.tilt_lp[0] + p.tilt_hi * (xl - st.tilt_lp[0]);
    let tr = p.tilt_lo * st.tilt_lp[1] + p.tilt_hi * (xr - st.tilt_lp[1]);
    let wet = dc_tick_stereo(
        &mut st.dc_st,
        [
            dual_shape(p.mode, tl * p.gain, p.bias),
            dual_shape(p.mode, tr * p.gain, p.bias),
        ],
        dc_r,
    );
    let dry_g = 1.0 - p.amount;
    let out = [
        dry_g * raw[0] + p.amount * wet[0],
        dry_g * raw[1] + p.amount * wet[1],
    ];
    if p.safety {
        [fast_tanh_f32(out[0]), fast_tanh_f32(out[1])]
    } else {
        out
    }
}
#[derive(Clone, Debug)]
struct DualState {
    st: [DualStageState; 2],
    hpf_c: f32,
    tilt_c: f32,
}
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
enum SatStage {
    Kolor {
        hpf: Biquad,
        lpf: Biquad,
        tone: ToneStack3,
        sub_lp: [f32; 2],
        dc_st: [[f32; 2]; 2],
    },
    Dual(DualState),
}
#[derive(Clone, Debug)]
pub struct ColorSat {
    s: ColorSatSettings,
    rate: u32,
    stage: SatStage,
    sub_coeff: f32,
    dc_r: f32,
    drive_cur: f32,
    mix_cur: f32,
    saver_cur: f32,
    smooth: f32,
    smooth_os: f32,
    oversample: Halfband,
}
impl ColorSat {
    fn make_stage(dual: bool, rate: u32) -> SatStage {
        if dual {
            let os = 2.0 * rate as f32;
            SatStage::Dual(DualState {
                st: [DualStageState::default(); 2],
                hpf_c: 1.0 - (-std::f32::consts::TAU * 65.0 / os).exp(),
                tilt_c: 1.0 - (-std::f32::consts::TAU * 950.0 / os).exp(),
            })
        } else {
            SatStage::Kolor {
                hpf: high_pass(20.0, 0.707, rate),
                lpf: low_pass(20_000.0, 0.707, rate),
                tone: ToneStack3::new(120.0, 1000.0, 4000.0, rate),
                sub_lp: [0.0; 2],
                dc_st: [[0.0; 2]; 2],
            }
        }
    }
    #[must_use]
    pub fn new(s: ColorSatSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let smooth = 1.0 - (-1.0 / (0.008 * rate as f32)).exp();
        let smooth_os = 1.0 - (-1.0 / (0.008 * 2.0 * rate as f32)).exp();
        let sub_coeff = 1.0 - (-std::f32::consts::TAU * 160.0 / (2.0 * rate as f32)).exp();
        let mut sat = Self {
            s,
            rate,
            stage: Self::make_stage(s.character >= 128, rate),
            sub_coeff,
            dc_r: DcBlocker::pole_at_rate(DC_R, rate, 2),
            drive_cur: finite_clamp(s.drive, 0.0, 1.0, 0.5),
            mix_cur: finite_clamp(s.mix, 0.0, 1.0, 1.0),
            saver_cur: finite_clamp(s.bass_saver, 0.0, 1.0, 0.0),
            smooth,
            smooth_os,
            oversample: Halfband::new(rate),
        };
        sat.retune(s);
        sat
    }
    pub fn set(&mut self, s: ColorSatSettings) {
        if self.s == s {
            return;
        }
        let want_dual = s.character >= 128;
        if want_dual != matches!(self.stage, SatStage::Dual(_)) {
            self.stage = Self::make_stage(want_dual, self.rate);
        }
        self.s = s;
        self.retune(s);
    }
    pub fn reset(&mut self) {
        match &mut self.stage {
            SatStage::Kolor {
                hpf,
                lpf,
                tone,
                sub_lp,
                dc_st,
            } => {
                hpf.reset();
                lpf.reset();
                tone.reset();
                *sub_lp = [0.0; 2];
                *dc_st = [[0.0; 2]; 2];
            }
            SatStage::Dual(d) => d.st = [DualStageState::default(); 2],
        }
        self.drive_cur = finite_clamp(self.s.drive, 0.0, 1.0, 0.5);
        self.mix_cur = finite_clamp(self.s.mix, 0.0, 1.0, 1.0);
        self.saver_cur = finite_clamp(self.s.bass_saver, 0.0, 1.0, 0.0);
        self.oversample.reset();
    }
    fn retune(&mut self, s: ColorSatSettings) {
        let SatStage::Kolor { hpf, lpf, tone, .. } = &mut self.stage else {
            return;
        };
        let r = self.rate;
        let max_hz = (0.47 * r as f32).max(20.0);
        hpf.retune(&high_pass(
            finite_clamp(s.hpf_hz, 10.0, max_hz, 20.0),
            0.707,
            r,
        ));
        lpf.retune(&low_pass(
            finite_clamp(s.lpf_hz, 10.0, max_hz, max_hz),
            0.707,
            r,
        ));
        tone.retune(
            120.0,
            finite_clamp(s.bass_db, -15.0, 15.0, 0.0),
            finite_clamp(s.mid_hz, 120.0, 8000.0, 1000.0),
            finite_clamp(s.mid_q, 0.3, 8.0, 1.0),
            finite_clamp(s.mid_db, -15.0, 15.0, 0.0),
            4000.0,
            finite_clamp(s.treble_db, -15.0, 15.0, 0.0),
            r,
        );
    }
    #[inline(always)]
    fn process_oversampled<const CHAR: u8>(
        &mut self,
        chunk: &mut [[f32; 2]],
        drive_tgt: f32,
        saver_tgt: f32,
        boost_lin: f32,
    ) {
        let (smooth_os, sub_c, dc_r) = (self.smooth_os, self.sub_coeff, self.dc_r);
        let drive_cur = &mut self.drive_cur;
        let saver_cur = &mut self.saver_cur;
        let SatStage::Kolor { sub_lp, dc_st, .. } = &mut self.stage else {
            return;
        };
        #[inline(always)]
        fn step<const C: u8>(
            [x0, x1]: [f32; 2],
            sub_lp: &mut [f32; 2],
            dc_st: &mut [[f32; 2]; 2],
            sub_c: f32,
            dc_r: f32,
            gain: f32,
            saver: f32,
        ) -> [f32; 2] {
            let sub0 = sub_lp[0].algebraic_add((x0 - sub_lp[0]).algebraic_mul(sub_c));
            let sub1 = sub_lp[1].algebraic_add((x1 - sub_lp[1]).algebraic_mul(sub_c));
            *sub_lp = [flush32(sub0), flush32(sub1)];
            let [d0, d1] = dc_tick_stereo(
                dc_st,
                [
                    curve::<C>(x0 - saver.algebraic_mul(sub0), gain),
                    curve::<C>(x1 - saver.algebraic_mul(sub1), gain),
                ],
                dc_r,
            );
            [
                d0 + saver.algebraic_mul(sub0),
                d1 + saver.algebraic_mul(sub1),
            ]
        }
        if (*drive_cur - drive_tgt).abs() < 1e-6 && (*saver_cur - saver_tgt).abs() < 1e-6 {
            (*drive_cur, *saver_cur) = (drive_tgt, saver_tgt);
            let gain = 1.68 * fast_exp2_f32(2.0 * drive_tgt) * boost_lin;
            if CHAR == 0 {
                self.oversample
                    .process_colorsat_char0(chunk, gain, saver_tgt, sub_c, sub_lp, dc_st, dc_r);
            } else if saver_tgt == 0.0 {
                self.oversample.process(chunk, |[x0, x1]| {
                    dc_tick_stereo(
                        dc_st,
                        [curve::<CHAR>(x0, gain), curve::<CHAR>(x1, gain)],
                        dc_r,
                    )
                });
            } else {
                self.oversample.process(chunk, |x| {
                    step::<CHAR>(x, sub_lp, dc_st, sub_c, dc_r, gain, saver_tgt)
                });
            }
        } else {
            self.oversample.process(chunk, |x| {
                *drive_cur += (drive_tgt - *drive_cur) * smooth_os;
                *saver_cur += (saver_tgt - *saver_cur) * smooth_os;
                let gain = 1.68 * fast_exp2_f32(2.0 * *drive_cur) * boost_lin;
                step::<CHAR>(x, sub_lp, dc_st, sub_c, dc_r, gain, *saver_cur)
            });
        }
    }
    fn process_dual(&mut self, io: &mut [[f32; 2]], code: u8) {
        let sb = (code & 1) != 0;
        let sa = ((code >> 1) & 1) != 0;
        let tri = code >> 2;
        let routing = tri / 9;
        let rem = tri % 9;
        let stage_p = |mode: u8, drive: f32, amount: f32, bias: f32, tilt: f32, safety: bool| {
            let t = (finite_clamp(tilt, 0.0, 1.0, 0.5) - 0.5) * 2.0;
            DualStageParams {
                mode,
                gain: fast_exp2_f32(4.0 * finite_clamp(drive, 0.0, 1.0, 0.5)),
                amount: finite_clamp(amount, 0.0, 1.0, 0.5),
                bias: (finite_clamp(bias, 0.0, 1.0, 0.5) - 0.5) * 0.85,
                tilt_lo: fast_exp2_f32(-0.9 * t),
                tilt_hi: fast_exp2_f32(0.9 * t),
                safety,
            }
        };
        let pa = stage_p(
            rem / 3,
            self.s.drive,
            self.s.boost_db,
            self.s.bass_saver,
            self.s.lpf_hz,
            sa,
        );
        let pb = stage_p(
            rem % 3,
            self.s.hpf_hz,
            self.s.bass_db,
            self.s.mid_db,
            self.s.mid_hz,
            sb,
        );
        let blend = finite_clamp(self.s.mid_q, 0.0, 1.0, 0.5);
        let mix_tgt = finite_clamp(self.s.mix, 0.0, 1.0, 1.0);
        let (smooth, dc_r) = (self.smooth, self.dc_r);
        let SatStage::Dual(dual) = &mut self.stage else {
            return;
        };
        let (hpf_c, tilt_c) = (dual.hpf_c, dual.tilt_c);
        let dual_st = &mut dual.st;
        let mut dry = [[0.0f32; 2]; MIX_CHUNK];
        for chunk in io.chunks_mut(MIX_CHUNK) {
            let n = chunk.len();
            let need_dry = mix_tgt < 1.0 || (self.mix_cur - 1.0).abs() > 1e-6;
            if need_dry && let Some(d) = dry.get_mut(..n) {
                d.copy_from_slice(chunk);
            }
            self.oversample.process(chunk, |x| {
                let [st_a, st_b] = dual_st;
                let (first, second) = match routing {
                    1 => {
                        let b = run_dual_stage(st_b, pb, x, hpf_c, tilt_c, dc_r);
                        let a = run_dual_stage(st_a, pa, b, hpf_c, tilt_c, dc_r);
                        (b, a)
                    }
                    2 => (
                        run_dual_stage(st_a, pa, x, hpf_c, tilt_c, dc_r),
                        run_dual_stage(st_b, pb, x, hpf_c, tilt_c, dc_r),
                    ),
                    _ => {
                        let a = run_dual_stage(st_a, pa, x, hpf_c, tilt_c, dc_r);
                        let b = run_dual_stage(st_b, pb, a, hpf_c, tilt_c, dc_r);
                        (a, b)
                    }
                };
                let w1 = 1.0 - blend;
                [
                    w1 * first[0] + blend * second[0],
                    w1 * first[1] + blend * second[1],
                ]
            });
            if need_dry && let Some(d) = dry.get(..n) {
                if (self.mix_cur - mix_tgt).abs() < 1e-6 {
                    self.mix_cur = mix_tgt;
                    blend_stereo_settled(chunk, d, mix_tgt);
                } else {
                    for (f, &df) in chunk.iter_mut().zip(d.iter()) {
                        self.mix_cur += (mix_tgt - self.mix_cur) * smooth;
                        let w = self.mix_cur;
                        f[0] = flush32(df[0] + (f[0] - df[0]) * w);
                        f[1] = flush32(df[1] + (f[1] - df[1]) * w);
                    }
                }
            }
        }
        if (self.mix_cur - mix_tgt).abs() < 1e-6 {
            self.mix_cur = mix_tgt;
        }
    }
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        if let Some(code) = self.s.character.checked_sub(128) {
            self.process_dual(io, code);
            return;
        }
        let character = self.s.character % 10;
        let boost_lin = if self.s.boost {
            db_to_lin(finite_clamp(self.s.boost_db, 0.0, 24.0, 0.0))
        } else {
            1.0
        };
        let drive_tgt = finite_clamp(self.s.drive, 0.0, 1.0, 0.5);
        let mix_tgt = finite_clamp(self.s.mix, 0.0, 1.0, 1.0);
        let saver_tgt = finite_clamp(self.s.bass_saver, 0.0, 1.0, 0.0);
        let smooth = self.smooth;
        let use_hpf = self.s.hpf_hz > 11.0;
        let use_lpf = self.s.lpf_hz < 19_500.0;
        macro_rules! run_wet {
            ($buf:expr) => {
                if use_hpf && let SatStage::Kolor { hpf, .. } = &mut self.stage {
                    hpf.process($buf);
                }
                match character {
                    0 => self.process_oversampled::<0>($buf, drive_tgt, saver_tgt, boost_lin),
                    1 => self.process_oversampled::<1>($buf, drive_tgt, saver_tgt, boost_lin),
                    2 => self.process_oversampled::<2>($buf, drive_tgt, saver_tgt, boost_lin),
                    3 => self.process_oversampled::<3>($buf, drive_tgt, saver_tgt, boost_lin),
                    4 => self.process_oversampled::<4>($buf, drive_tgt, saver_tgt, boost_lin),
                    5 => self.process_oversampled::<5>($buf, drive_tgt, saver_tgt, boost_lin),
                    6 => self.process_oversampled::<6>($buf, drive_tgt, saver_tgt, boost_lin),
                    7 => self.process_oversampled::<7>($buf, drive_tgt, saver_tgt, boost_lin),
                    8 => self.process_oversampled::<8>($buf, drive_tgt, saver_tgt, boost_lin),
                    _ => self.process_oversampled::<9>($buf, drive_tgt, saver_tgt, boost_lin),
                }
                if let SatStage::Kolor { lpf, tone, .. } = &mut self.stage {
                    if use_lpf {
                        lpf.process($buf);
                    }
                    tone.process($buf);
                }
            };
        }
        let mix_settled = (self.mix_cur - mix_tgt).abs() < 1e-6;
        if mix_settled && mix_tgt >= 1.0 {
            self.mix_cur = 1.0;
            run_wet!(io);
            return;
        }
        if mix_settled {
            self.mix_cur = mix_tgt;
        }
        let mut dry = [[0.0f32; 2]; MIX_CHUNK];
        for chunk in io.chunks_mut(MIX_CHUNK) {
            let n = chunk.len();
            if let Some(d) = dry.get_mut(..n) {
                d.copy_from_slice(chunk);
            }
            run_wet!(chunk);
            if let Some(d) = dry.get(..n) {
                if mix_settled {
                    blend_stereo_settled(chunk, d, mix_tgt);
                } else {
                    for (frame, d) in chunk.iter_mut().zip(d) {
                        self.mix_cur += (mix_tgt - self.mix_cur) * smooth;
                        let w = self.mix_cur;
                        let inv = 1.0 - w;
                        frame[0] = flush32(
                            inv.algebraic_mul(d[0])
                                .algebraic_add(w.algebraic_mul(frame[0])),
                        );
                        frame[1] = flush32(
                            inv.algebraic_mul(d[1])
                                .algebraic_add(w.algebraic_mul(frame[1])),
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_ten_characters_produce_finite_distinct_saturation() {
        let mut rms_by_mode = [0.0f32; 10];
        for m in 0..10u8 {
            let mut sat = ColorSat::new(
                ColorSatSettings {
                    character: m,
                    drive: 0.75,
                    boost: false,
                    boost_db: 6.0,
                    bass_saver: 0.0,
                    lpf_hz: 18_000.0,
                    hpf_hz: 20.0,
                    bass_db: 0.0,
                    mid_db: 0.0,
                    mid_hz: 1000.0,
                    mid_q: 1.0,
                    treble_db: 0.0,
                    mix: 1.0,
                },
                48_000,
            );
            let mut io: Vec<[f32; 2]> = (0..1024)
                .map(|n| [(std::f32::consts::TAU * 330.0 * n as f32 / 48_000.0).sin() * 0.4; 2])
                .collect();
            let dry = io.clone();
            sat.process(&mut io);
            assert!(io.iter().flatten().all(|v| v.is_finite()), "mode {m}");
            assert_ne!(io, dry, "mode {m} must alter input");
            let e: f32 = io.iter().map(|[l, _]| l * l).sum();
            rms_by_mode[usize::from(m)] = (e / 1024.0).sqrt();
            assert!(rms_by_mode[usize::from(m)] > 0.02, "mode {m} too quiet");
        }
    }
}
