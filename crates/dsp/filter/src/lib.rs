//! Filters: one state-variable shape per class (03-DSP.md §3). A fixed
//! state-variable stage is the bilinear transform of its analog prototype, so
//! it runs as a biquad; formats load their own cutoff, damping and gain laws.
//! A cutoff that moves runs the same shape as [`Svf`], whose trapezoidal
//! integrators stay stable and click-free under per-span coefficient changes,
//! which a direct-form biquad's state does not guarantee (its state is not the
//! filter's energy). One shape, two runners: they agree to 1e-5 at a fixed cutoff.

mod cascade;
mod clocked;
mod formant;
mod huovilainen;
mod ladder;
mod notches;
mod pass_bank;
mod sallen_key;
mod spectral_morph;
mod wah;

pub use cascade::{Cascade, CascadeSettings, CascadeStage};
pub use clocked::{Clocked, ClockedShape};
pub use formant::{Formant, VowelSet, Vowels};
pub use huovilainen::Huovilainen;
pub use kontra_dsp_core::Biquad;
use kontra_dsp_core::flush;
pub use ladder::Ladder;
pub use notches::{MAX_STAGES, NotchSettings, Notches};
pub use pass_bank::{PassBank, PassBankSettings};
pub use sallen_key::SallenKey;
pub use spectral_morph::{SpectralMorph, SpectralMorphSettings};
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
}

const CASCADE_GAIN_RAMP_SAMPLES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
struct CascadeGainRamp {
    cur: f64,
    tgt: f64,
    step: f64,
    rem: usize,
}

impl CascadeGainRamp {
    fn new(gain: f64) -> Self {
        Self {
            cur: gain,
            tgt: gain,
            step: 0.0,
            rem: 0,
        }
    }

    fn snap(&mut self, gain: f64) {
        self.cur = gain;
        self.tgt = gain;
        self.step = 0.0;
        self.rem = 0;
    }

    fn set_target(&mut self, tgt: f64) {
        if (tgt - self.tgt).abs() <= 1e-12 {
            return;
        }
        if (tgt - self.cur).abs() <= 1e-12 {
            self.snap(tgt);
            return;
        }
        self.tgt = tgt;
        self.step = (tgt - self.cur) / CASCADE_GAIN_RAMP_SAMPLES as f64;
        self.rem = CASCADE_GAIN_RAMP_SAMPLES;
    }

    fn is_ramping(&self) -> bool {
        self.rem > 0
    }

    fn next_sample(&mut self) -> f64 {
        if self.rem > 0 {
            self.cur += self.step;
            self.rem -= 1;
            if self.rem == 0 {
                self.cur = self.tgt;
                self.step = 0.0;
            }
        }
        self.cur
    }
}

/// Returns the band-pass compensation factor for cascaded two-pole stages after the first.
fn cascade_compensation(pass: Pass, stages: u8, damping: [f32; 3]) -> f64 {
    if pass == Pass::Band {
        damping
            .iter()
            .take(usize::from(stages))
            .skip(1)
            .map(|&k| f64::from(k))
            .product()
    } else {
        1.0
    }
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
}

#[derive(Clone, Debug, PartialEq)]
enum Kernel {
    OnePole([f64; 2]),
    ZeroDelay(Ladder),
    Explicit(Box<Huovilainen>),
    SallenKey(SallenKey),
}

