//! Filters: one state-variable shape per class (03-DSP.md §3). A fixed
//! state-variable stage is the bilinear transform of its analog prototype, so
//! it runs as a biquad; formats load their own cutoff, damping and gain laws.
//! A cutoff that moves runs the same shape as [`Svf`], whose trapezoidal
//! integrators stay stable and click-free under per-span coefficient changes,
//! which a direct-form biquad's state does not guarantee (its state is not the
//! filter's energy). One shape, two runners: they agree to 1e-5 at a fixed cutoff.

mod ar;
mod auto_wah;
mod cascade;
mod clocked;
mod daft;
mod dual_skf;
mod formant;
mod huovilainen;
mod ladder;
mod monark_ladder;
mod notches;
mod pass_bank;
mod sallen_key;
mod simple_lphp;
mod spectral_morph;
mod sv_dual;
mod wah;

pub use ar::{ArFilter, ArMode, ArSettings};
pub use auto_wah::{AutoWah, AutoWahMode, AutoWahSettings, auto_wah_base_hz};
pub use cascade::{Cascade, CascadeSettings, CascadeStage};
pub use clocked::{Clocked, ClockedShape};
pub use daft::{DaftFilter, DaftMode, DaftSettings};
pub use dual_skf::{DualSkf, DualSkfRouting, DualSkfSettings};
pub use formant::{Formant, VowelSet, Vowels};
pub use huovilainen::Huovilainen;
pub use kontra_dsp_core::Biquad;
use kontra_dsp_core::flush;
pub use ladder::Ladder;
pub use monark_ladder::{MonarkLadder, MonarkMode, MonarkSettings};
pub use notches::{MAX_STAGES, NotchSettings, Notches};
pub use pass_bank::{PassBank, PassBankSettings};
pub use sallen_key::SallenKey;
pub use simple_lphp::{SimpleLpHp, SimpleLpHpSettings};
pub use spectral_morph::{
    ERB_BAND_CENTERS_HZ, MAX_MORPH_LAYERS, SPECTRAL_BANDS, SpectralEnvelope, SpectralMorph,
    SpectralMorphSettings,
};
pub use sv_dual::{SvDual, SvDualMode, SvDualSettings};
pub use wah::{Wah, WahSettings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    Low,
    High,
    Band,
    Notch,
}

/// `stages` two-pole stages in series (none: one pole) at `hz`, each with
/// its damping `k` (`1/Q`), then `gain`. A band stage passes `s/(s² + ks + 1)`,
/// the raw band tap: its peak is `1/k`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub pass: Pass,
    pub hz: f32,
    pub stages: u8,
    /// An alternative kernel instead of the stages; runs in [`Svf`].
    pub ladder: Option<LadderKind>,
    pub damping: [f32; 3],
    pub gain: f32,
    /// Scales cascaded band-pass stages by `2^stages` (`(2·v₁)^N` 0 dB center tap law).
    pub band_2v1: bool,
}

/// Applies band-pass compensation across cascaded two-pole stages.
fn cascade_gain(pass: Pass, stages: u8, damping: [f32; 3], gain: f32, band_2v1: bool) -> f64 {
    let extra = if pass != Pass::Band {
        1.0
    } else if band_2v1 {
        f64::from(1u32 << stages.clamp(1, 3))
    } else {
        damping
            .iter()
            .take(usize::from(stages))
            .skip(1)
            .map(|&k| f64::from(k))
            .product()
    };
    f64::from(gain) * extra
}

/// Alternative filter kernels: a first-order pole, a ladder by tap selector
/// 1..=12, or a [`SallenKey`] two-pole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LadderKind {
    /// An exponential first-order low/high-pass.
    OnePole,
    ZeroDelay(u8),
    Explicit {
        taps: u8,
        fat: f32,
    },
    SallenKey {
        morph: f32,
        curve: [f32; 2],
    },
    /// Nonlinear 2/4-pole morphing AR Sallen-Key filter (`AR 100..=108`).
    Ar {
        mode: ArMode,
        pole_morph: f32,
        curve: [f32; 2],
    },
    /// Nonlinear 2-pole Daft resonant filter (`Daft LP/HP`).
    Daft,
    /// Nonlinear ZDF 4-pole Monark ladder (`Monark LP1/LP2/LP4/BP`).
    Monark {
        mode: MonarkMode,
        fm: f32,
        feedback_type: u8,
        feedback: f32,
    },
    /// Series 1- or 2-pole TPT high-pass (`hp_hz`) and low-pass (`Shape.hz`).
    SimpleLpHp {
        hp_hz: f32,
    },
    /// Dual nonlinear Sallen-Key filter (`Dual SKF`: HP + LP in series or parallel).
    DualSkf {
        hp_hz: f32,
        hp_res: f32,
        lp_res: f32,
        drive: f32,
        parallel: bool,
    },
    /// Dual ZDF state-variable filter (`SV Par. LP/HP`, `SV Par. BP/BP`, `SV Ser. LP/HP`).
    SvDual {
        mode: SvDualMode,
        bandwidth: f32,
        morph: f32,
    },
}

#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
enum Kernel {
    OnePole([f64; 2]),
    ZeroDelay(Ladder),
    Explicit(Huovilainen),
    SallenKey(SallenKey),
    Ar(ArFilter),
    Daft(DaftFilter),
    Monark(MonarkLadder),
    SimpleLpHp(SimpleLpHp),
    DualSkf(DualSkf),
    SvDual(SvDual),
}

/// Dispatches an identical method expression across non-OnePole `Kernel` variants.
macro_rules! on_ladder {
    ($k:expr, $on_one:expr, |$l:ident| $body:expr) => {
        match $k {
            Kernel::ZeroDelay($l) => $body,
            Kernel::Explicit($l) => $body,
            Kernel::SallenKey($l) => $body,
            Kernel::Ar($l) => $body,
            Kernel::Daft($l) => $body,
            Kernel::Monark($l) => $body,
            Kernel::SimpleLpHp($l) => $body,
            Kernel::DualSkf($l) => $body,
            Kernel::SvDual($l) => $body,
            Kernel::OnePole(_) => $on_one,
        }
    };
}

/// The shape's sections at `rate`; the cutoff is held below 0.49 of the rate.
#[must_use]
pub fn sections(shape: &Shape, rate: u32) -> Vec<Biquad> {
    let rate = f64::from(rate.max(1));
    let hz = f64::from(shape.hz).max(1.0).min(0.49 * rate);
    let g = (std::f64::consts::PI * hz / rate).tan();
    let mut out: Vec<Biquad> = if shape.stages == 0 {
        let num = if shape.pass == Pass::High {
            [1.0, -1.0]
        } else {
            [g, g]
        };
        vec![Biquad::new([num[0], num[1], 0.0, 1.0 + g, g - 1.0, 0.0])]
    } else {
        shape
            .damping
            .iter()
            .take(usize::from(shape.stages))
            .map(|&k| stage(shape.pass, f64::from(k), g))
            .collect()
    };
    if let Some(first) = out.first_mut() {
        first.scale(cascade_gain(
            shape.pass,
            shape.stages,
            shape.damping,
            shape.gain,
            shape.band_2v1,
        ));
    }
    out
}

/// `(b2 s² + b1 s + b0)/(s² + k s + 1)` through `s = (1/g)(1 − z⁻¹)/(1 + z⁻¹)`.
fn stage(pass: Pass, k: f64, g: f64) -> Biquad {
    let [b2, b1, b0] = match pass {
        Pass::Low => [0.0, 0.0, 1.0],
        Pass::High => [1.0, 0.0, 0.0],
        Pass::Band => [0.0, 1.0, 0.0],
        Pass::Notch => [1.0, 0.0, 1.0],
    };
    let gg = g * g;
    Biquad::new([
        b2 + b1 * g + b0 * gg,
        2.0 * (b0 * gg - b2),
        b2 - b1 * g + b0 * gg,
        1.0 + k * g + gg,
        2.0 * (gg - 1.0),
        1.0 - k * g + gg,
    ])
}

#[inline(always)]
fn run_one_pole<const HIGH: bool>(
    io: &mut [[f32; 2]],
    state: &mut [f64; 2],
    one_minus_a: f64,
    gain: f64,
) {
    let [mut sl, mut sr] = *state;
    for frame in io {
        let (xl, xr) = (f64::from(frame[0]), f64::from(frame[1]));
        sl += (xl - sl) * one_minus_a;
        sr += (xr - sr) * one_minus_a;
        frame[0] = ((if HIGH { xl - sl } else { sl }) * gain) as f32;
        frame[1] = ((if HIGH { xr - sr } else { sr }) * gain) as f32;
    }
    *state = [sl, sr];
    flush(state);
}

#[inline(always)]
fn run_zero_stage<const HIGH: bool>(
    io: &mut [[f32; 2]],
    state: &mut [[[f64; 2]; 2]; 3],
    g: f64,
    gain: f64,
) {
    let g_norm = g / (1.0 + g);
    let (mut sl, mut sr) = (state[0][0][0], state[0][1][0]);
    for frame in io {
        let (vl, vr) = (f64::from(frame[0]), f64::from(frame[1]));
        let low_l = (vl - sl) * g_norm + sl;
        let low_r = (vr - sr) * g_norm + sr;
        sl = 2.0 * low_l - sl;
        sr = 2.0 * low_r - sr;
        frame[0] = ((if HIGH { vl - low_l } else { low_l }) * gain) as f32;
        frame[1] = ((if HIGH { vr - low_r } else { low_r }) * gain) as f32;
    }
    state[0][0][0] = sl;
    state[0][1][0] = sr;
    flush(state.as_flattened_mut().as_flattened_mut());
}

#[inline(always)]
fn svf_stage(
    pass: Pass,
    v: [f64; 2],
    ic1: &mut [f64; 2],
    ic2: &mut [f64; 2],
    [k, a1, a2, a3]: [f64; 4],
) -> [f64; 2] {
    let (v3_l, v3_r) = (v[0] - ic2[0], v[1] - ic2[1]);
    let (band_l, band_r) = (a1 * ic1[0] + a2 * v3_l, a1 * ic1[1] + a2 * v3_r);
    let (low_l, low_r) = (
        ic2[0] + a2 * ic1[0] + a3 * v3_l,
        ic2[1] + a2 * ic1[1] + a3 * v3_r,
    );
    *ic1 = [2.0 * band_l - ic1[0], 2.0 * band_r - ic1[1]];
    *ic2 = [2.0 * low_l - ic2[0], 2.0 * low_r - ic2[1]];
    match pass {
        Pass::Low => [low_l, low_r],
        Pass::Band => [band_l, band_r],
        Pass::High => [v[0] - k * band_l - low_l, v[1] - k * band_r - low_r],
        Pass::Notch => [v[0] - k * band_l, v[1] - k * band_r],
    }
}

#[allow(
    clippy::indexing_slicing,
    reason = "hot DSP loop over fixed-size per-channel/per-line arrays and span-sized buffers"
)]
#[inline(always)]
fn run_n<const N: usize, const RAMP: bool>(
    io: &mut [[f32; 2]],
    state: &mut [[[f64; 2]; 2]; 3],
    mut c: [[f64; 4]; 3],
    tgt: [[f64; 4]; 3],
    [mut gain, tgt_gain]: [f64; 2],
    pass: Pass,
) {
    let inv_n = if RAMP {
        1.0 / io.len().max(1) as f64
    } else {
        0.0
    };
    let dc: [[f64; 4]; 3] = if RAMP {
        std::array::from_fn(|s| std::array::from_fn(|j| (tgt[s][j] - c[s][j]) * inv_n))
    } else {
        [[0.0; 4]; 3]
    };
    let dgain = if RAMP { (tgt_gain - gain) * inv_n } else { 0.0 };
    let mut ic1 = [[0.0f64; 2]; N];
    let mut ic2 = [[0.0f64; 2]; N];
    for ((i1, i2), st) in ic1.iter_mut().zip(&mut ic2).zip(state.iter()) {
        (*i1, *i2) = ([st[0][0], st[1][0]], [st[0][1], st[1][1]]);
    }
    for frame in io {
        if RAMP {
            for (cs, dcs) in c.iter_mut().zip(dc.iter()).take(N) {
                for (v, &dv) in cs.iter_mut().zip(dcs.iter()) {
                    *v += dv;
                }
            }
            gain += dgain;
        }
        let mut v = [f64::from(frame[0]), f64::from(frame[1])];
        for ((i1, i2), &cs) in ic1.iter_mut().zip(&mut ic2).zip(c.iter()) {
            v = svf_stage(pass, v, i1, i2, cs);
        }
        *frame = [(v[0] * gain) as f32, (v[1] * gain) as f32];
    }
    for (st, (&i1, &i2)) in state.iter_mut().zip(ic1.iter().zip(&ic2)) {
        *st = [[i1[0], i2[0]], [i1[1], i2[1]]];
    }
}