/// Dispatches an identical method expression across non-OnePole `Kernel` variants.
macro_rules! on_ladder {
    ($k:expr, $on_one:expr, |$l:ident| $body:expr) => {
        match $k {
            Kernel::ZeroDelay($l) => $body,
            Kernel::Explicit($l) => $body,
            Kernel::SallenKey($l) => $body,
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
        first.scale(
            cascade_compensation(shape.pass, shape.stages, shape.damping) * f64::from(shape.gain),
        );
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
    gain_ramp: &mut CascadeGainRamp,
    gain: f64,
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
        }
        let comp = if RAMP {
            gain_ramp.next_sample()
        } else {
            gain_ramp.cur
        };
        let total_gain = comp * gain;
        let mut v = [f64::from(frame[0]), f64::from(frame[1])];
        for ((i1, i2), &cs) in ic1.iter_mut().zip(&mut ic2).zip(c.iter()) {
            v = svf_stage(pass, v, i1, i2, cs);
        }
        *frame = [(v[0] * total_gain) as f32, (v[1] * total_gain) as f32];
    }
    for (st, (&i1, &i2)) in state.iter_mut().zip(ic1.iter().zip(&ic2)) {
        *st = [[i1[0], i2[0]], [i1[1], i2[1]]];
    }
}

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
    cascade_gain_ramp: CascadeGainRamp,
    one_pole_a: f64,
    state: [[[f64; 2]; 2]; 3],
    rate: f64,
    ladder: Option<Kernel>,
    spare: Option<Box<Huovilainen>>,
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
            cascade_gain_ramp: CascadeGainRamp::new(cascade_compensation(
                shape.pass,
                shape.stages,
                shape.damping,
            )),
            one_pole_a: 1.0,
            state: [[[0.0; 2]; 2]; 3],
            rate: 1.0,
            ladder: None,
            spare: match shape.ladder {
                Some(LadderKind::Explicit { taps, fat }) => {
                    Some(Box::new(Huovilainen::new(taps, fat)))
                }
                _ => None,
            },
        };
        svf.ladder = shape.ladder.and_then(|l| svf.kernel(l));
        svf
    }

    /// Keeps an explicit ladder's box at hand, off the audio thread, so a
    /// later [`Self::retune`] can switch to any ladder.
    pub fn keep_spare(&mut self) {
        if !matches!(self.ladder, Some(Kernel::Explicit(_))) && self.spare.is_none() {
            self.spare = Some(Box::new(Huovilainen::new(1, 1.0)));
        }
    }

    fn kernel(&mut self, kind: LadderKind) -> Option<Kernel> {
        Some(match kind {
            LadderKind::OnePole => Kernel::OnePole([0.0; 2]),
            LadderKind::ZeroDelay(taps) => Kernel::ZeroDelay(Ladder::new(taps)),
            LadderKind::Explicit { taps, fat } => {
                let mut b = self.spare.take()?;
                *b = Huovilainen::new(taps, fat);
                Kernel::Explicit(b)
            }
            LadderKind::SallenKey { morph, curve } => {
                Kernel::SallenKey(SallenKey::new(morph, curve))
            }
        })
    }

    #[inline]
    fn target_cascade_compensation(&self) -> f64 {
        cascade_compensation(self.shape.pass, self.shape.stages, self.shape.damping)
    }

    #[inline]
    fn prepare_cascade_gain_ramp(&mut self) -> f64 {
        let tgt = self.target_cascade_compensation();
        if self.prev_g <= 0.0 {
            self.cascade_gain_ramp.snap(tgt);
        } else {
            self.cascade_gain_ramp.set_target(tgt);
        }
        tgt
    }

    /// Moves the cutoff to `hz` at `rate`, held below 0.49 of the rate.
    pub fn set_cutoff(&mut self, hz: f32, rate: u32) {
        let rate = f64::from(rate.max(1));
        let hz = f64::from(hz).max(1.0).min(0.49 * rate);
        let first = self.g == 0.0;
        if self.hz != hz as f32 || self.rate != rate || first {
            self.g = (std::f64::consts::PI * hz / rate).tan();
            self.one_pole_a = (-std::f64::consts::TAU * hz / rate).exp();
            if first {
                self.prev_g = self.g;
                self.prev_damping = self.shape.damping;
                let comp = self.target_cascade_compensation();
                self.cascade_gain_ramp.snap(comp);
            }
        }
        (self.hz, self.rate) = (hz as f32, rate);
    }

    #[inline]
    fn snap_zero_state_silent_prefix(&mut self, buf: &[[f32; 2]]) -> usize {
        if buf.is_empty() || !self.state.iter().flatten().flatten().all(|&s| s == 0.0) {
            return 0;
        }
        let first_active = buf.iter().position(|fr| fr[0] != 0.0 || fr[1] != 0.0);
        if first_active != Some(0) {
            self.prev_g = self.g;
            self.prev_damping = self.shape.damping;
            let comp = self.target_cascade_compensation();
            self.cascade_gain_ramp.snap(comp);
        }
        first_active.unwrap_or(buf.len())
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
                on_ladder!(ladder, (), |l| {
                    l.tune(hz, self.rate, r);
                    l.process(io, gain);
                });
            }
            return;
        }
        let silent_prefix = self.snap_zero_state_silent_prefix(io);
        let Some(io) = io.get_mut(silent_prefix..).filter(|s| !s.is_empty()) else {
            return;
        };
        let pass = self.shape.pass;
        if self.shape.stages == 0 {
            if pass == Pass::High {
                run_zero_stage::<true>(io, &mut self.state, g, gain);
            } else {
                run_zero_stage::<false>(io, &mut self.state, g, gain);
            }
            return;
        }
        let stage_c = |gv: f64, damp: [f32; 3]| {
            damp.map(|k| {
                let k = f64::from(k);
                let a1 = 1.0 / (1.0 + gv * (gv + k));
                [k, a1, gv * a1, gv * gv * a1]
            })
        };
        let c = stage_c(g, self.shape.damping);
        self.prepare_cascade_gain_ramp();
        let coeff_ramping =
            (self.prev_g - g).abs() > 1e-9 || self.prev_damping != self.shape.damping;
        let ramping = (coeff_ramping && self.prev_g > 0.0) || self.cascade_gain_ramp.is_ramping();
        macro_rules! dispatch {
            ($ramp:expr, $c0:expr) => {{
                macro_rules! arm {
                    ($p:expr) => {
                        match self.shape.stages {
                            1 => run_n::<1, $ramp>(
                                io,
                                &mut self.state,
                                $c0,
                                c,
                                &mut self.cascade_gain_ramp,
                                gain,
                                $p,
                            ),
                            2 => run_n::<2, $ramp>(
                                io,
                                &mut self.state,
                                $c0,
                                c,
                                &mut self.cascade_gain_ramp,
                                gain,
                                $p,
                            ),
                            _ => run_n::<3, $ramp>(
                                io,
                                &mut self.state,
                                $c0,
                                c,
                                &mut self.cascade_gain_ramp,
                                gain,
                                $p,
                            ),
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
            let c0 = if coeff_ramping && self.prev_g > 0.0 {
                stage_c(self.prev_g, self.prev_damping)
            } else {
                c
            };
            dispatch!(true, c0);
        } else {
            dispatch!(false, c);
        }
        self.prev_g = g;
        self.prev_damping = self.shape.damping;
        flush(self.state.as_flattened_mut().as_flattened_mut());
    }

    /// Follows `shape` at `rate`: cutoff, damping, gain, pass and stage
    /// count move in place, keeping the state.
    pub fn retune(&mut self, shape: Shape, rate: u32) -> bool {
        if shape.ladder != self.shape.ladder {
            let old = match self.ladder.take() {
                Some(Kernel::Explicit(b)) if self.spare.is_none() => {
                    self.spare = Some(b);
                    None
                }
                other => other,
            };
            if let Some(kind) = shape.ladder {
                match self.kernel(kind) {
                    Some(k) => self.ladder = Some(k),
                    None => {
                        self.ladder = old;
                        return false;
                    }
                }
            }
        }
        self.shape = shape;
        if shape.hz != self.hz {
            self.set_cutoff(shape.hz, rate);
        }
        true
    }

    /// Moves the stages' damping `k` (`1/Q`) without touching the state.
    pub fn set_damping(&mut self, damping: [f32; 3]) {
        self.shape.damping = damping;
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
        self.prev_g = self.g;
        self.prev_damping = self.shape.damping;
        let comp = self.target_cascade_compensation();
        self.cascade_gain_ramp.snap(comp);
        match &mut self.ladder {
            Some(Kernel::OnePole(state)) => *state = [0.0; 2],
            Some(other) => on_ladder!(other, (), |l| l.reset()),
            None => {}
        }
    }

    /// Returns `true` when this filter is a plain 1-stage LP2 (12 dB/oct) or
    /// 2-stage LP4 (24 dB/oct) low-pass SVF eligible for 4-wide SIMD batching
    /// via [`Self::process_4_lp2_batch`].
    #[must_use]
    #[inline]
    pub fn is_lp2_simd_eligible(&self) -> bool {
        self.ladder.is_none()
            && matches!(self.shape.stages, 1 | 2)
            && self.shape.pass == Pass::Low
            && self.g > 0.0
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
    fn run_4_lp_stage(filters: &mut [&mut Self; 4], io: &mut [&mut [[f32; 2]]; 4], stage: usize) {
        let mut st = kontra_dsp_core::simd::Svf4State::default();
        for (v, f) in filters.iter().enumerate() {
            let (ic1, ic2, _, k) = f.lp2_stage_state_coeffs(stage);
            let g64 = f.g;
            let k64 = f64::from(k);
            let a1 = 1.0 / (1.0 + g64 * (g64 + k64));
            let a2 = g64 * a1;
            let a3 = g64 * a2;
            let base = v * 2;
            if let Some(dst) = st.ic1.get_mut(base..base + 2) {
                dst.copy_from_slice(&ic1);
            }
            if let Some(dst) = st.ic2.get_mut(base..base + 2) {
                dst.copy_from_slice(&ic2);
            }
            if let Some(dst) = st.a1.get_mut(base..base + 2) {
                dst.fill(a1 as f32);
            }
            if let Some(dst) = st.a2.get_mut(base..base + 2) {
                dst.fill(a2 as f32);
            }
            if let Some(dst) = st.a3.get_mut(base..base + 2) {
                dst.fill(a3 as f32);
            }
        }
        let [b0, b1, b2, b3] = io;
        kontra_dsp_core::simd::svf_4voice_lp2_block(&mut st, [b0, b1, b2, b3]);
        for (v, f) in filters.iter_mut().enumerate() {
            let base = v * 2;
            if let (Some(&[i1l, i1r]), Some(&[i2l, i2r])) =
                (st.ic1.get(base..base + 2), st.ic2.get(base..base + 2))
            {
                f.set_lp2_stage_state(stage, [i1l, i1r], [i2l, i2r]);
            }
        }
    }

    #[inline]
    fn apply_cascade_gain(&mut self, buf: &mut [[f32; 2]]) {
        if buf.is_empty() {
            return;
        }
        if self.state.iter().flatten().flatten().all(|&s| s == 0.0)
            && buf.iter().all(|fr| fr[0] == 0.0 && fr[1] == 0.0)
        {
            let comp = self.target_cascade_compensation();
            self.cascade_gain_ramp.snap(comp);
            (self.prev_g, self.prev_damping) = (self.g, self.shape.damping);
            return;
        }
        let comp = self.prepare_cascade_gain_ramp();
        (self.prev_g, self.prev_damping) = (self.g, self.shape.damping);
        let gain = f64::from(self.shape.gain);
        // In f64 up to the sample, in `run_n`'s order: a total gain past the
        // f32 range must not turn a quiet or silent sample into inf or NaN.
        let scale = |frame: &mut [f32; 2], total_gain: f64| {
            *frame = [
                (f64::from(frame[0]) * total_gain) as f32,
                (f64::from(frame[1]) * total_gain) as f32,
            ];
        };
        if self.cascade_gain_ramp.is_ramping() {
            for frame in buf.iter_mut() {
                scale(frame, self.cascade_gain_ramp.next_sample() * gain);
            }
        } else {
            let total_gain = comp * gain;
            if total_gain != 1.0 {
                for frame in buf.iter_mut() {
                    scale(frame, total_gain);
                }
            }
        }
    }

    /// Processes 4 eligible 1-stage LP2 or 2-stage LP4 filters in lockstep through
    /// 8-wide AVX2+FMA SIMD (`kontra_dsp_core::simd::svf_4voice_lp2_block`).
    /// For 2-stage LP4 batches, runs stage 0 then stage 1 back-to-back on the
    /// 4-voice stack buffers before applying per-voice output gain.
    ///
    /// Caller must ensure every filter satisfies [`Self::is_lp2_simd_eligible`].
    #[inline]
    pub fn process_4_lp2_batch(mut filters: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        if io.iter().all(|b| b.is_empty()) {
            return;
        }
        for (f, buf) in filters.iter_mut().zip(io.iter()) {
            f.snap_zero_state_silent_prefix(buf);
        }
        Self::run_4_lp_stage(&mut filters, &mut io, 0);
        if filters.iter().all(|f| f.shape.stages == 2) {
            Self::run_4_lp_stage(&mut filters, &mut io, 1);
        } else if filters.iter().any(|f| f.shape.stages == 2) {
            // Mixed LP2/LP4 fallback: finish stage 1 scalar on any LP4 voices.
            for (f, buf) in filters.iter_mut().zip(io.iter_mut()) {
                if f.shape.stages == 2 {
                    let g = f.g;
                    let k = f64::from(f.shape.damping[1]);
                    let a1 = 1.0 / (1.0 + g * (g + k));
                    let cs = [k, a1, g * a1, g * g * a1];
                    let mut ic1 = [f.state[1][0][0], f.state[1][1][0]];
                    let mut ic2 = [f.state[1][0][1], f.state[1][1][1]];
                    for frame in buf.iter_mut() {
                        let v = svf_stage(
                            Pass::Low,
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
            }
        }
        for (f, buf) in filters.iter_mut().zip(io.iter_mut()) {
            f.apply_cascade_gain(buf);
        }
    }

    /// Returns `true` when this filter is a 1-stage or 2-stage SVF in any
    /// [`Pass`] mode (`Low`, `High`, `Band`, `Notch`), eligible for 4-wide
    /// click-free AVX2+FMA batching via [`Self::process_4_full_batch`].
    #[must_use]
    #[inline]
    pub fn is_full_simd_eligible(&self) -> bool {
        self.ladder.is_none() && matches!(self.shape.stages, 1 | 2) && self.g > 0.0
    }

    #[inline]
    fn full_stage_coeffs(pass: Pass, g: f64, k: f32) -> [f32; 6] {
        let k64 = f64::from(k);
        let a1 = 1.0 / (1.0 + g * (g + k64));
        let a2 = g * a1;
        let a3 = g * a2;
        let (m0, m1, m2) = match pass {
            Pass::Low => (0.0, 0.0, 1.0),
            Pass::High => (1.0, -k, -1.0),
            Pass::Band => (0.0, 1.0, 0.0),
            Pass::Notch => (1.0, -k, 0.0),
        };
        [a1 as f32, a2 as f32, a3 as f32, m0, m1, m2]
    }

    #[inline]
    fn run_4_full_stage(filters: &mut [&mut Self; 4], io: &mut [&mut [[f32; 2]]; 4], stage: usize) {
        let mut st = kontra_dsp_core::simd::filter::Svf4FullState::default();
        for (v, f) in filters.iter().enumerate() {
            let (ic1, ic2, _, k) = f.lp2_stage_state_coeffs(stage);
            let prev_k = f.prev_damping.get(stage).copied().unwrap_or(k);
            let prev_g = if f.prev_g > 0.0 { f.prev_g } else { f.g };
            let cur_c = Self::full_stage_coeffs(f.shape.pass, prev_g, prev_k);
            let tgt_c = Self::full_stage_coeffs(f.shape.pass, f.g, k);
            let ramp = (prev_g - f.g).abs() > 1e-9 || prev_k != k;
            let base = v * 2;
            if let Some(dst) = st.ic1.get_mut(base..base + 2) {
                dst.copy_from_slice(&ic1);
            }
            if let Some(dst) = st.ic2.get_mut(base..base + 2) {
                dst.copy_from_slice(&ic2);
            }
            st.set_voice_raw(v, cur_c, tgt_c, ramp);
        }
        let [b0, b1, b2, b3] = io;
        kontra_dsp_core::simd::filter::svf_4voice_full_block::<false>(&mut st, [b0, b1, b2, b3]);
        for (v, f) in filters.iter_mut().enumerate() {
            let base = v * 2;
            if let (Some(&[i1l, i1r]), Some(&[i2l, i2r])) =
                (st.ic1.get(base..base + 2), st.ic2.get(base..base + 2))
            {
                f.set_lp2_stage_state(stage, [i1l, i1r], [i2l, i2r]);
            }
        }
    }

    /// Processes 4 eligible SVF filters across ANY [`Pass`] mode (`Low`, `High`,
    /// `Band`, `Notch`, 1-stage or 2-stage) in lockstep via 8-wide AVX2+FMA
    /// (`svf_4voice_full_block`) with click-free per-sample coefficient smoothing.
    #[inline]
    pub fn process_4_full_batch(mut filters: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        if io.iter().all(|b| b.is_empty()) {
            return;
        }
        for (f, buf) in filters.iter_mut().zip(io.iter()) {
            f.snap_zero_state_silent_prefix(buf);
        }
        Self::run_4_full_stage(&mut filters, &mut io, 0);
        if filters.iter().all(|f| f.shape.stages == 2) {
            Self::run_4_full_stage(&mut filters, &mut io, 1);
        } else if filters.iter().any(|f| f.shape.stages == 2) {
            for (f, buf) in filters.iter_mut().zip(io.iter_mut()) {
                if f.shape.stages == 2 {
                    let g = f.g;
                    let k = f64::from(f.shape.damping[1]);
                    let a1 = 1.0 / (1.0 + g * (g + k));
                    let cs = [k, a1, g * a1, g * g * a1];
                    let mut ic1 = [f.state[1][0][0], f.state[1][1][0]];
                    let mut ic2 = [f.state[1][0][1], f.state[1][1][1]];
                    for frame in buf.iter_mut() {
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
            }
        }
        for (f, buf) in filters.iter_mut().zip(io.iter_mut()) {
            f.apply_cascade_gain(buf);
        }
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
        let mut plain = Svf::new(stages);
        plain.set_cutoff(stages.hz, 48_000);
        assert!(!plain.retune(explicit, 48_000), "no spare box, no switch");
        let mut svf = Svf::new(stages);
        svf.set_cutoff(stages.hz, 48_000);
        svf.keep_spare();
        let boxed = svf.spare.as_deref().map(std::ptr::from_ref);
        for shape in [explicit, zero_delay, explicit, stages] {
            svf.reset();
            assert!(svf.retune(shape, 48_000));
            assert_eq!(play(&mut svf), fresh(shape), "{:?}", shape.ladder);
            let now = match &svf.ladder {
                Some(Kernel::Explicit(b)) => Some(std::ptr::from_ref(&**b)),
                _ => svf.spare.as_deref().map(std::ptr::from_ref),
            };
            assert_eq!(now, boxed, "the one box moves between ladder and spare");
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
    fn band_pass_cascade_gain_ramp_persists_across_split_calls() {
        let mut base = Svf::new(Shape {
            pass: Pass::Band,
            hz: 1000.0,
            stages: 2,
            ladder: None,
            damping: [1.0, 2.0, 1.0],
            gain: 1.0,
        });
        base.set_cutoff(1000.0, 48_000);
        let sine_frame = |i: usize| -> [f32; 2] {
            let v = (std::f64::consts::TAU * 1000.0 * i as f64 / 48_000.0).sin() as f32;
            [v, v]
        };
        let mut warmup: [[f32; 2]; 128] = std::array::from_fn(sine_frame);
        base.process(&mut warmup);

        base.set_damping([1.0, 0.5, 1.0]);
        let mut scalar_whole = base.clone();
        let mut scalar_split = base.clone();
        let mut batch_whole = [base.clone(), base.clone(), base.clone(), base.clone()];
        let mut batch_split = [base.clone(), base.clone(), base.clone(), base];

        let block: [[f32; 2]; CASCADE_GAIN_RAMP_SAMPLES] =
            std::array::from_fn(|i| sine_frame(128 + i));

        let mut sw_buf = block;
        scalar_whole.process(&mut sw_buf);

        let mut bw_buf = [block; 4];
        {
            let [f0, f1, f2, f3] = &mut batch_whole;
            let [b0, b1, b2, b3] = &mut bw_buf;
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }

        let mut ss_buf = block;
        let (ss_head, ss_tail) = ss_buf.split_at_mut(1);
        scalar_split.process(ss_head);

        let mut bs_buf = [block; 4];
        {
            let [f0, f1, f2, f3] = &mut batch_split;
            let [b0, b1, b2, b3] = &mut bs_buf;
            let (b0_head, _) = b0.split_at_mut(1);
            let (b1_head, _) = b1.split_at_mut(1);
            let (b2_head, _) = b2.split_at_mut(1);
            let (b3_head, _) = b3.split_at_mut(1);
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0_head, b1_head, b2_head, b3_head]);
        }

        assert_eq!(
            scalar_split.cascade_gain_ramp.rem,
            CASCADE_GAIN_RAMP_SAMPLES - 1
        );
        assert_eq!(
            batch_split[0].cascade_gain_ramp.rem,
            CASCADE_GAIN_RAMP_SAMPLES - 1
        );
        assert!(
            (scalar_split.cascade_gain_ramp.cur - batch_split[0].cascade_gain_ramp.cur).abs()
                <= 1e-12
        );

        scalar_split.process(ss_tail);
        {
            let [f0, f1, f2, f3] = &mut batch_split;
            let [b0, b1, b2, b3] = &mut bs_buf;
            let (_, b0_tail) = b0.split_at_mut(1);
            let (_, b1_tail) = b1.split_at_mut(1);
            let (_, b2_tail) = b2.split_at_mut(1);
            let (_, b3_tail) = b3.split_at_mut(1);
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0_tail, b1_tail, b2_tail, b3_tail]);
        }

        let target_gain = scalar_whole.target_cascade_compensation();
        for (name, ramp) in [
            ("scalar_whole", &scalar_whole.cascade_gain_ramp),
            ("scalar_split", &scalar_split.cascade_gain_ramp),
            ("batch_whole", &batch_whole[0].cascade_gain_ramp),
            ("batch_split", &batch_split[0].cascade_gain_ramp),
        ] {
            assert_eq!(ramp.rem, 0, "{name} rem");
            assert!(
                (ramp.cur - target_gain).abs() <= 1e-12,
                "{name} cur {} != {target_gain}",
                ramp.cur
            );
        }

        let whole_err = sw_buf
            .iter()
            .zip(bw_buf[0].iter())
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(whole_err < 1e-5, "64-frame scalar/batch diff {whole_err:e}");

        let split_err = ss_buf
            .iter()
            .zip(bs_buf[0].iter())
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(
            split_err < 1e-5,
            "1+63 split scalar/batch diff {split_err:e}"
        );
    }

    #[test]
    fn band_pass_cascade_gain_snaps_across_short_silence() {
        let mut base = Svf::new(Shape {
            pass: Pass::Band,
            hz: 1000.0,
            stages: 2,
            ladder: None,
            damping: [1.0, 2.0, 1.0],
            gain: 1.0,
        });
        base.set_cutoff(1000.0, 48_000);
        base.set_damping([1.0, 0.5, 1.0]);

        let mut scalar = base.clone();
        let mut batched = [base.clone(), base.clone(), base.clone(), base];

        let mut silent_scalar = [[0.0f32; 2]; 16];
        scalar.process(&mut silent_scalar);
        let mut silent_batch = [[[0.0f32; 2]; 16]; 4];
        {
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut silent_batch;
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }

        let target_gain = scalar.target_cascade_compensation();
        assert_eq!(scalar.cascade_gain_ramp.rem, 0);
        assert_eq!(batched[0].cascade_gain_ramp.rem, 0);
        assert!((scalar.cascade_gain_ramp.cur - target_gain).abs() <= 1e-12);
        assert!((batched[0].cascade_gain_ramp.cur - target_gain).abs() <= 1e-12);

        let active: [[f32; 2]; 64] = std::array::from_fn(|i| {
            let v = (std::f64::consts::TAU * 1000.0 * i as f64 / 48_000.0).sin() as f32;
            [v, v]
        });
        let mut active_scalar = active;
        scalar.process(&mut active_scalar);
        let mut active_batch = [active; 4];
        {
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut active_batch;
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }

        let err = active_scalar
            .iter()
            .zip(active_batch[0].iter())
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err < 1e-5, "post-silence scalar/batch diff {err:e}");
    }

    #[test]
    fn process_4_full_batch_zero_frames_leaves_cascade_ramp_unchanged() {
        let mut base = Svf::new(Shape {
            pass: Pass::Band,
            hz: 1000.0,
            stages: 2,
            ladder: None,
            damping: [1.0, 2.0, 1.0],
            gain: 1.0,
        });
        base.set_cutoff(1000.0, 48_000);
        base.set_damping([1.0, 0.5, 1.0]);

        let expected_ramp = base.cascade_gain_ramp;
        let expected_prev_damping = base.prev_damping;

        let mut scalar = base.clone();
        scalar.process(&mut []);
        assert_eq!(scalar.cascade_gain_ramp, expected_ramp);
        assert_eq!(scalar.prev_damping, expected_prev_damping);

        let mut batched = [base.clone(), base.clone(), base.clone(), base];
        {
            let [f0, f1, f2, f3] = &mut batched;
            Svf::process_4_full_batch([f0, f1, f2, f3], [&mut [], &mut [], &mut [], &mut []]);
        }
        for (i, f) in batched.iter().enumerate() {
            assert_eq!(
                f.cascade_gain_ramp, expected_ramp,
                "voice {i} ramp changed on empty batch"
            );
            assert_eq!(
                f.prev_damping, expected_prev_damping,
                "voice {i} prev_damping changed on empty batch"
            );
        }

        // Mixed: voice 0 has zero frames while voices 1..4 receive nonempty silent frames.
        let mut silent_1 = [[0.0f32; 2]; 4];
        let mut silent_2 = [[0.0f32; 2]; 4];
        let mut silent_3 = [[0.0f32; 2]; 4];
        {
            let [f0, f1, f2, f3] = &mut batched;
            Svf::process_4_full_batch(
                [f0, f1, f2, f3],
                [&mut [], &mut silent_1, &mut silent_2, &mut silent_3],
            );
        }
        assert_eq!(batched[0].cascade_gain_ramp, expected_ramp);
        assert_eq!(batched[0].prev_damping, expected_prev_damping);
        let target_gain = batched[1].target_cascade_compensation();
        for (i, f) in batched.iter().enumerate().skip(1) {
            assert_eq!(f.cascade_gain_ramp.rem, 0, "voice {i} should snap");
            assert!(
                (f.cascade_gain_ramp.cur - target_gain).abs() <= 1e-12,
                "voice {i} cur {} != {target_gain}",
                f.cascade_gain_ramp.cur
            );
        }

        // Mid-ramp: a zero-frame call must not advance or reset an active ramp.
        let mut active = [[[0.25f32, -0.25]; 8]; 4];
        {
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut active;
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }
        let mid_ramp = batched[0].cascade_gain_ramp;
        assert!(mid_ramp.is_ramping());
        {
            let [f0, f1, f2, f3] = &mut batched;
            Svf::process_4_full_batch([f0, f1, f2, f3], [&mut [], &mut [], &mut [], &mut []]);
        }
        assert_eq!(batched[0].cascade_gain_ramp, mid_ramp);
    }

    #[test]
    fn configured_gain_change_applies_immediately_across_all_runners() {
        let shape_on = Shape {
            pass: Pass::Low,
            hz: 1000.0,
            stages: 2,
            ladder: None,
            damping: [1.0, 1.2, 1.0],
            gain: 1.0,
        };
        let mut scalar = Svf::new(shape_on);
        scalar.set_cutoff(1000.0, 48_000);
        let warmup = [[0.5f32, -0.25]; 16];
        let mut w_s = warmup;
        scalar.process(&mut w_s);

        let mut lp2_batch = [
            scalar.clone(),
            scalar.clone(),
            scalar.clone(),
            scalar.clone(),
        ];
        let mut full_batch = lp2_batch.clone();

        let shape_off = Shape {
            gain: 0.0,
            ..shape_on
        };
        assert!(scalar.retune(shape_off, 48_000));
        for f in lp2_batch.iter_mut().chain(full_batch.iter_mut()) {
            assert!(f.retune(shape_off, 48_000));
        }

        let mut s_out = [[0.4f32, -0.3]; 16];
        let mut l_out = [s_out; 4];
        let mut f_out = [s_out; 4];

        scalar.process(&mut s_out);
        {
            let [f0, f1, f2, f3] = &mut lp2_batch;
            let [b0, b1, b2, b3] = &mut l_out;
            Svf::process_4_lp2_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }
        {
            let [f0, f1, f2, f3] = &mut full_batch;
            let [b0, b1, b2, b3] = &mut f_out;
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }

        assert_eq!(scalar.cascade_gain_ramp.rem, 0);
        assert_eq!(lp2_batch[0].cascade_gain_ramp.rem, 0);
        assert_eq!(full_batch[0].cascade_gain_ramp.rem, 0);
        assert_eq!(s_out, [[0.0f32; 2]; 16]);
        assert_eq!(l_out[0], [[0.0f32; 2]; 16]);
        assert_eq!(f_out[0], [[0.0f32; 2]; 16]);
    }

    #[test]
    fn lp2_batch_ramps_cascade_compensation_after_band_to_low_retune() {
        let band_shape = Shape {
            pass: Pass::Band,
            hz: 1000.0,
            stages: 2,
            ladder: None,
            damping: [1.0, 0.5, 1.0],
            gain: 0.75,
        };
        let mut scalar = Svf::new(band_shape);
        scalar.set_cutoff(1000.0, 48_000);
        let mut warmup = [[0.3f32, -0.2]; 32];
        scalar.process(&mut warmup);

        let mut lp2_batch = [
            scalar.clone(),
            scalar.clone(),
            scalar.clone(),
            scalar.clone(),
        ];

        let low_shape = Shape {
            pass: Pass::Low,
            ..band_shape
        };
        assert!(scalar.retune(low_shape, 48_000));
        for f in &mut lp2_batch {
            assert!(f.retune(low_shape, 48_000));
            assert!(f.is_lp2_simd_eligible());
        }

        let input: [[f32; 2]; 64] = std::array::from_fn(|i| {
            let v = (std::f64::consts::TAU * 500.0 * i as f64 / 48_000.0).sin() as f32;
            [v, -0.5 * v]
        });
        let mut s_out = input;
        let mut b_out = [input; 4];

        scalar.process(&mut s_out);
        {
            let [f0, f1, f2, f3] = &mut lp2_batch;
            let [b0, b1, b2, b3] = &mut b_out;
            Svf::process_4_lp2_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        }

        assert_eq!(scalar.cascade_gain_ramp.rem, 0);
        assert_eq!(lp2_batch[0].cascade_gain_ramp.rem, 0);
        assert!((scalar.cascade_gain_ramp.cur - 1.0).abs() <= 1e-12);
        assert!((lp2_batch[0].cascade_gain_ramp.cur - 1.0).abs() <= 1e-12);

        let diff = s_out
            .iter()
            .zip(b_out[0].iter())
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(diff < 1e-5, "band->low scalar/lp2_batch diff {diff:e}");
    }

    #[test]
    fn zero_state_silent_prefix_matches_split_and_preserves_active_ramp() {
        let mut base = Svf::new(Shape {
            pass: Pass::Band,
            hz: 1000.0,
            stages: 2,
            ladder: None,
            damping: [1.0, 2.0, 1.0],
            gain: 1.0,
        });
        base.set_cutoff(1000.0, 48_000);
        base.set_damping([1.0, 0.5, 1.0]);

        let input = [[0.0f32, 0.0], [1.0, 1.0]];

        // Whole 2-frame call vs 1+1 split across scalar and full batch.
        let mut s_whole = base.clone();
        let mut s_split = base.clone();
        let mut b_whole = [base.clone(), base.clone(), base.clone(), base.clone()];
        let mut b_split = [base.clone(), base.clone(), base.clone(), base.clone()];

        let mut sw = input;
        s_whole.process(&mut sw);

        let mut ss_0 = [input[0]];
        let mut ss_1 = [input[1]];
        s_split.process(&mut ss_0);
        s_split.process(&mut ss_1);

        let mut bw = [input; 4];
        {
            let [f0, f1, f2, f3] = &mut b_whole;
            let [i0, i1, i2, i3] = &mut bw;
            Svf::process_4_full_batch([f0, f1, f2, f3], [i0, i1, i2, i3]);
        }

        let mut bs_0 = [[input[0]]; 4];
        let mut bs_1 = [[input[1]]; 4];
        {
            let [f0, f1, f2, f3] = &mut b_split;
            let [i0, i1, i2, i3] = &mut bs_0;
            Svf::process_4_full_batch([f0, f1, f2, f3], [i0, i1, i2, i3]);
        }
        {
            let [f0, f1, f2, f3] = &mut b_split;
            let [i0, i1, i2, i3] = &mut bs_1;
            Svf::process_4_full_batch([f0, f1, f2, f3], [i0, i1, i2, i3]);
        }

        assert_eq!(sw[0], [0.0, 0.0]);
        assert_eq!(bw[0][0], [0.0, 0.0]);
        assert!((sw[1][0] - ss_1[0][0]).abs() < 1e-6);
        assert!((bw[0][1][0] - bs_1[0][0][0]).abs() < 1e-6);
        assert!((sw[1][0] - bw[0][1][0]).abs() < 1e-6);
        assert_eq!(s_whole.cascade_gain_ramp.rem, 0);
        assert_eq!(b_whole[0].cascade_gain_ramp.rem, 0);
        assert!((s_whole.cascade_gain_ramp.cur - 0.5).abs() <= 1e-12);

        // Active input starting at frame 0 (no silent prefix) preserves the 64-sample ramp.
        let mut s_active = base.clone();
        let mut b_active = [base.clone(), base.clone(), base.clone(), base];
        let mut sa = [[1.0f32, 1.0]];
        let mut ba = [[[1.0f32, 1.0]]; 4];
        s_active.process(&mut sa);
        {
            let [f0, f1, f2, f3] = &mut b_active;
            let [i0, i1, i2, i3] = &mut ba;
            Svf::process_4_full_batch([f0, f1, f2, f3], [i0, i1, i2, i3]);
        }
        assert_eq!(
            s_active.cascade_gain_ramp.rem,
            CASCADE_GAIN_RAMP_SAMPLES - 1
        );
        assert_eq!(
            b_active[0].cascade_gain_ramp.rem,
            CASCADE_GAIN_RAMP_SAMPLES - 1
        );
        assert!((sa[0][0] - ba[0][0][0]).abs() < 1e-6);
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

    /// A band cascade whose compensation times gain passes the f32 range
    /// still plays finite in batches, ramping or not, as the scalar runner does.
    #[test]
    fn a_batched_band_cascade_gain_past_the_f32_range_stays_finite() {
        let shape = Shape {
            damping: [1.0, 1e34, 1.0],
            gain: 1e6,
            ..shape(Pass::Band, 2)
        };
        let mut base = Svf::new(shape);
        base.set_cutoff(shape.hz, 48_000);
        assert!(base.target_cascade_compensation() * 1e6 > f64::from(f32::MAX));
        let input: [[f32; 2]; 256] = std::array::from_fn(|n| {
            let v = (std::f64::consts::TAU * 1000.0 * n as f64 / 48_000.0).sin() as f32;
            [v, -0.5 * v]
        });
        let mut scalar = base.clone();
        let mut batched = [base.clone(), base.clone(), base.clone(), base];
        for damping in [[1.0, 1e34, 1.0], [1.0, 3e34, 1.0]] {
            scalar.set_damping(damping);
            batched.iter_mut().for_each(|f| f.set_damping(damping));
            let mut s_buf = input;
            scalar.process(&mut s_buf);
            let mut b_bufs = [input; 4];
            let [f0, f1, f2, f3] = &mut batched;
            let [b0, b1, b2, b3] = &mut b_bufs;
            Svf::process_4_full_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
            let peak = s_buf.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
            for buf in &b_bufs {
                assert!(buf.iter().flatten().all(|v| v.is_finite()), "{damping:?}");
                let worst = s_buf
                    .iter()
                    .flatten()
                    .zip(buf.iter().flatten())
                    .fold(0.0f32, |m, (s, b)| m.max((s - b).abs()));
                assert!(worst <= 1e-4 * peak, "{damping:?}: {worst:e} of {peak:e}");
            }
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
}

kontra_dsp_core::impl_dsp_core!(PassBank, Wah, Svf, SpectralMorph);