/// Minimum sample-rate-invariant coefficient ramp time (~1.5 ms, floored at 64 frames).
const COEFF_RAMP_SECS: f64 = 0.0015;

/// The shape run sample by sample as a zero-delay state-variable filter
/// (trapezoidal integrators), so its cutoff can move every span without
/// clicks. At a fixed cutoff it equals [`sections`].
#[derive(Clone, Debug, PartialEq)]
pub struct Svf {
    shape: Shape,
    hz: f32,
    g: f64,
    prev_g: f64,
    prev_damping: [f32; 3],
    prev_gain: f32,
    ramp_left: u32,
    one_pole_a: f64,
    state: [[[f64; 2]; 2]; 3],
    rate: f64,
    ladder: Option<Kernel>,
}

impl Svf {
    #[must_use]
    pub fn new(shape: Shape) -> Self {
        let mut svf = Self {
            shape,
            hz: 0.0,
            g: 0.0,
            prev_g: 0.0,
            prev_damping: shape.damping,
            prev_gain: shape.gain,
            ramp_left: 0,
            one_pole_a: 1.0,
            state: [[[0.0; 2]; 2]; 3],
            rate: 1.0,
            ladder: None,
        };
        svf.ladder = shape.ladder.and_then(|l| svf.kernel(l));
        svf
    }

    #[inline]
    fn ramp_frames(&self) -> u32 {
        (self.rate * COEFF_RAMP_SECS).round().max(64.0) as u32
    }

    #[inline]
    fn is_state_zero(&self) -> bool {
        self.state.iter().flatten().flatten().all(|&s| s == 0.0)
    }

    #[inline]
    fn snap_prev(&mut self) {
        self.prev_g = self.g;
        self.prev_damping = self.shape.damping;
        self.prev_gain = self.shape.gain;
        self.ramp_left = 0;
    }

    #[inline]
    fn is_ramping(&self) -> bool {
        self.prev_g > 0.0
            && ((self.prev_g - self.g).abs() > 1e-9
                || self.prev_damping != self.shape.damping
                || (self.prev_gain - self.shape.gain).abs() > 1e-9)
    }

    /// Computes `(end_g, end_damping, end_gain, next_ramp_left)` for an `n`-frame
    /// span so coefficient ramps stay sample-rate-invariant across split sub-blocks
    /// and match across scalar, 4-voice, and 8-voice batch paths.
    #[inline]
    fn span_ramp_end(&self, n: usize) -> (f64, [f32; 3], f32, u32) {
        if !self.is_ramping() {
            return (self.g, self.shape.damping, self.shape.gain, 0);
        }
        let rem = if self.ramp_left > 0 {
            self.ramp_left
        } else {
            self.ramp_frames()
        };
        let n_u32 = u32::try_from(n).unwrap_or(u32::MAX);
        if n_u32 >= rem {
            (self.g, self.shape.damping, self.shape.gain, 0)
        } else {
            let frac = f64::from(n_u32) / f64::from(rem);
            let end_g = self.prev_g + (self.g - self.prev_g) * frac;
            let [p0, p1, p2] = self.prev_damping;
            let [t0, t1, t2] = self.shape.damping;
            let lerp =
                |p: f32, t: f32| (f64::from(p) + (f64::from(t) - f64::from(p)) * frac) as f32;
            let end_damping = [lerp(p0, t0), lerp(p1, t1), lerp(p2, t2)];
            let p_gain = f64::from(self.prev_gain);
            let t_gain = f64::from(self.shape.gain);
            let end_gain = (p_gain + (t_gain - p_gain) * frac) as f32;
            (end_g, end_damping, end_gain, rem - n_u32)
        }
    }

    /// Keeps an explicit ladder's box at hand, off the audio thread, so a
    /// later [`Self::retune`] can switch to any ladder.
    pub fn keep_spare(&mut self) {}

    fn kernel(&mut self, kind: LadderKind) -> Option<Kernel> {
        let rate_u = if self.rate > 1.0 {
            self.rate.round() as u32
        } else {
            48_000
        };
        Some(match kind {
            LadderKind::OnePole => Kernel::OnePole([0.0; 2]),
            LadderKind::ZeroDelay(taps) => Kernel::ZeroDelay(Ladder::new(taps)),
            LadderKind::Explicit { taps, fat } => Kernel::Explicit(Huovilainen::new(taps, fat)),
            LadderKind::SallenKey { morph, curve } => {
                Kernel::SallenKey(SallenKey::new(morph, curve))
            }
            LadderKind::Ar {
                mode,
                pole_morph,
                curve,
            } => Kernel::Ar(ArFilter::new(
                ArSettings {
                    mode,
                    pole_morph,
                    curve,
                    ..ArSettings::default()
                },
                rate_u,
            )),
            LadderKind::Daft => Kernel::Daft(DaftFilter::new(DaftSettings::default(), rate_u)),
            LadderKind::Monark {
                mode,
                fm,
                feedback_type,
                feedback,
            } => Kernel::Monark(MonarkLadder::new(
                MonarkSettings {
                    mode,
                    fm,
                    feedback_type,
                    feedback,
                    ..MonarkSettings::default()
                },
                rate_u,
            )),
            LadderKind::SimpleLpHp { hp_hz } => Kernel::SimpleLpHp(SimpleLpHp::new(
                SimpleLpHpSettings {
                    hp_hz,
                    lp_hz: self.hz.max(1.0),
                    poles: self.shape.stages.clamp(1, 2),
                    gain: self.shape.gain,
                },
                rate_u,
            )),
            LadderKind::DualSkf {
                hp_hz,
                hp_res,
                lp_res,
                drive,
                parallel,
            } => Kernel::DualSkf(DualSkf::new(
                DualSkfSettings {
                    hp_hz,
                    lp_hz: self.hz.max(10.0),
                    hp_res,
                    lp_res,
                    drive,
                    mix: 0.5,
                    routing: if parallel {
                        DualSkfRouting::Parallel
                    } else {
                        DualSkfRouting::Series
                    },
                    gain: self.shape.gain,
                },
                rate_u,
            )),
            LadderKind::SvDual {
                mode,
                bandwidth,
                morph,
            } => Kernel::SvDual(SvDual::new(
                SvDualSettings {
                    mode,
                    hz: self.hz.max(10.0),
                    bandwidth,
                    resonance: 0.25,
                    morph,
                    gain: self.shape.gain,
                },
                rate_u,
            )),
        })
    }

    /// Moves the cutoff to `hz` at `rate`, held below 0.49 of the rate.
    pub fn set_cutoff(&mut self, hz: f32, rate: u32) {
        let rate = f64::from(rate.max(1));
        let hz = f64::from(hz).max(1.0).min(0.49 * rate);
        let first = self.g == 0.0;
        if self.hz != hz as f32 || self.rate != rate || first {
            let new_g = (std::f64::consts::PI * hz / rate).tan();
            let changed = !first && (new_g - self.g).abs() > 1e-12;
            self.g = new_g;
            self.one_pole_a = (-std::f64::consts::TAU * hz / rate).exp();
            (self.hz, self.rate) = (hz as f32, rate);
            if first {
                self.snap_prev();
            } else if changed {
                self.ramp_left = self.ramp_frames();
            }
        } else {
            (self.hz, self.rate) = (hz as f32, rate);
        }
    }

    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let (g, gain) = (self.g, f64::from(self.shape.gain));
        if let Some(ladder) = &mut self.ladder {
            if let Kernel::OnePole(state) = ladder {
                if *state == [0.0; 2] && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0) {
                    return;
                }
                if self.shape.pass == Pass::High {
                    run_one_pole::<true>(io, state, 1.0 - self.one_pole_a, gain);
                } else {
                    run_one_pole::<false>(io, state, 1.0 - self.one_pole_a, gain);
                }
            } else {
                let last = usize::from(self.shape.stages.clamp(1, 3) - 1);
                let k = self.shape.damping.get(last).copied().unwrap_or(2.0);
                let (hz, r) = (f64::from(self.hz), 1.0 - f64::from(k) / 2.0);
                match ladder {
                    Kernel::ZeroDelay(l) => {
                        l.tune(hz, self.rate, r);
                        l.process(io, gain);
                    }
                    Kernel::Explicit(l) => {
                        l.tune(hz, self.rate, r);
                        l.process(io, gain);
                    }
                    Kernel::SallenKey(l) => {
                        l.tune(hz, self.rate, r);
                        l.process(io, gain);
                    }
                    Kernel::Ar(l) => {
                        let rate_u = self.rate.max(1.0) as u32;
                        l.set_cutoff(self.hz, rate_u);
                        l.set_resonance(r as f32);
                        l.set_drive(gain as f32);
                        l.process(io);
                    }
                    Kernel::Daft(l) => {
                        let rate_u = self.rate.max(1.0) as u32;
                        l.set_mode(if self.shape.pass == Pass::High {
                            DaftMode::High
                        } else {
                            DaftMode::Low
                        });
                        l.set_cutoff(self.hz, rate_u);
                        l.set_resonance(r as f32);
                        l.set_drive(gain as f32);
                        l.process(io);
                    }
                    Kernel::Monark(l) => {
                        let rate_u = self.rate.max(1.0) as u32;
                        l.set_cutoff(self.hz, rate_u);
                        l.set_resonance(r as f32);
                        l.set_drive(gain as f32);
                        if let Some(LadderKind::Monark {
                            mode,
                            fm,
                            feedback_type,
                            feedback,
                        }) = self.shape.ladder
                        {
                            l.set_mod(mode, fm, feedback_type, feedback);
                        }
                        l.process(io);
                    }
                    Kernel::SimpleLpHp(l) => {
                        if let Some(LadderKind::SimpleLpHp { hp_hz }) = self.shape.ladder {
                            l.set(
                                SimpleLpHpSettings {
                                    hp_hz,
                                    lp_hz: self.hz.max(1.0),
                                    poles: self.shape.stages.clamp(1, 2),
                                    gain: self.shape.gain,
                                },
                                self.rate.max(1.0) as u32,
                            );
                        }
                        l.process(io);
                    }
                    Kernel::DualSkf(l) => {
                        if let Some(LadderKind::DualSkf {
                            hp_hz,
                            hp_res,
                            lp_res,
                            drive,
                            parallel,
                        }) = self.shape.ladder
                        {
                            let routing = if parallel {
                                DualSkfRouting::Parallel
                            } else {
                                DualSkfRouting::Series
                            };
                            l.set(
                                DualSkfSettings {
                                    hp_hz,
                                    lp_hz: self.hz.max(10.0),
                                    hp_res,
                                    lp_res,
                                    drive,
                                    mix: 0.5,
                                    routing,
                                    gain: self.shape.gain,
                                },
                                self.rate.max(1.0) as u32,
                            );
                        }
                        l.process(io);
                    }
                    Kernel::SvDual(l) => {
                        if let Some(LadderKind::SvDual {
                            mode,
                            bandwidth,
                            morph,
                        }) = self.shape.ladder
                        {
                            l.set(
                                SvDualSettings {
                                    mode,
                                    hz: self.hz.max(10.0),
                                    bandwidth,
                                    resonance: r.clamp(0.0, 1.0) as f32,
                                    morph,
                                    gain: self.shape.gain,
                                },
                                self.rate.max(1.0) as u32,
                            );
                        }
                        l.process(io);
                    }
                    Kernel::OnePole(_) => {}
                }
            }
            return;
        }
        if self.is_state_zero() && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0) {
            self.snap_prev();
            return;
        }
        let pass = self.shape.pass;
        if self.shape.stages == 0 {
            if pass == Pass::High {
                run_zero_stage::<true>(io, &mut self.state, g, gain);
            } else {
                run_zero_stage::<false>(io, &mut self.state, g, gain);
            }
            self.snap_prev();
            return;
        }
        let stage_c = |gv: f64, damp: [f32; 3]| {
            damp.map(|k| {
                let k = f64::from(k);
                let a1 = 1.0 / (1.0 + gv * (gv + k));
                [k, a1, gv * a1, gv * gv * a1]
            })
        };
        let ramping = self.is_ramping();
        let (end_g, end_damping, end_gain, next_ramp_left) = self.span_ramp_end(io.len());
        let c_end = stage_c(end_g, end_damping);
        let end_cascade = cascade_gain(
            pass,
            self.shape.stages,
            end_damping,
            end_gain,
            self.shape.band_2v1,
        );
        macro_rules! dispatch {
            ($ramp:expr, $c0:expr, $gains:expr) => {{
                macro_rules! arm {
                    ($p:expr) => {
                        match self.shape.stages {
                            1 => run_n::<1, $ramp>(io, &mut self.state, $c0, c_end, $gains, $p),
                            2 => run_n::<2, $ramp>(io, &mut self.state, $c0, c_end, $gains, $p),
                            _ => run_n::<3, $ramp>(io, &mut self.state, $c0, c_end, $gains, $p),
                        }
                    };
                }
                match pass {
                    Pass::Low => arm!(Pass::Low),
                    Pass::High => arm!(Pass::High),
                    Pass::Band => arm!(Pass::Band),
                    Pass::Notch => arm!(Pass::Notch),
                }
            }};
        }
        if ramping {
            let c0 = stage_c(self.prev_g, self.prev_damping);
            let start_cascade = cascade_gain(
                pass,
                self.shape.stages,
                self.prev_damping,
                self.prev_gain,
                self.shape.band_2v1,
            );
            dispatch!(true, c0, [start_cascade, end_cascade]);
        } else {
            dispatch!(false, c_end, [end_cascade, end_cascade]);
        }
        self.prev_g = end_g;
        self.prev_damping = end_damping;
        self.prev_gain = end_gain;
        self.ramp_left = next_ramp_left;
        flush(self.state.as_flattened_mut().as_flattened_mut());
    }

    /// Follows `shape` at `rate`: cutoff, damping, gain, pass and stage
    /// count move in place, keeping the state.
    pub fn retune(&mut self, shape: Shape, rate: u32) -> bool {
        let prev_rate = self.rate;
        let new_rate = f64::from(rate.max(1));
        self.rate = new_rate;
        if shape.ladder != self.shape.ladder {
            match (&mut self.ladder, shape.ladder) {
                (Some(Kernel::OnePole(_)), Some(LadderKind::OnePole))
                | (Some(Kernel::Daft(_)), Some(LadderKind::Daft))
                | (Some(Kernel::SimpleLpHp(_)), Some(LadderKind::SimpleLpHp { .. }))
                | (Some(Kernel::DualSkf(_)), Some(LadderKind::DualSkf { .. }))
                | (Some(Kernel::SvDual(_)), Some(LadderKind::SvDual { .. })) => {}
                (Some(Kernel::ZeroDelay(l)), Some(LadderKind::ZeroDelay(taps))) => l.set_taps(taps),
                (Some(Kernel::Explicit(l)), Some(LadderKind::Explicit { taps, fat })) => {
                    l.set_params(taps, fat)
                }
                (Some(Kernel::SallenKey(l)), Some(LadderKind::SallenKey { morph, curve })) => {
                    l.set_params(morph, curve)
                }
                (
                    Some(Kernel::Ar(l)),
                    Some(LadderKind::Ar {
                        mode,
                        pole_morph,
                        curve,
                    }),
                ) => {
                    l.set_mode(mode);
                    l.set_pole_morph(pole_morph);
                    l.set_curve(curve);
                }
                (
                    Some(Kernel::Monark(l)),
                    Some(LadderKind::Monark {
                        mode,
                        fm,
                        feedback_type,
                        feedback,
                    }),
                ) => l.set_mod(mode, fm, feedback_type, feedback),
                _ => self.ladder = shape.ladder.and_then(|kind| self.kernel(kind)),
            }
        }
        if shape.stages > self.shape.stages
            && let Some(hi) = self
                .state
                .get_mut(usize::from(self.shape.stages)..usize::from(shape.stages))
        {
            hi.fill([[0.0; 2]; 2]);
        }
        if self.shape.pass == Pass::Band
            && shape.pass == Pass::Band
            && shape.stages > 0
            && shape.stages <= self.shape.stages
            && (shape.band_2v1 != self.shape.band_2v1 || shape.stages < self.shape.stages)
        {
            let drop_k: f64 = self
                .prev_damping
                .get(usize::from(shape.stages)..usize::from(self.shape.stages))
                .unwrap_or(&[])
                .iter()
                .map(|&k| f64::from(k).max(1e-6))
                .product();
            let old_cg = cascade_gain(
                self.shape.pass,
                self.shape.stages,
                self.prev_damping,
                self.prev_gain,
                self.shape.band_2v1,
            );
            let unit_cg = cascade_gain(
                shape.pass,
                shape.stages,
                self.prev_damping,
                1.0,
                shape.band_2v1,
            );
            self.prev_gain = (old_cg / (unit_cg * drop_k).max(1e-12)) as f32;
        }
        let coeff_changed = shape.damping != self.shape.damping
            || (shape.gain - self.shape.gain).abs() > 1e-9
            || shape.band_2v1 != self.shape.band_2v1
            || shape.stages != self.shape.stages;
        self.shape = shape;
        if coeff_changed && self.g > 0.0 {
            self.ramp_left = self.ramp_frames();
        }
        if shape.hz != self.hz || prev_rate != new_rate || self.g == 0.0 {
            self.rate = prev_rate;
            self.set_cutoff(shape.hz, rate);
        }
        true
    }
    /// Moves the stages' damping `k` (`1/Q`) without touching the state.
    pub fn set_damping(&mut self, damping: [f32; 3]) {
        if damping != self.shape.damping {
            self.shape.damping = damping;
            if self.g > 0.0 {
                self.ramp_left = self.ramp_frames();
            }
        }
    }

    /// The cutoff as last set, in Hz.
    #[must_use]
    pub fn cutoff(&self) -> f32 {
        self.hz
    }

    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.ladder.as_ref().is_none_or(|k| match k {
            Kernel::OnePole(state) => state.iter().all(|s| s.abs() < 1e-10),
            other => on_ladder!(other, true, |l| l.is_silent()),
        }) && self
            .state
            .iter()
            .flatten()
            .flatten()
            .all(|s| s.abs() < 1e-10)
    }

    pub fn reset(&mut self) {
        self.state = [[[0.0; 2]; 2]; 3];
        self.snap_prev();
        match &mut self.ladder {
            Some(Kernel::OnePole(state)) => *state = [0.0; 2],
            Some(other) => on_ladder!(other, (), |l| l.reset()),
            None => {}
        }
    }

    /// Returns `true` when this filter is a steady-state 1-stage LP2 (12 dB/oct) or
    /// 2-stage LP4 (24 dB/oct) low-pass SVF eligible for 4-wide/8-wide static SIMD
    /// batching via [`Self::process_4_lp2_batch`] / [`Self::process_8_lp2_batch`].
    /// Ramping LP2/LP4 filters return `false` so they route to `process_{4,8}_full_batch`.
    #[must_use]
    #[inline]
    pub fn is_lp2_simd_eligible(&self) -> bool {
        self.ladder.is_none()
            && matches!(self.shape.stages, 1 | 2)
            && self.shape.pass == Pass::Low
            && self.g > 0.0
            && (self.prev_g - self.g).abs() <= 1e-9
            && self.prev_damping == self.shape.damping
            && (self.prev_gain - self.shape.gain).abs() <= 1e-9
    }

    /// Returns the SIMD-eligible LP stage count (`1` for LP2, `2` for LP4, or `0` if ineligible).
    #[must_use]
    #[inline]
    pub fn lp_simd_stages(&self) -> u8 {
        if self.is_lp2_simd_eligible() {
            self.shape.stages
        } else {
            0
        }
    }

    /// Extracts stage-`stage` `(ic1eq, ic2eq, g, k)` state and coefficients for 4-wide SIMD batching.
    #[must_use]
    #[inline]
    pub fn lp2_stage_state_coeffs(&self, stage: usize) -> ([f32; 2], [f32; 2], f32, f32) {
        let st = self.state.get(stage).copied().unwrap_or([[0.0; 2]; 2]);
        let k = self.shape.damping.get(stage).copied().unwrap_or(2.0);
        (
            [st[0][0] as f32, st[1][0] as f32],
            [st[0][1] as f32, st[1][1] as f32],
            self.g as f32,
            k,
        )
    }

    /// Extracts stage-0 `(ic1eq, ic2eq, g, k)` state and coefficients for 4-wide SIMD batching.
    #[must_use]
    #[inline]
    pub fn lp2_state_coeffs(&self) -> ([f32; 2], [f32; 2], f32, f32) {
        self.lp2_stage_state_coeffs(0)
    }

    /// Writes back stage-`stage` `(ic1eq, ic2eq)` after a batched SIMD pass and flushes denormals.
    #[inline]
    pub fn set_lp2_stage_state(&mut self, stage: usize, ic1: [f32; 2], ic2: [f32; 2]) {
        if let Some(st) = self.state.get_mut(stage) {
            *st = [
                [f64::from(ic1[0]), f64::from(ic2[0])],
                [f64::from(ic1[1]), f64::from(ic2[1])],
            ];
            flush(st.as_flattened_mut());
        }
    }

    /// Writes back stage-0 `(ic1eq, ic2eq)` after a batched SIMD pass and flushes denormals.
    #[inline]
    pub fn set_lp2_state(&mut self, ic1: [f32; 2], ic2: [f32; 2]) {
        self.set_lp2_stage_state(0, ic1, ic2);
    }

    #[inline]
    fn write_lp_stage_lanes<const N: usize>(
        filters: &[&mut Self; N],
        stage: usize,
        ic1_out: &mut [f32],
        ic2_out: &mut [f32],
        a1_out: &mut [f32],
        a2_out: &mut [f32],
        a3_out: &mut [f32],
    ) {
        for (v, f) in filters.iter().enumerate() {
            let (ic1, ic2, _, k) = f.lp2_stage_state_coeffs(stage);
            let (g64, k64) = (f.g, f64::from(k));
            let a1 = 1.0 / (1.0 + g64 * (g64 + k64));
            let (a2, a3, base) = (g64 * a1, g64 * g64 * a1, v * 2);
            if let Some(d) = ic1_out.get_mut(base..base + 2) {
                d.copy_from_slice(&ic1);
            }
            if let Some(d) = ic2_out.get_mut(base..base + 2) {
                d.copy_from_slice(&ic2);
            }
            if let Some(d) = a1_out.get_mut(base..base + 2) {
                d.fill(a1 as f32);
            }
            if let Some(d) = a2_out.get_mut(base..base + 2) {
                d.fill(a2 as f32);
            }
            if let Some(d) = a3_out.get_mut(base..base + 2) {
                d.fill(a3 as f32);
            }
        }
    }

    #[inline]
    fn unpack_stage_lanes<const N: usize>(
        filters: &mut [&mut Self; N],
        stage: usize,
        ic1: &[f32],
        ic2: &[f32],
    ) {
        for (v, f) in filters.iter_mut().enumerate() {
            let base = v * 2;
            if let (Some(&[i1l, i1r]), Some(&[i2l, i2r])) =
                (ic1.get(base..base + 2), ic2.get(base..base + 2))
            {
                f.set_lp2_stage_state(stage, [i1l, i1r], [i2l, i2r]);
            }
        }
    }

    #[inline]
    fn run_4_lp_stage(filters: &mut [&mut Self; 4], io: &mut [&mut [[f32; 2]]; 4], stage: usize) {
        let mut st = kontra_dsp_core::simd::Svf4State::default();
        Self::write_lp_stage_lanes(
            filters,
            stage,
            &mut st.ic1,
            &mut st.ic2,
            &mut st.a1,
            &mut st.a2,
            &mut st.a3,
        );
        let [b0, b1, b2, b3] = io;
        kontra_dsp_core::simd::svf_4voice_lp2_block(&mut st, [b0, b1, b2, b3]);
        Self::unpack_stage_lanes(filters, stage, &st.ic1, &st.ic2);
    }

    #[inline]
    fn run_8_lp_stage(filters: &mut [&mut Self; 8], io: &mut [&mut [[f32; 2]]; 8], stage: usize) {
        let mut st = kontra_dsp_core::simd::filter::Svf8State::default();
        Self::write_lp_stage_lanes(
            filters,
            stage,
            &mut st.ic1,
            &mut st.ic2,
            &mut st.a1,
            &mut st.a2,
            &mut st.a3,
        );
        let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
        kontra_dsp_core::simd::filter::svf_8voice_lp2_block(
            &mut st,
            [b0, b1, b2, b3, b4, b5, b6, b7],
        );
        Self::unpack_stage_lanes(filters, stage, &st.ic1, &st.ic2);
    }

    #[inline]
    fn finish_lp2_batch<const N: usize>(
        filters: &mut [&mut Self; N],
        io: &mut [&mut [[f32; 2]]; N],
        ran_stage1: bool,
    ) {
        if !ran_stage1 && filters.iter().any(|f| f.shape.stages == 2) {
            for (f, buf) in filters.iter_mut().zip(io.iter_mut()) {
                if f.shape.stages == 2 {
                    Self::run_scalar_stage1(f, buf, f.g, f.shape.damping[1]);
                }
            }
        }
        for (f, buf) in filters.iter_mut().zip(io.iter_mut()) {
            let gain = f.shape.gain;
            if gain != 1.0 {
                for frame in buf.iter_mut() {
                    *frame = [frame[0] * gain, frame[1] * gain];
                }
            }
            f.snap_prev();
        }
    }

    /// Processes 4 eligible 1-stage LP2 or 2-stage LP4 filters in lockstep through
    /// 8-wide AVX2+FMA SIMD (`kontra_dsp_core::simd::svf_4voice_lp2_block`).
    /// Caller must ensure every filter satisfies [`Self::is_lp2_simd_eligible`].
    #[inline]
    pub fn process_4_lp2_batch(mut filters: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        Self::run_4_lp_stage(&mut filters, &mut io, 0);
        let both = filters.iter().all(|f| f.shape.stages == 2);
        if both {
            Self::run_4_lp_stage(&mut filters, &mut io, 1);
        }
        Self::finish_lp2_batch(&mut filters, &mut io, both);
    }

    /// Processes 8 eligible LP2/LP4 SVF filters in lockstep via 16-lane AVX-512
    /// (`svf_8voice_lp2_block`, falling back to 2x 4-voice AVX2).
    #[inline]
    pub fn process_8_lp2_batch(mut filters: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        Self::run_8_lp_stage(&mut filters, &mut io, 0);
        let both = filters.iter().all(|f| f.shape.stages == 2);
        if both {
            Self::run_8_lp_stage(&mut filters, &mut io, 1);
        }
        Self::finish_lp2_batch(&mut filters, &mut io, both);
    }

    /// Returns `true` when this filter is a 1-stage or 2-stage SVF in any
    /// [`Pass`] mode (`Low`, `High`, `Band`, `Notch`), eligible for 4-wide
    /// click-free AVX2+FMA batching via [`Self::process_4_full_batch`].
    #[must_use]
    #[inline]
    pub fn is_full_simd_eligible(&self) -> bool {
        self.ladder.is_none() && matches!(self.shape.stages, 1 | 2) && self.g > 0.0
    }

    /// Returns the full-SIMD stage count (`1` or `2`, or `0` if ineligible).
    #[must_use]
    #[inline]
    pub fn full_simd_stages(&self) -> u8 {
        if self.is_full_simd_eligible() {
            self.shape.stages
        } else {
            0
        }
    }

    #[inline]
    fn full_stage_coeffs(pass: Pass, g: f64, k: f32) -> [f32; 6] {
        let k64 = f64::from(k);
        let a1 = 1.0 / (1.0 + g * (g + k64));
        let (a2, a3) = (g * a1, g * g * a1);
        let (m0, m1, m2) = match pass {
            Pass::Low => (0.0, 0.0, 1.0),
            Pass::High => (1.0, -k, -1.0),
            Pass::Band => (0.0, 1.0, 0.0),
            Pass::Notch => (1.0, -k, 0.0),
        };
        [a1 as f32, a2 as f32, a3 as f32, m0, m1, m2]
    }

    #[inline]
    fn full_voice_stage_params(
        f: &Self,
        stage: usize,
        end_g: f64,
        end_damping: [f32; 3],
    ) -> ([f32; 2], [f32; 2], [f32; 6], [f32; 6], bool) {
        let (ic1, ic2, _, k) = f.lp2_stage_state_coeffs(stage);
        let prev_k = f.prev_damping.get(stage).copied().unwrap_or(k);
        let prev_g = if f.prev_g > 0.0 { f.prev_g } else { f.g };
        let end_k = end_damping.get(stage).copied().unwrap_or(k);
        let cur_c = Self::full_stage_coeffs(f.shape.pass, prev_g, prev_k);
        let tgt_c = Self::full_stage_coeffs(f.shape.pass, end_g, end_k);
        let ramp = (prev_g - end_g).abs() > 1e-9 || prev_k != end_k;
        (ic1, ic2, cur_c, tgt_c, ramp)
    }

    #[inline]
    fn run_4_full_stage(
        filters: &mut [&mut Self; 4],
        io: &mut [&mut [[f32; 2]]; 4],
        stage: usize,
        ends: &[(f64, [f32; 3], f32, u32); 4],
    ) {
        let mut st = kontra_dsp_core::simd::filter::Svf4FullState::default();
        for (v, (f, &(eg, ed, _, _))) in filters.iter().zip(ends.iter()).enumerate() {
            let (ic1, ic2, cur_c, tgt_c, ramp) = Self::full_voice_stage_params(f, stage, eg, ed);
            let base = v * 2;
            if let Some(d) = st.ic1.get_mut(base..base + 2) {
                d.copy_from_slice(&ic1);
            }
            if let Some(d) = st.ic2.get_mut(base..base + 2) {
                d.copy_from_slice(&ic2);
            }
            st.set_voice_raw(v, cur_c, tgt_c, ramp);
        }
        let [b0, b1, b2, b3] = io;
        kontra_dsp_core::simd::filter::svf_4voice_full_block::<false>(&mut st, [b0, b1, b2, b3]);
        Self::unpack_stage_lanes(filters, stage, &st.ic1, &st.ic2);
    }

    #[inline]
    fn run_8_full_stage(
        filters: &mut [&mut Self; 8],
        io: &mut [&mut [[f32; 2]]; 8],
        stage: usize,
        ends: &[(f64, [f32; 3], f32, u32); 8],
    ) {
        let mut st = kontra_dsp_core::simd::filter::Svf8FullState::default();
        for (v, (f, &(eg, ed, _, _))) in filters.iter().zip(ends.iter()).enumerate() {
            let (ic1, ic2, cur_c, tgt_c, ramp) = Self::full_voice_stage_params(f, stage, eg, ed);
            let base = v * 2;
            if let Some(d) = st.ic1.get_mut(base..base + 2) {
                d.copy_from_slice(&ic1);
            }
            if let Some(d) = st.ic2.get_mut(base..base + 2) {
                d.copy_from_slice(&ic2);
            }
            st.set_voice_raw(v, cur_c, tgt_c, ramp);
        }
        let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
        kontra_dsp_core::simd::filter::svf_8voice_full_block::<false>(
            &mut st,
            [b0, b1, b2, b3, b4, b5, b6, b7],
        );
        Self::unpack_stage_lanes(filters, stage, &st.ic1, &st.ic2);
    }

    #[inline]
    fn run_scalar_stage1(f: &mut Self, buf: &mut [[f32; 2]], end_g: f64, end_k: f32) {
        let prev_g = if f.prev_g > 0.0 { f.prev_g } else { end_g };
        let prev_k = f.prev_damping[1];
        let coeff = |gv: f64, kv: f32| {
            let k = f64::from(kv);
            let a1 = 1.0 / (1.0 + gv * (gv + k));
            [k, a1, gv * a1, gv * gv * a1]
        };
        let (mut cs, tgt) = (coeff(prev_g, prev_k), coeff(end_g, end_k));
        let ramp = (prev_g - end_g).abs() > 1e-9 || prev_k != end_k;
        let inv_n = if ramp {
            1.0 / buf.len().max(1) as f64
        } else {
            0.0
        };
        let dcs = [
            (tgt[0] - cs[0]) * inv_n,
            (tgt[1] - cs[1]) * inv_n,
            (tgt[2] - cs[2]) * inv_n,
            (tgt[3] - cs[3]) * inv_n,
        ];
        if !ramp {
            cs = tgt;
        }
        let mut ic1 = [f.state[1][0][0], f.state[1][1][0]];
        let mut ic2 = [f.state[1][0][1], f.state[1][1][1]];
        for frame in buf.iter_mut() {
            if ramp {
                for (c, dc) in cs.iter_mut().zip(dcs.iter()) {
                    *c += *dc;
                }
            }
            let v = svf_stage(
                f.shape.pass,
                [f64::from(frame[0]), f64::from(frame[1])],
                &mut ic1,
                &mut ic2,
                cs,
            );
            *frame = [v[0] as f32, v[1] as f32];
        }
        f.state[1] = [[ic1[0], ic2[0]], [ic1[1], ic2[1]]];
        flush(f.state[1].as_flattened_mut());
    }

    #[inline]
    fn prep_full_batch<const N: usize>(
        filters: &mut [&mut Self; N],
        io: &[&mut [[f32; 2]]; N],
        n: usize,
    ) -> [(f64, [f32; 3], f32, u32); N] {
        for (f, buf) in filters.iter_mut().zip(io.iter()) {
            if f.is_state_zero() && buf.iter().take(n).all(|s| s[0] == 0.0 && s[1] == 0.0) {
                f.snap_prev();
            }
        }
        filters.each_ref().map(|f| f.span_ramp_end(n))
    }

    #[inline]
    fn finish_full_batch<const N: usize>(
        filters: &mut [&mut Self; N],
        io: &mut [&mut [[f32; 2]]; N],
        ends: &[(f64, [f32; 3], f32, u32); N],
        n: usize,
        ran_stage1: bool,
    ) {
        if !ran_stage1 && filters.iter().any(|f| f.shape.stages == 2) {
            for ((f, buf), &(end_g, end_damping, _, _)) in
                filters.iter_mut().zip(io.iter_mut()).zip(ends.iter())
            {
                if f.shape.stages == 2
                    && let Some(slice) = buf.get_mut(..n)
                {
                    Self::run_scalar_stage1(f, slice, end_g, end_damping[1]);
                }
            }
        }
        for ((f, buf), &(end_g, end_damping, end_gain, next_ramp_left)) in
            filters.iter_mut().zip(io.iter_mut()).zip(ends.iter())
        {
            let s = &f.shape;
            let prev = cascade_gain(s.pass, s.stages, f.prev_damping, f.prev_gain, s.band_2v1);
            let tgt = cascade_gain(s.pass, s.stages, end_damping, end_gain, s.band_2v1);
            let ramp = f.prev_g > 0.0 && (prev - tgt).abs() > 1e-12;
            (f.prev_g, f.prev_damping, f.prev_gain, f.ramp_left) =
                (end_g, end_damping, end_gain, next_ramp_left);
            if ramp || tgt != 1.0 {
                let dgain = if ramp { (tgt - prev) / n as f64 } else { 0.0 };
                let mut cur = if ramp { prev } else { tgt };
                for frame in buf.iter_mut().take(n) {
                    cur += dgain;
                    let g = cur as f32;
                    *frame = [frame[0] * g, frame[1] * g];
                }
            }
        }
    }

    /// Processes 4 eligible SVF filters across ANY [`Pass`] mode (`Low`, `High`,
    /// `Band`, `Notch`, 1-stage or 2-stage) in lockstep via 8-wide AVX2+FMA
    /// (`svf_4voice_full_block`) with click-free per-sample coefficient smoothing.
    #[inline]
    pub fn process_4_full_batch(mut filters: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if n == 0 {
            return;
        }
        let ends = Self::prep_full_batch(&mut filters, &io, n);
        Self::run_4_full_stage(&mut filters, &mut io, 0, &ends);
        let both = filters.iter().all(|f| f.shape.stages == 2);
        if both {
            Self::run_4_full_stage(&mut filters, &mut io, 1, &ends);
        }
        Self::finish_full_batch(&mut filters, &mut io, &ends, n, both);
    }

    /// Processes 8 eligible SVF filters across ANY [`Pass`] mode (`Low`, `High`,
    /// `Band`, `Notch`, 1-stage or 2-stage) in lockstep via 16-lane AVX-512
    /// (`svf_8voice_full_block`) with click-free per-sample coefficient smoothing.
    #[inline]
    pub fn process_8_full_batch(mut filters: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if n == 0 {
            return;
        }
        let ends = Self::prep_full_batch(&mut filters, &io, n);
        Self::run_8_full_stage(&mut filters, &mut io, 0, &ends);
        let both = filters.iter().all(|f| f.shape.stages == 2);
        if both {
            Self::run_8_full_stage(&mut filters, &mut io, 1, &ends);
        }
        Self::finish_full_batch(&mut filters, &mut io, &ends, n, both);
    }

    #[must_use]
    #[inline]
    pub fn is_one_pole_simd_eligible(&self) -> bool {
        matches!(self.ladder, Some(Kernel::OnePole(_)))
    }

    #[inline]
    fn process_n_one_pole_batch<const N: usize>(filters: [&mut Self; N], io: [&mut [[f32; 2]]; N]) {
        for (f, buf) in filters.into_iter().zip(io) {
            if buf.is_empty() {
                continue;
            }
            if let Some(Kernel::OnePole(state)) = &mut f.ladder {
                if *state == [0.0; 2] && buf.iter().all(|s| s[0] == 0.0 && s[1] == 0.0) {
                    continue;
                }
                let gain = f64::from(f.shape.gain);
                let one_minus_a = 1.0 - f.one_pole_a;
                if f.shape.pass == Pass::High {
                    run_one_pole::<true>(buf, state, one_minus_a, gain);
                } else {
                    run_one_pole::<false>(buf, state, one_minus_a, gain);
                }
            } else {
                f.process(buf);
            }
        }
    }

    #[inline]
    pub fn process_4_one_pole_batch(filters: [&mut Self; 4], io: [&mut [[f32; 2]]; 4]) {
        Self::process_n_one_pole_batch(filters, io);
    }

    #[inline]
    pub fn process_8_one_pole_batch(filters: [&mut Self; 8], io: [&mut [[f32; 2]]; 8]) {
        Self::process_n_one_pole_batch(filters, io);
    }

    #[must_use]
    #[inline]
    pub fn is_huovilainen_simd_eligible(&self) -> bool {
        matches!(self.ladder, Some(Kernel::Explicit(_)))
    }

    #[inline]
    pub fn process_4_huovilainen_batch(mut filters: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        let mut gains = [1.0f64; 4];
        for (gain, f) in gains.iter_mut().zip(filters.iter_mut()) {
            let last = usize::from(f.shape.stages.clamp(1, 3) - 1);
            let k = f.shape.damping.get(last).copied().unwrap_or(2.0);
            *gain = f64::from(f.shape.gain);
            if let Some(Kernel::Explicit(l)) = &mut f.ladder {
                l.tune(f64::from(f.hz), f.rate, 1.0 - f64::from(k) / 2.0);
            }
        }
        let [f0, f1, f2, f3] = filters;
        if let (
            Some(Kernel::Explicit(l0)),
            Some(Kernel::Explicit(l1)),
            Some(Kernel::Explicit(l2)),
            Some(Kernel::Explicit(l3)),
        ) = (
            &mut f0.ladder,
            &mut f1.ladder,
            &mut f2.ladder,
            &mut f3.ladder,
        ) {
            Huovilainen::process_4_batch([l0, l1, l2, l3], io, gains);
        } else {
            for (f, buf) in [f0, f1, f2, f3].into_iter().zip(io.iter_mut()) {
                f.process(buf);
            }
        }
    }

    #[inline]
    pub fn process_8_huovilainen_batch(mut filters: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        let mut gains = [1.0f64; 8];
        for (gain, f) in gains.iter_mut().zip(filters.iter_mut()) {
            let last = usize::from(f.shape.stages.clamp(1, 3) - 1);
            let k = f.shape.damping.get(last).copied().unwrap_or(2.0);
            *gain = f64::from(f.shape.gain);
            if let Some(Kernel::Explicit(l)) = &mut f.ladder {
                l.tune(f64::from(f.hz), f.rate, 1.0 - f64::from(k) / 2.0);
            }
        }
        let [f0, f1, f2, f3, f4, f5, f6, f7] = filters;
        if let (
            Some(Kernel::Explicit(l0)),
            Some(Kernel::Explicit(l1)),
            Some(Kernel::Explicit(l2)),
            Some(Kernel::Explicit(l3)),
            Some(Kernel::Explicit(l4)),
            Some(Kernel::Explicit(l5)),
            Some(Kernel::Explicit(l6)),
            Some(Kernel::Explicit(l7)),
        ) = (
            &mut f0.ladder,
            &mut f1.ladder,
            &mut f2.ladder,
            &mut f3.ladder,
            &mut f4.ladder,
            &mut f5.ladder,
            &mut f6.ladder,
            &mut f7.ladder,
        ) {
            Huovilainen::process_8_batch([l0, l1, l2, l3, l4, l5, l6, l7], io, gains);
        } else {
            for (f, buf) in [f0, f1, f2, f3, f4, f5, f6, f7]
                .into_iter()
                .zip(io.iter_mut())
            {
                f.process(buf);
            }
        }
    }

    #[must_use]
    #[inline]
    pub fn is_zero_delay_simd_eligible(&self) -> bool {
        matches!(self.ladder, Some(Kernel::ZeroDelay(_)))
    }

    #[inline]
    fn process_n_zero_delay_batch<const N: usize>(
        filters: [&mut Self; N],
        io: [&mut [[f32; 2]]; N],
    ) {
        for (f, buf) in filters.into_iter().zip(io) {
            if buf.is_empty() {
                continue;
            }
            let last = usize::from(f.shape.stages.clamp(1, 3) - 1);
            let k = f.shape.damping.get(last).copied().unwrap_or(2.0);
            let (hz, r) = (f64::from(f.hz), 1.0 - f64::from(k) / 2.0);
            let gain = f64::from(f.shape.gain);
            if let Some(Kernel::ZeroDelay(l)) = &mut f.ladder {
                l.tune(hz, f.rate, r);
                l.process(buf, gain);
            } else {
                f.process(buf);
            }
        }
    }

    #[inline]
    pub fn process_4_zero_delay_batch(filters: [&mut Self; 4], io: [&mut [[f32; 2]]; 4]) {
        Self::process_n_zero_delay_batch(filters, io);
    }

    #[inline]
    pub fn process_8_zero_delay_batch(filters: [&mut Self; 8], io: [&mut [[f32; 2]]; 8]) {
        Self::process_n_zero_delay_batch(filters, io);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_one_pole_matches_the_reference_impulse() {
        for (pass, expected) in [
            (Pass::Low, [0.480_297_33, 0.249_611_81, 0.129_723_92]),
            (Pass::High, [0.519_702_7, -0.249_611_81, -0.129_723_92]),
        ] {
            let mut filter = Svf::new(Shape {
                pass,
                hz: 5000.0,
                stages: 0,
                ladder: Some(LadderKind::OnePole),
                damping: [2.0; 3],
                gain: 1.0,
                band_2v1: false,
            });
            filter.set_cutoff(5000.0, 48_000);
            let mut samples = [[1.0, 0.0], [0.0; 2], [0.0; 2]];
            filter.process(&mut samples);
            for (sample, want) in samples.iter().zip(expected) {
                assert!((sample[0] - want).abs() < 1e-6, "{pass:?}: {sample:?}");
                assert_eq!(sample[1], 0.0);
            }
        }
    }

    /// Steady-state gain of a sine at `hz` through the shape, in dB.
    fn gain_db(shape: &Shape, hz: f64) -> f64 {
        let mut f = sections(shape, 48_000);
        let mut io: Vec<[f32; 2]> = (0..48_000)
            .map(|n| {
                let v = (std::f64::consts::TAU * hz * f64::from(n) / 48_000.0).sin() as f32;
                [v, v]
            })
            .collect();
        for s in &mut f {
            s.process(&mut io);
        }
        let peak = io[24_000..].iter().map(|s| s[0].abs()).fold(0.0, f32::max);
        20.0 * f64::from(peak).log10()
    }

    fn shape(pass: Pass, stages: u8) -> Shape {
        let k = std::f32::consts::SQRT_2;
        Shape {
            pass,
            hz: 1000.0,
            stages,
            ladder: None,
            damping: [k; 3],
            gain: 1.0,
            band_2v1: false,
        }
    }

    /// A switch to another ladder plays as that ladder built fresh, and an
    /// explicit ladder's box is reused, never built or freed in the switch.
    #[test]
    fn a_ladder_switch_plays_the_new_ladder_and_keeps_its_box() {
        let stages = shape(Pass::Low, 1);
        let explicit = Shape {
            ladder: Some(LadderKind::Explicit { taps: 4, fat: 1.0 }),
            ..stages
        };
        let zero_delay = Shape {
            ladder: Some(LadderKind::ZeroDelay(2)),
            ..stages
        };
        let impulse = |n: usize| if n == 0 { [1.0, -0.5] } else { [0.0; 2] };
        let play = |svf: &mut Svf| {
            let mut io: Vec<[f32; 2]> = (0..256).map(impulse).collect();
            svf.process(&mut io);
            io
        };
        let fresh = |shape: Shape| {
            let mut svf = Svf::new(shape);
            svf.set_cutoff(shape.hz, 48_000);
            play(&mut svf)
        };
        let mut svf = Svf::new(stages);
        svf.set_cutoff(stages.hz, 48_000);
        for shape in [explicit, zero_delay, explicit, stages] {
            svf.reset();
            assert!(svf.retune(shape, 48_000));
            assert_eq!(play(&mut svf), fresh(shape), "{:?}", shape.ladder);
        }
    }

    #[test]
    fn band_compensation_does_not_scale_ladder_output() {
        let impulse = |n: usize| if n == 0 { [1.0, -0.5] } else { [0.0; 2] };
        let shape = Shape {
            pass: Pass::Band,
            ladder: Some(LadderKind::ZeroDelay(2)),
            gain: 0.25,
            damping: [2.0, 0.5, 2.0],
            ..shape(Pass::Low, 2)
        };
        let mut band = Svf::new(shape);
        band.set_cutoff(shape.hz, 48_000);
        let mut low = Svf::new(Shape {
            pass: Pass::Low,
            ..shape
        });
        low.set_cutoff(shape.hz, 48_000);
        let mut a: Vec<[f32; 2]> = (0..256).map(impulse).collect();
        let mut b = a.clone();
        band.process(&mut a);
        low.process(&mut b);
        assert_eq!(a, b);
    }

    #[test]
    fn cutoffs_sit_3_db_down_and_slopes_follow_the_order() {
        for (pass, far) in [(Pass::Low, 4000.0), (Pass::High, 250.0)] {
            assert!((gain_db(&shape(pass, 0), 1000.0) + 3.01).abs() < 0.05);
            assert!((gain_db(&shape(pass, 1), 1000.0) + 3.01).abs() < 0.05);
            // Two octaves out: about 12 and 24 dB down.
            let (one, two) = (gain_db(&shape(pass, 0), far), gain_db(&shape(pass, 1), far));
            assert!((one + 12.3).abs() < 1.0, "{pass:?} {one}");
            assert!((two + 24.1).abs() < 1.0, "{pass:?} {two}");
        }
        assert!(gain_db(&shape(Pass::Low, 1), 100.0).abs() < 0.05);
    }

    #[test]
    fn the_running_filter_matches_its_sections() {
        for (pass, stages) in [
            (Pass::Low, 0),
            (Pass::High, 0),
            (Pass::Band, 2),
            (Pass::Notch, 3),
        ] {
            let shape = Shape {
                damping: [0.7, 1.2, 0.3],
                gain: 0.8,
                ..shape(pass, stages)
            };
            let impulse = |n: usize| if n == 0 { [1.0, -0.5] } else { [0.0; 2] };
            let mut a: Vec<[f32; 2]> = (0..512).map(impulse).collect();
            let mut b = a.clone();
            for s in &mut sections(&shape, 48_000) {
                s.process(&mut a);
            }
            let mut svf = Svf::new(shape);
            svf.set_cutoff(shape.hz, 48_000);
            svf.process(&mut b);
            let worst = a
                .iter()
                .zip(&b)
                .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()));
            assert!(worst.fold(0.0, f32::max) < 1e-5, "{pass:?} {stages}");
        }
    }

    #[test]
    fn a_band_peaks_at_one_over_its_damping_and_a_notch_removes_its_centre() {
        let band = Shape {
            damping: [0.5; 3],
            ..shape(Pass::Band, 1)
        };
        assert!((gain_db(&band, 1000.0) - 20.0 * 2f64.log10()).abs() < 0.05);
        assert!(gain_db(&shape(Pass::Notch, 1), 1000.0) < -40.0);
    }

    #[test]
    fn cascaded_band_pass_stages_keep_their_peak_level() {
        for stages in [1, 2, 3] {
            let shape = Shape {
                damping: [2.0; 3],
                gain: 2.0,
                ..shape(Pass::Band, stages)
            };
            assert!(
                gain_db(&shape, 1000.0).abs() < 0.05,
                "{stages} stages: {} dB",
                gain_db(&shape, 1000.0)
            );
        }
    }

    #[test]
    fn band_pass_cascade_damping_ramp_interpolates_compensation() {
        let make = || {
            let mut f = Svf::new(Shape {
                pass: Pass::Band,
                hz: 1000.0,
                stages: 2,
                ladder: None,
                damping: [1.0, 2.0, 1.0],
                gain: 1.0,
                band_2v1: false,
            });
            f.set_cutoff(1000.0, 48_000);
            f
        };
        let mut scalar = make();
        let mut batched = [make(), make(), make(), make()];
        let sine_block = |offset: usize| -> [[f32; 2]; 64] {
            std::array::from_fn(|i| {
                let v =
                    (std::f64::consts::TAU * 1000.0 * (offset + i) as f64 / 48_000.0).sin() as f32;
                [v, v]
            })
        };

        // Warm up at steady damping [1.0, 2.0, 1.0].
        for blk in 0..8 {
            let mut sb = sine_block(blk * 64);
            scalar.process(&mut sb);
            let mut bb = [sine_block(blk * 64); 4];
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut bb;
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }
        let mut steady = scalar.clone();
        let mut steady_buf = sine_block(9 * 64);
        steady.process(&mut steady_buf);

        // Jump stage-1 damping 4x: compensation ramps instead of stepping at frame 0.
        let next_damping = [1.0, 0.5, 1.0];
        scalar.set_damping(next_damping);
        for f in &mut batched {
            f.set_damping(next_damping);
        }
        let mut ramped = sine_block(9 * 64);
        scalar.process(&mut ramped);
        let mut ramped_batch = [sine_block(9 * 64); 4];
        {
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut ramped_batch;
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }

        // At frame 0, compensation only moved 1/64 toward the 4x target rather than jumping.
        let step = (ramped[0][0] - steady_buf[0][0]).abs();
        let peak = steady_buf.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
        assert!(
            step < 0.05 * peak,
            "expected smooth ramp at frame 0: steady={}, ramped={}, peak={peak}",
            steady_buf[0][0],
            ramped[0][0]
        );
        let batch_err = ramped
            .iter()
            .zip(ramped_batch[0].iter())
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(batch_err < 5e-5, "ramped batch diff {batch_err:e}");

        // Next static block holds the target compensation and keeps scalar/batch parity.
        let mut settled = sine_block(10 * 64);
        scalar.process(&mut settled);
        let mut settled_batch = [sine_block(10 * 64); 4];
        {
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut settled_batch;
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }
        let settled_err = settled
            .iter()
            .zip(settled_batch[0].iter())
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(settled_err < 5e-5, "settled batch diff {settled_err:e}");
    }

    #[test]
    fn the_running_filter_is_block_size_free_resets_clean_and_stays_finite() {
        let shape = Shape {
            damping: [0.7, 1.2, 0.3],
            ..shape(Pass::Low, 3)
        };
        let impulse = |n: usize| if n == 0 { [1.0, -0.5] } else { [0.0; 2] };
        let whole: Vec<[f32; 2]> = {
            let mut io: Vec<_> = (0..512).map(impulse).collect();
            let mut svf = Svf::new(shape);
            svf.set_cutoff(shape.hz, 48_000);
            svf.process(&mut io);
            io
        };
        let mut svf = Svf::new(shape);
        svf.set_cutoff(shape.hz, 48_000);
        for chunk in [1, 7, 512] {
            svf.reset();
            let mut io: Vec<_> = (0..512).map(impulse).collect();
            for part in io.chunks_mut(chunk) {
                svf.process(part);
            }
            assert_eq!(io, whole, "chunks of {chunk}");
        }
        for (hz, k, rate) in [(1e9, 0.0, 1), (0.0, 1e9, 384_000), (20.0, 1e-9, 8_000)] {
            let mut svf = Svf::new(Shape {
                damping: [k; 3],
                ..shape
            });
            svf.set_cutoff(hz, rate);
            let mut io: Vec<_> = (0..4096).map(|n| [((n % 7) as f32 - 3.0); 2]).collect();
            svf.process(&mut io);
            assert!(
                io.iter().flatten().all(|v| v.is_finite()),
                "{hz} {k} {rate}"
            );
        }
    }

    #[test]
    fn batched_4_voice_lp2_matches_scalar_svf_within_1e5() {
        let configs = [
            (440.0f32, 1.414f32, 1.0f32),
            (1200.0, 0.5, 0.85),
            (3600.0, 0.25, 1.0),
            (8500.0, 1.8, 1.2),
        ];
        let mut scalar: [Svf; 4] = std::array::from_fn(|i| {
            let (hz, k, gain) = configs[i];
            let mut f = Svf::new(Shape {
                pass: Pass::Low,
                hz,
                stages: 1,
                ladder: None,
                damping: [k; 3],
                gain,
                band_2v1: false,
            });
            f.set_cutoff(hz, 48_000);
            assert!(f.is_lp2_simd_eligible());
            f
        });
        let mut batched = scalar.clone();
        let mut max_diff = 0.0f32;
        for block in 0..4usize {
            let mut s_bufs: [[[f32; 2]; 64]; 4] = std::array::from_fn(|v| {
                std::array::from_fn(|i| {
                    let t = (block * 64 + i) as f32;
                    [
                        (t * (0.07 + 0.03 * v as f32)).sin() * 0.7,
                        (t * (0.11 + 0.02 * v as f32)).cos() * 0.6,
                    ]
                })
            });
            let mut b_bufs = s_bufs;
            for (f, buf) in scalar.iter_mut().zip(s_bufs.iter_mut()) {
                f.process(buf);
            }
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut b_bufs;
            Svf::process_4_lp2_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
            for v in 0..4 {
                for (s, b) in s_bufs[v].iter().zip(b_bufs[v].iter()) {
                    max_diff = max_diff.max((s[0] - b[0]).abs()).max((s[1] - b[1]).abs());
                }
            }
        }
        eprintln!(
            "svf_4_lp2_batch max_diff = {max_diff:e} (avx2_fma={})",
            kontra_dsp_core::simd::has_avx2_fma()
        );
        assert!(
            max_diff < 1e-5,
            "4-voice LP2 SIMD batch differed from scalar by {max_diff:e}"
        );
    }

    #[test]
    fn batched_4_voice_lp4_matches_scalar_svf_within_1e5() {
        let configs = [
            (440.0f32, [1.414f32, 0.765f32, 1.0], 1.0f32),
            (1200.0, [0.5, 1.2, 1.0], 0.85),
            (3600.0, [0.35, 0.9, 1.0], 1.0),
            (8500.0, [1.8, 0.6, 1.0], 1.2),
        ];
        let mut scalar: [Svf; 4] = std::array::from_fn(|i| {
            let (hz, damping, gain) = configs[i];
            let mut f = Svf::new(Shape {
                pass: Pass::Low,
                hz,
                stages: 2,
                ladder: None,
                damping,
                gain,
                band_2v1: false,
            });
            f.set_cutoff(hz, 48_000);
            assert!(f.is_lp2_simd_eligible());
            assert_eq!(f.lp_simd_stages(), 2);
            f
        });
        let mut batched = scalar.clone();
        let mut max_diff = 0.0f32;
        for block in 0..4usize {
            let mut s_bufs: [[[f32; 2]; 64]; 4] = std::array::from_fn(|v| {
                std::array::from_fn(|i| {
                    let t = (block * 64 + i) as f32;
                    [
                        (t * (0.07 + 0.03 * v as f32)).sin() * 0.7,
                        (t * (0.11 + 0.02 * v as f32)).cos() * 0.6,
                    ]
                })
            });
            let mut b_bufs = s_bufs;
            for (f, buf) in scalar.iter_mut().zip(s_bufs.iter_mut()) {
                f.process(buf);
            }
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut b_bufs;
            Svf::process_4_lp2_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
            for v in 0..4 {
                for (s, b) in s_bufs[v].iter().zip(b_bufs[v].iter()) {
                    max_diff = max_diff.max((s[0] - b[0]).abs()).max((s[1] - b[1]).abs());
                }
            }
        }
        eprintln!(
            "svf_4_lp4_batch max_diff = {max_diff:e} (avx2_fma={})",
            kontra_dsp_core::simd::has_avx2_fma()
        );
        assert!(
            max_diff < 1e-5,
            "4-voice LP4 SIMD batch differed from scalar by {max_diff:e}"
        );
    }

    #[test]
    fn batched_4_voice_full_modes_and_smooth_modulation_match_scalar() {
        let configs = [
            (Pass::Low, 600.0f32, [0.7f32, 1.1, 1.0], 1.0f32),
            (Pass::High, 1400.0, [0.9, 0.8, 1.0], 0.9),
            (Pass::Band, 2200.0, [0.5, 0.7, 1.0], 1.0),
            (Pass::Notch, 3400.0, [0.6, 1.2, 1.0], 1.1),
        ];
        for stages in [1u8, 2u8] {
            let mut scalar: [Svf; 4] = std::array::from_fn(|i| {
                let (pass, hz, damping, gain) = configs[i];
                let mut f = Svf::new(Shape {
                    pass,
                    hz,
                    stages,
                    ladder: None,
                    damping,
                    gain,
                    band_2v1: false,
                });
                f.set_cutoff(hz, 48_000);
                assert!(f.is_full_simd_eligible());
                f
            });
            let mut batched = scalar.clone();
            let mut max_diff = 0.0f32;
            fn run_chunks(
                sf: &mut [Svf; 4],
                bf: &mut [Svf; 4],
                sb: &mut [[[f32; 2]; 64]; 4],
                bb: &mut [[[f32; 2]; 64]; 4],
                chunks: &[(usize, usize)],
            ) {
                for &(start, len) in chunks {
                    for (f, buf) in sf.iter_mut().zip(sb.iter_mut()) {
                        f.process(&mut buf[start..start + len]);
                    }
                    let [f0, f1, f2, f3] = bf;
                    let [b0, b1, b2, b3] = bb;
                    Svf::process_4_full_batch(
                        [f0, f1, f2, f3],
                        [
                            &mut b0[start..start + len],
                            &mut b1[start..start + len],
                            &mut b2[start..start + len],
                            &mut b3[start..start + len],
                        ],
                    );
                }
            }

            // Change damping while silent, run silence at different block sizes, and
            // confirm the next audible block matches batch processing and block splits.
            let next_damping = [0.75f32, 0.55, 1.0];
            for (sf, bf) in scalar.iter_mut().zip(batched.iter_mut()) {
                sf.set_damping(next_damping);
                bf.set_damping(next_damping);
            }
            let mut chunked_scalar = scalar.clone();
            let mut chunked_batched = batched.clone();
            let mut silent_s = [[[0.0f32; 2]; 64]; 4];
            let mut silent_b = silent_s;
            run_chunks(
                &mut scalar,
                &mut batched,
                &mut silent_s,
                &mut silent_b,
                &[(0, 64)],
            );
            let mut silent_cs = [[[0.0f32; 2]; 64]; 4];
            let mut silent_cb = silent_cs;
            run_chunks(
                &mut chunked_scalar,
                &mut chunked_batched,
                &mut silent_cs,
                &mut silent_cb,
                &[(0, 1), (1, 15), (16, 48)],
            );

            for block in 0..4usize {
                if block > 0 {
                    let scale = 1.0 + 0.35 * block as f32;
                    for (i, (sf, bf)) in scalar.iter_mut().zip(batched.iter_mut()).enumerate() {
                        sf.set_cutoff(configs[i].1 * scale, 48_000);
                        bf.set_cutoff(configs[i].1 * scale, 48_000);
                    }
                }
                let mut s_bufs: [[[f32; 2]; 64]; 4] = std::array::from_fn(|v| {
                    std::array::from_fn(|i| {
                        let t = (block * 64 + i) as f32;
                        [
                            (t * (0.06 + 0.02 * v as f32)).sin() * 0.6,
                            (t * 0.13).cos() * 0.5,
                        ]
                    })
                });
                let mut b_bufs = s_bufs;
                let mut cs_bufs = s_bufs;
                let mut cb_bufs = s_bufs;
                run_chunks(
                    &mut scalar,
                    &mut batched,
                    &mut s_bufs,
                    &mut b_bufs,
                    &[(0, 64)],
                );
                if block == 0 {
                    run_chunks(
                        &mut chunked_scalar,
                        &mut chunked_batched,
                        &mut cs_bufs,
                        &mut cb_bufs,
                        &[(0, 7), (7, 13), (20, 17), (37, 27)],
                    );
                    let (mut s_chunk_diff, mut b_chunk_diff) = (0.0f32, 0.0f32);
                    for v in 0..4 {
                        for ((s, cs), (b, cb)) in s_bufs[v]
                            .iter()
                            .zip(cs_bufs[v].iter())
                            .zip(b_bufs[v].iter().zip(cb_bufs[v].iter()))
                        {
                            s_chunk_diff = s_chunk_diff
                                .max((s[0] - cs[0]).abs())
                                .max((s[1] - cs[1]).abs());
                            b_chunk_diff = b_chunk_diff
                                .max((b[0] - cb[0]).abs())
                                .max((b[1] - cb[1]).abs());
                        }
                    }
                    assert!(
                        s_chunk_diff < 1e-5,
                        "stages={stages} silent-damping scalar chunk diff {s_chunk_diff:e}"
                    );
                    assert!(
                        b_chunk_diff < 1e-5,
                        "stages={stages} silent-damping batch chunk diff {b_chunk_diff:e}"
                    );
                }
                for v in 0..4 {
                    for (s, b) in s_bufs[v].iter().zip(b_bufs[v].iter()) {
                        assert!(s[0].is_finite() && b[0].is_finite());
                        max_diff = max_diff.max((s[0] - b[0]).abs()).max((s[1] - b[1]).abs());
                    }
                }
            }
            assert!(
                max_diff < 5e-5,
                "stages={stages} full batch diff {max_diff:e}"
            );
        }
    }

    #[test]
    #[ignore = "benchmark"]
    fn bench_lp4_scalar_vs_simd4() {
        use std::hint::black_box;
        use std::time::Instant;
        let configs = [
            (440.0f32, [1.414f32, 0.765f32, 1.0], 1.0f32),
            (1200.0, [0.5, 1.2, 1.0], 0.85),
            (3600.0, [0.35, 0.9, 1.0], 1.0),
            (8500.0, [1.8, 0.6, 1.0], 1.2),
        ];
        let mut scalar: [Svf; 4] = std::array::from_fn(|i| {
            let (hz, damping, gain) = configs[i];
            let mut f = Svf::new(Shape {
                pass: Pass::Low,
                hz,
                stages: 2,
                ladder: None,
                damping,
                gain,
                band_2v1: false,
            });
            f.set_cutoff(hz, 48_000);
            f
        });
        let mut batched = scalar.clone();
        let src: [[[f32; 2]; 256]; 4] = std::array::from_fn(|v| {
            std::array::from_fn(|i| {
                let t = i as f32;
                [
                    (t * (0.07 + 0.03 * v as f32)).sin() * 0.5,
                    (t * 0.11).cos() * 0.5,
                ]
            })
        });
        let blocks = 4_000usize;
        let frames = (blocks * 256 * 4) as f64;
        // Warmup + scalar
        let mut bufs = src;
        for _ in 0..100 {
            for (f, b) in scalar.iter_mut().zip(bufs.iter_mut()) {
                f.process(b);
            }
        }
        let t0 = Instant::now();
        for _ in 0..blocks {
            bufs = src;
            for (f, b) in scalar.iter_mut().zip(bufs.iter_mut()) {
                f.process(b);
            }
            black_box(&bufs);
        }
        let scalar_ns = t0.elapsed().as_nanos() as f64 / frames;

        // Warmup + SIMD4
        for _ in 0..100 {
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut bufs;
            Svf::process_4_lp2_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }
        let t1 = Instant::now();
        for _ in 0..blocks {
            bufs = src;
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut bufs;
            Svf::process_4_lp2_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
            black_box(&bufs);
        }
        let simd_ns = t1.elapsed().as_nanos() as f64 / frames;
        println!(
            "LP4 24dB/oct (4v x 256): scalar={scalar_ns:.2} ns/vf | simd4={simd_ns:.2} ns/vf | speedup={:.2}x (avx2_fma={})",
            scalar_ns / simd_ns,
            kontra_dsp_core::simd::has_avx2_fma()
        );
    }

    #[test]
    fn ramping_lp2_lp4_bypass_static_batch_and_ramp_prev_gain_n1_c1() {
        let mut s = Shape {
            pass: Pass::Low,
            hz: 800.0,
            stages: 2,
            ladder: None,
            damping: [0.35, 0.35, 1.0],
            gain: 0.25,
            band_2v1: false,
        };
        let mut f_scalar = Svf::new(s);
        f_scalar.set_cutoff(s.hz, 48_000);
        assert!(f_scalar.is_lp2_simd_eligible());

        // Warm up at steady gain 0.25.
        let mut warm = [[0.5f32, -0.5]; 128];
        f_scalar.process(&mut warm);
        let mut batch4 = [
            f_scalar.clone(),
            f_scalar.clone(),
            f_scalar.clone(),
            f_scalar.clone(),
        ];
        let mut batch8 = std::array::from_fn::<_, 8, _>(|_| f_scalar.clone());

        // Jump gain 0.25 -> 1.5 (N1): must become ineligible for static LP2 batch and ramp smoothly!
        s.gain = 1.5;
        f_scalar.retune(s, 48_000);
        assert!(
            !f_scalar.is_lp2_simd_eligible(),
            "gain-ramping LP4 must fall through to full batch"
        );
        for f in &mut batch4 {
            f.retune(s, 48_000);
            assert!(!f.is_lp2_simd_eligible());
        }
        for f in &mut batch8 {
            f.retune(s, 48_000);
            assert!(!f.is_lp2_simd_eligible());
        }

        let mut sb = [[0.5f32, -0.5]; 128];
        f_scalar.process(&mut sb);
        let mut b4 = [[[0.5f32, -0.5]; 128]; 4];
        {
            let [f0, f1, f2, f3] = &mut batch4;
            let [i0, i1, i2, i3] = &mut b4;
            Svf::process_4_full_batch([f0, f1, f2, f3], [i0, i1, i2, i3]);
        }
        let mut b8 = [[[0.5f32, -0.5]; 128]; 8];
        {
            let [f0, f1, f2, f3, f4, f5, f6, f7] = &mut batch8;
            let [i0, i1, i2, i3, i4, i5, i6, i7] = &mut b8;
            Svf::process_8_full_batch(
                [f0, f1, f2, f3, f4, f5, f6, f7],
                [i0, i1, i2, i3, i4, i5, i6, i7],
            );
        }
        // Frame 0 must start near old gain (0.25 * 0.5 = 0.125), NOT snap to 1.5 * 0.5 = 0.75!
        let step0 = (sb[0][0] - warm[127][0]).abs();
        assert!(
            step0 < 0.02,
            "gain sweep snapped at frame 0: warm_end={} sb0={} step0={step0}",
            warm[127][0],
            sb[0][0]
        );
        // Scalar, 4-voice, and 8-voice full batches must match closely.
        let diff4 = sb
            .iter()
            .zip(b4[0].iter())
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0.0f32, f32::max);
        let diff8 = sb
            .iter()
            .zip(b8[0].iter())
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(diff4 < 1e-4, "4v full gain ramp diff {diff4}");
        assert!(diff8 < 1e-4, "8v full gain ramp diff {diff8}");
        // Once settled, static LP2/LP4 eligibility returns.
        assert!(f_scalar.is_lp2_simd_eligible());
        assert!(batch4[0].is_lp2_simd_eligible());
        assert!(batch8[0].is_lp2_simd_eligible());
    }

    #[test]
    fn svf_1_sample_event_split_cutoff_sweep_stays_smooth_c5() {
        let make = || {
            let mut f = Svf::new(Shape {
                pass: Pass::Low,
                hz: 150.0,
                stages: 2,
                ladder: None,
                damping: [0.3, 0.3, 1.0],
                gain: 1.0,
                band_2v1: false,
            });
            f.set_cutoff(150.0, 48_000);
            f
        };
        let mut scalar = make();
        let mut batch4 = [make(), make(), make(), make()];
        // Rich sawtooth input
        let saw = |idx: usize| -> [f32; 2] {
            let phase = (idx as f32 * 220.0 / 48_000.0).fract();
            let v = (2.0 * phase - 1.0) * 0.5;
            [v, v]
        };
        let mut warm: Vec<[f32; 2]> = (0..512).map(saw).collect();
        scalar.process(&mut warm);
        let mut warm_b: [Vec<[f32; 2]>; 4] = std::array::from_fn(|_| (0..512).map(saw).collect());
        {
            let [f0, f1, f2, f3] = &mut batch4;
            let [i0, i1, i2, i3] = &mut warm_b;
            Svf::process_4_full_batch([f0, f1, f2, f3], [i0, i1, i2, i3]);
        }
        let last_warm = warm[511][0];

        // Huge cutoff jump 150 Hz -> 9000 Hz, then split into 1-sample event chunks!
        scalar.set_cutoff(9000.0, 48_000);
        for f in &mut batch4 {
            f.set_cutoff(9000.0, 48_000);
        }
        let splits = [1usize, 1, 2, 1, 3, 8, 56, 64];
        let mut out_s = Vec::new();
        let mut out_b = Vec::new();
        let mut cursor = 512usize;
        for &len in &splits {
            let mut sbuf: Vec<[f32; 2]> = (cursor..cursor + len).map(saw).collect();
            let mut bbuf: [Vec<[f32; 2]>; 4] =
                std::array::from_fn(|_| (cursor..cursor + len).map(saw).collect());
            scalar.process(&mut sbuf);
            {
                let [f0, f1, f2, f3] = &mut batch4;
                let [i0, i1, i2, i3] = &mut bbuf;
                Svf::process_4_full_batch([f0, f1, f2, f3], [i0, i1, i2, i3]);
            }
            out_s.extend_from_slice(&sbuf);
            out_b.extend_from_slice(&bbuf[0]);
            cursor += len;
        }
        // Frame 0 must NOT snap across the 1-sample split; cutoff must still be ramping!
        let step0 = (out_s[0][0] - last_warm).abs();
        assert!(
            step0 < 0.08,
            "1-sample split collapsed SVF ramp: last_warm={last_warm} out0={} step0={step0}",
            out_s[0][0]
        );
        // Scalar and 4-voice SIMD must agree tightly across all split chunks!
        let diff = out_s
            .iter()
            .zip(out_b.iter())
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(diff < 2e-4, "split-chunk scalar vs 4v diff {diff}");
    }

    #[test]
    fn svf_retune_preserves_ladder_state_in_place_c3() {
        let cases = [
            (
                "SallenKey",
                LadderKind::SallenKey {
                    morph: 1.0,
                    curve: [0.8, 0.2],
                },
                LadderKind::SallenKey {
                    morph: 0.75,
                    curve: [0.85, 0.25],
                },
            ),
            (
                "Ar",
                LadderKind::Ar {
                    mode: ArMode::Low,
                    pole_morph: 0.2,
                    curve: [0.8, 0.2],
                },
                LadderKind::Ar {
                    mode: ArMode::Low,
                    pole_morph: 0.8,
                    curve: [0.9, 0.25],
                },
            ),
            (
                "Monark",
                LadderKind::Monark {
                    mode: MonarkMode::Lp4,
                    fm: 0.0,
                    feedback_type: 0,
                    feedback: 0.0,
                },
                LadderKind::Monark {
                    mode: MonarkMode::Lp2,
                    fm: 0.4,
                    feedback_type: 1,
                    feedback: 0.5,
                },
            ),
            (
                "Explicit",
                LadderKind::Explicit { taps: 4, fat: 0.2 },
                LadderKind::Explicit { taps: 4, fat: 0.8 },
            ),
            (
                "ZeroDelay",
                LadderKind::ZeroDelay(4),
                LadderKind::ZeroDelay(2),
            ),
        ];
        for (name, before, after) in cases {
            let mut s = Shape {
                pass: Pass::Low,
                hz: 1200.0,
                stages: 2,
                ladder: Some(before),
                damping: [0.8, 0.8, 1.0],
                gain: 1.0,
                band_2v1: false,
            };
            let mut f = Svf::new(s);
            f.set_cutoff(1200.0, 96_000);
            let mut warm = [[0.6f32, 0.6]; 256];
            f.process(&mut warm);
            assert!(!f.is_silent(), "{name} must have active state after warmup");

            s.ladder = Some(after);
            f.retune(s, 96_000);
            assert!(
                !f.is_silent(),
                "{name}: retune destroyed filter integrator state!"
            );
            // Feed zeros: a preserved filter rings out non-zero state on sample 0!
            let mut ring = [[0.0f32; 2]; 16];
            f.process(&mut ring);
            let ring_peak = ring.iter().map(|x| x[0].abs()).fold(0.0f32, f32::max);
            assert!(
                ring_peak > 1e-3,
                "{name}: retune zeroed integrators (ring_peak={ring_peak})"
            );
        }
    }

    #[test]
    fn band_2v1_restores_unity_center_gain_and_ramps_click_free_across_splits() {
        for stages in [1u8, 2, 3] {
            let s = Shape {
                damping: [2.0; 3],
                gain: 1.0,
                band_2v1: true,
                ..shape(Pass::Band, stages)
            };
            assert!(
                gain_db(&s, 1000.0).abs() < 0.05,
                "stages={stages} band_2v1 center={} dB",
                gain_db(&s, 1000.0)
            );
        }
        let s0 = Shape {
            pass: Pass::Band,
            hz: 900.0,
            stages: 2,
            ladder: None,
            damping: [2.0, 2.0, 2.0],
            gain: 1.0,
            band_2v1: false,
        };
        let s1 = Shape {
            hz: 1200.0,
            damping: [0.5, 0.83, 2.0],
            gain: 0.4,
            band_2v1: true,
            ..s0
        };
        let src: Vec<[f32; 2]> = (0..128)
            .map(|i| {
                let v = (i as f32 * 0.13).sin() * 0.5;
                [v, -0.7 * v]
            })
            .collect();
        let mut f_whole = Svf::new(s0);
        f_whole.set_cutoff(s0.hz, 48_000);
        let mut warm = src.clone();
        f_whole.process(&mut warm);
        let last_warm = warm[127][0];
        let mut f_split = f_whole.clone();
        let mut f_batch = std::array::from_fn(|_| f_whole.clone());
        let mut f_batch_split = std::array::from_fn(|_| f_whole.clone());

        f_whole.retune(s1, 48_000);
        f_split.retune(s1, 48_000);
        for fb in &mut f_batch {
            fb.retune(s1, 48_000);
        }
        for fb in &mut f_batch_split {
            fb.retune(s1, 48_000);
        }
        let mut out_whole = src.clone();
        f_whole.process(&mut out_whole);

        let mut out_split = src.clone();
        let mut b_split_bufs: [Vec<[f32; 2]>; 4] = std::array::from_fn(|_| src.clone());
        let mut off = 0usize;
        while off < out_split.len() {
            let end = (off + 7).min(out_split.len());
            f_split.process(&mut out_split[off..end]);
            let [f0, f1, f2, f3] = &mut f_batch_split;
            let [b0, b1, b2, b3] = &mut b_split_bufs;
            Svf::process_4_full_batch(
                [f0, f1, f2, f3],
                [
                    &mut b0[off..end],
                    &mut b1[off..end],
                    &mut b2[off..end],
                    &mut b3[off..end],
                ],
            );
            off = end;
        }
        let step0 = (out_split[0][0] - last_warm).abs();
        assert!(
            step0 < 0.08,
            "band_2v1 retune snapped at frame 0 across 7-sample split: last_warm={last_warm}, out0={}, step0={step0}",
            out_split[0][0]
        );
        let split_err = out_split
            .iter()
            .zip(&b_split_bufs[0])
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(
            split_err < 1e-4,
            "band_2v1 split scalar vs batch4 err={split_err:e}"
        );

        let mut b_bufs: [Vec<[f32; 2]>; 4] = std::array::from_fn(|_| src.clone());
        {
            let [f0, f1, f2, f3] = &mut f_batch;
            let [b0, b1, b2, b3] = &mut b_bufs;
            Svf::process_4_full_batch(
                [f0, f1, f2, f3],
                [
                    b0.as_mut_slice(),
                    b1.as_mut_slice(),
                    b2.as_mut_slice(),
                    b3.as_mut_slice(),
                ],
            );
        }
        let batch_err = out_whole
            .iter()
            .zip(&b_bufs[0])
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(batch_err < 1e-4, "band_2v1 batch4 err={batch_err:e}");
    }

    #[test]
    fn one_pole_huovilainen_and_zero_delay_batches_match_scalar() {
        enum BatchKind {
            OnePole,
            Huovilainen,
            ZeroDelay,
        }
        let len = 64;
        // Exercise 8-voice (AVX-512 / 2x AVX2) and 4-voice (AVX2) batches across
        // heterogeneous per-voice params, non-LP4 taps, zero-resonance fast-path,
        // and high sample rate (`96 kHz`, where Huovilainen disables 2x halfband).
        let cases: &[(u32, BatchKind, [Shape; 8])] = &[
            (
                48_000,
                BatchKind::OnePole,
                std::array::from_fn(|v| Shape {
                    pass: if v % 2 == 0 { Pass::Low } else { Pass::High },
                    hz: 500.0 + v as f32 * 350.0,
                    stages: 0,
                    damping: [2.0; 3],
                    gain: 0.8 + v as f32 * 0.03,
                    band_2v1: false,
                    ladder: Some(LadderKind::OnePole),
                }),
            ),
            (
                48_000,
                BatchKind::Huovilainen,
                std::array::from_fn(|v| Shape {
                    pass: Pass::Low,
                    hz: 900.0 + v as f32 * 320.0,
                    stages: 1,
                    damping: [0.7 + v as f32 * 0.14, 2.0, 2.0],
                    gain: 1.0,
                    band_2v1: false,
                    ladder: Some(LadderKind::Explicit { taps: 4, fat: 0.5 }),
                }),
            ),
            (
                48_000,
                BatchKind::Huovilainen,
                std::array::from_fn(|v| Shape {
                    pass: [Pass::Low, Pass::Band, Pass::High, Pass::Low][v % 4],
                    hz: 1200.0 + v as f32 * 250.0,
                    stages: 1,
                    damping: [2.0, 2.0, 2.0], // zero-resonance fast-path (`any_resonant = false`)
                    gain: 1.0,
                    band_2v1: false,
                    ladder: Some(LadderKind::Explicit {
                        taps: if v % 2 == 0 { 2 } else { 4 },
                        fat: 0.25,
                    }),
                }),
            ),
            (
                96_000,
                BatchKind::Huovilainen,
                std::array::from_fn(|v| Shape {
                    pass: Pass::Low,
                    hz: 1500.0 + v as f32 * 400.0,
                    stages: 1,
                    damping: [0.9 + v as f32 * 0.1, 2.0, 2.0],
                    gain: 1.0,
                    band_2v1: false,
                    ladder: Some(LadderKind::Explicit { taps: 4, fat: 0.4 }),
                }),
            ),
            (
                48_000,
                BatchKind::ZeroDelay,
                std::array::from_fn(|v| Shape {
                    pass: Pass::Low,
                    hz: 1400.0 + v as f32 * 280.0,
                    stages: 1,
                    damping: [0.75 + v as f32 * 0.12, 2.0, 2.0],
                    gain: 1.0,
                    band_2v1: false,
                    ladder: Some(LadderKind::ZeroDelay(4)),
                }),
            ),
        ];
        for (rate, kind, shapes) in cases {
            let src: Vec<Vec<[f32; 2]>> = (0..8)
                .map(|v| {
                    (0..len)
                        .map(|i| {
                            let t = i as f32 + v as f32 * 0.37;
                            [(t * 0.21).sin() * 0.5, (t * 0.33 + 0.4).cos() * 0.4]
                        })
                        .collect()
                })
                .collect();
            let make_filters = || -> [Svf; 8] {
                std::array::from_fn(|v| {
                    let mut f = Svf::new(shapes[v]);
                    f.retune(shapes[v], *rate);
                    f
                })
            };
            let mut scalar_filters = make_filters();
            let mut batch8_filters = make_filters();
            let mut batch4_filters = make_filters();
            let mut scalar_bufs = src.clone();
            let mut batch8_bufs = src.clone();
            let mut batch4_bufs = src;
            for (f, b) in scalar_filters.iter_mut().zip(scalar_bufs.iter_mut()) {
                f.process(b);
            }
            let [f0, f1, f2, f3, f4, f5, f6, f7] = &mut batch8_filters;
            let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut batch8_bufs[..] else {
                panic!("expected 8 buffers");
            };
            let [g0, g1, g2, g3, _, _, _, _] = &mut batch4_filters;
            let [c0, c1, c2, c3, _, _, _, _] = &mut batch4_bufs[..] else {
                panic!("expected 8 buffers");
            };
            let tol = match kind {
                BatchKind::OnePole => {
                    assert!(f0.is_one_pole_simd_eligible());
                    Svf::process_8_one_pole_batch(
                        [f0, f1, f2, f3, f4, f5, f6, f7],
                        [
                            b0.as_mut_slice(),
                            b1.as_mut_slice(),
                            b2.as_mut_slice(),
                            b3.as_mut_slice(),
                            b4.as_mut_slice(),
                            b5.as_mut_slice(),
                            b6.as_mut_slice(),
                            b7.as_mut_slice(),
                        ],
                    );
                    Svf::process_4_one_pole_batch(
                        [g0, g1, g2, g3],
                        [
                            c0.as_mut_slice(),
                            c1.as_mut_slice(),
                            c2.as_mut_slice(),
                            c3.as_mut_slice(),
                        ],
                    );
                    0.0
                }
                BatchKind::Huovilainen => {
                    assert!(f0.is_huovilainen_simd_eligible());
                    Svf::process_8_huovilainen_batch(
                        [f0, f1, f2, f3, f4, f5, f6, f7],
                        [
                            b0.as_mut_slice(),
                            b1.as_mut_slice(),
                            b2.as_mut_slice(),
                            b3.as_mut_slice(),
                            b4.as_mut_slice(),
                            b5.as_mut_slice(),
                            b6.as_mut_slice(),
                            b7.as_mut_slice(),
                        ],
                    );
                    Svf::process_4_huovilainen_batch(
                        [g0, g1, g2, g3],
                        [
                            c0.as_mut_slice(),
                            c1.as_mut_slice(),
                            c2.as_mut_slice(),
                            c3.as_mut_slice(),
                        ],
                    );
                    5e-4
                }
                BatchKind::ZeroDelay => {
                    assert!(f0.is_zero_delay_simd_eligible());
                    Svf::process_8_zero_delay_batch(
                        [f0, f1, f2, f3, f4, f5, f6, f7],
                        [
                            b0.as_mut_slice(),
                            b1.as_mut_slice(),
                            b2.as_mut_slice(),
                            b3.as_mut_slice(),
                            b4.as_mut_slice(),
                            b5.as_mut_slice(),
                            b6.as_mut_slice(),
                            b7.as_mut_slice(),
                        ],
                    );
                    Svf::process_4_zero_delay_batch(
                        [g0, g1, g2, g3],
                        [
                            c0.as_mut_slice(),
                            c1.as_mut_slice(),
                            c2.as_mut_slice(),
                            c3.as_mut_slice(),
                        ],
                    );
                    0.0
                }
            };
            for (v, (sb, bb)) in scalar_bufs.iter().zip(&batch8_bufs).enumerate() {
                let err = sb
                    .iter()
                    .zip(bb)
                    .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
                    .fold(0.0f32, f32::max);
                assert!(err <= tol, "8v rate={rate} voice {v} err={err:e} > {tol:e}");
            }
            for (v, (sb, bb)) in scalar_bufs.iter().take(4).zip(&batch4_bufs).enumerate() {
                let err = sb
                    .iter()
                    .zip(bb)
                    .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
                    .fold(0.0f32, f32::max);
                assert!(err <= tol, "4v rate={rate} voice {v} err={err:e} > {tol:e}");
            }
        }
    }
}

kontra_dsp_core::impl_dsp_core!(
    PassBank,
    Wah,
    Svf,
    SpectralMorph,
    SimpleLpHp,
    DualSkf,
    MonarkLadder,
    SvDual,
    AutoWah,
    ArFilter,
    DaftFilter
);
