//! A compressor: peak level in dB (of the input, or of its own output for a
//! feedback design), a soft-knee static curve, attack and release on the
//! gain reduction, make-up and a dry mix.

use kontra_dsp_core::math::{db_to_gain_f32, gain_to_db_f32};

use crate::{gain, pole};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub threshold_db: f32,
    /// Input dB over the threshold per output dB over it; infinite limits.
    pub ratio: f32,
    /// Width of the soft knee around the threshold; 0 is a hard knee.
    pub knee_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
    /// Both channels follow the louder one.
    pub link: bool,
    /// 0..=1: the compressed share of the output, the rest is the input.
    pub mix: f32,
    pub detector: Detector,
    /// A one-pole high-pass on what the detector reads (not on the audio),
    /// its corner in Hz.
    pub sidechain_hz: Option<f32>,
}

/// What the level detector reads and how gain reduction is computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detector {
    /// The input (feed-forward peak with soft knee).
    Input,
    /// The input at the gain it last got (feedback).
    Output,
    /// Triggered hold with fixed depth and release recovery.
    Trigger,
    /// 8-segment piecewise linear transfer curve, 2-state attack recurrence,
    /// decaying peak hold, and signed-mean stereo link.
    Enhanced,
    /// Bus VCA hybrid RMS/peak detector with `ln(0.8)` time constants,
    /// signed-mean stereo link, 2 dB soft knee, and optional dual-stage
    /// program-dependent auto-release.
    Bus { auto_release: bool },
    /// Feed-forward 32-frame lookahead peak window (33-frame max), 12 dB
    /// quadratic soft knee, instant-attack / halving-time release follower,
    /// and 2nd-order critically-damped RBJ low-pass envelope smoother.
    Lookahead,
}

/// Bus-compressor one-pole decay coefficient `min(1, exp(ln(0.8) / (ms * 0.001 * rate)))`.
#[must_use]
pub fn bus_coeff(ms: f32, rate: u32) -> f32 {
    let denom = f64::from(ms.max(1e-4)) * 0.001 * f64::from(rate.max(1));
    (0.8_f64.ln() / denom).exp().min(1.0) as f32
}

#[inline]
fn finite_or(v: f32, min: f32, fallback: f32) -> f32 {
    if v.is_finite() { v.max(min) } else { fallback }
}

#[inline(always)]
fn apply_wet(frame: &mut [f32; 2], [gl, gr]: [f32; 2], makeup: f32, mix: f32, dry: f32) {
    let [l, r] = *frame;
    let (wl, wr) = (l * gl * makeup, r * gr * makeup);
    *frame = if mix >= 1.0_f32 {
        [wl, wr]
    } else {
        [l * dry + wl * mix, r * dry + wr * mix]
    };
}

/// 8-segment piecewise linear transfer curve (`(upper_bound, slope, intercept)`).
const ENHANCED_CURVE: [(f32, f32, f32); 8] = [
    (0.5, 0.46, 0.0),
    (1.207, 0.381_895, 0.039_052_4),
    (2.207, 0.34, 0.089_62),
    (3.621, 0.297_03, 0.184_456),
    (5.621, 0.26, 0.318_54),
    (8.449, 0.233_38, 0.468_168),
    (12.449, 0.215, 0.623_465),
    (f32::INFINITY, 0.198_195, 0.832_671),
];

#[derive(Clone, Copy, Debug, Default)]
struct EnhancedState {
    v: f32,
    y: f32,
    hold: f32,
}

impl EnhancedState {
    #[inline]
    fn step(&mut self, abs_sample: f32, thr: f32, excess_scale: f32, k: f32, rel: f32) -> f32 {
        let excess = (abs_sample - thr).max(0.0_f32);
        let curve = if excess > 0.0_f32 {
            let scaled = excess * excess_scale;
            ENHANCED_CURVE
                .iter()
                .find(|&&(upper, _, _)| scaled <= upper)
                .map_or(0.0, |&(_, slope, intercept)| slope * scaled + intercept)
        } else {
            0.0_f32
        };
        self.v += (curve - (1.8_f32 * self.v + self.y)) * k;
        self.y += self.v * k + 1e-12_f32;
        self.hold = (self.hold * rel).max(self.y);
        1.0_f32 / (1.0_f32 + self.hold)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct BusState {
    rms_sq: f32,
    env_db: f32,
    slow_db: f32,
}

const LOOKAHEAD_FRAMES: usize = 32;

#[derive(Clone, Copy, Debug)]
struct LookaheadState {
    delay: [[f32; 2]; LOOKAHEAD_FRAMES],
    peak_win: [f32; LOOKAHEAD_FRAMES],
    pos: usize,
    env_db: f32,
    lpf_x: [f32; 2],
    lpf_y: [f32; 2],
    rel_coeff: f32,
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Default for LookaheadState {
    fn default() -> Self {
        Self {
            delay: [[0.0; 2]; LOOKAHEAD_FRAMES],
            peak_win: [0.0; LOOKAHEAD_FRAMES],
            pos: 0,
            env_db: 0.0,
            lpf_x: [0.0; 2],
            lpf_y: [0.0; 2],
            rel_coeff: 0.0,
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }
}

impl LookaheadState {
    fn configure(&mut self, attack_ms: f32, release_ms: f32, rate: f32) {
        let att_ms = finite_or(attack_ms, 0.1, 1.0).clamp(0.1, 10.0);
        let rel_ms = finite_or(release_ms, 10.0, 100.0).clamp(10.0, 1000.0);
        let rel_frames = (rel_ms * 0.001 * rate).max(1.0);
        self.rel_coeff = std::f32::consts::LN_2 / rel_frames;

        // 2nd-order RBJ low-pass at fc = 1000 / att_ms Hz with damping 0.91
        // (slightly overdamped for click-free, overshoot-free gain smoothing).
        let fc = (1000.0 / att_ms).clamp(10.0, 0.45 * rate);
        let w0 = std::f32::consts::TAU * fc / rate;
        let (s, c) = w0.sin_cos();
        let alpha = s * 0.91;
        let inv_a0 = 1.0 / (1.0 + alpha);
        let b1 = (1.0 - c) * inv_a0;
        self.b0 = 0.5 * b1;
        self.b1 = b1;
        self.b2 = 0.5 * b1;
        self.a1 = -2.0 * c * inv_a0;
        self.a2 = (1.0 - alpha) * inv_a0;
    }

    fn reset(&mut self) {
        self.delay = [[0.0; 2]; LOOKAHEAD_FRAMES];
        self.peak_win = [0.0; LOOKAHEAD_FRAMES];
        self.pos = 0;
        self.env_db = 0.0;
        self.lpf_x = [0.0; 2];
        self.lpf_y = [0.0; 2];
    }
}

#[derive(Clone, Debug)]
pub struct Compressor {
    s: Settings,
    rate: u32,
    attack: f32,
    release: f32,
    makeup: f32,
    reduction: [f32; 2],
    hold: [f32; 2],
    envelope: [f32; 2],
    threshold: f32,
    depth: f32,
    enh_excess_scale: f32,
    enh_attack_k: f32,
    enh_release_mul: f32,
    enh: [EnhancedState; 2],
    bus_attack: f32,
    bus_release: f32,
    /// `[rms, auto_fast_rel, auto_slow_att, auto_slow_rel]`.
    bus_fixed: [f32; 4],
    bus: [BusState; 2],
    /// Heap-allocated only when constructed with [`Detector::Lookahead`] so
    /// per-voice compressors stay compact inside `voice_rack::Kind` with zero
    /// note-on heap allocation.
    lookahead: Option<Box<LookaheadState>>,
    key: f32,
    keyed: [[f32; 2]; 2],
}

impl Compressor {
    fn bus_fixed_for(rate: u32) -> [f32; 4] {
        [2.5, 25.0, 80.0, 280.0].map(|ms| bus_coeff(ms, rate))
    }

    #[must_use]
    pub fn new(s: Settings, rate: u32) -> Self {
        let rate = rate.max(1);
        let mut c = Self {
            s,
            rate,
            attack: 1.0,
            release: 1.0,
            makeup: 1.0,
            reduction: [0.0; 2],
            hold: [0.0; 2],
            envelope: [0.0; 2],
            threshold: 1.0,
            depth: 1.0,
            enh_excess_scale: 0.0,
            enh_attack_k: 0.0,
            enh_release_mul: 1.0,
            enh: [EnhancedState::default(); 2],
            bus_attack: 0.0,
            bus_release: 0.0,
            bus_fixed: Self::bus_fixed_for(rate),
            bus: [BusState::default(); 2],
            lookahead: (s.detector == Detector::Lookahead)
                .then(|| Box::new(LookaheadState::default())),
            key: 0.0,
            keyed: [[0.0; 2]; 2],
        };
        c.configure(s, rate);
        c
    }

    /// Changes the settings while it plays; the reduction carries over.
    pub fn set(&mut self, s: Settings, rate: u32) {
        if self.rate == rate.max(1) && self.s == s {
            return;
        }
        self.configure(s, rate);
    }

    fn configure(&mut self, s: Settings, rate: u32) {
        let rate_u32 = rate.max(1);
        let rate = rate_u32 as f32;
        if self.rate != rate_u32 {
            self.rate = rate_u32;
            self.bus_fixed = Self::bus_fixed_for(rate_u32);
        }
        if matches!(s.detector, Detector::Bus { auto_release: b } if !matches!(self.s.detector, Detector::Bus { auto_release: a } if a == b))
        {
            for d in &mut self.bus {
                d.slow_db = 0.0;
            }
        }
        use kontra_dsp_core::finite_clamp as fc;
        let mut s = s;
        s.threshold_db = fc(s.threshold_db, -96.0, 24.0, 0.0);
        s.ratio = if s.ratio.is_nan() {
            1.0
        } else if s.ratio.is_infinite() {
            if s.ratio.is_sign_positive() {
                f32::INFINITY
            } else {
                1.0
            }
        } else {
            s.ratio.max(1.0)
        };
        s.knee_db = fc(s.knee_db, 0.0, 48.0, 0.0);
        s.makeup_db = fc(s.makeup_db, -48.0, 48.0, 0.0);
        s.attack_ms = fc(s.attack_ms, 0.0, 5_000.0, 10.0);
        s.release_ms = fc(s.release_ms, 0.0, 10_000.0, 100.0);
        s.mix = fc(s.mix, 0.0, 1.0, 1.0);
        s.sidechain_hz = s.sidechain_hz.filter(|z| z.is_finite() && *z > 0.0);
        self.s = s;
        self.attack = pole(s.attack_ms, rate);
        self.release = pole(s.release_ms, rate);
        self.makeup = gain(s.makeup_db);
        self.threshold = gain(s.threshold_db);
        self.depth = gain(s.threshold_db * (1.0 - 1.0 / s.ratio.max(1.0)));
        self.key = s
            .sidechain_hz
            .filter(|&hz| hz > 0.0)
            .map_or(0.0, |hz| (-std::f32::consts::TAU * hz / rate).exp());

        if s.detector == Detector::Enhanced {
            let saved_ratio = (1.0_f32 / s.ratio.max(1.0)).clamp(0.0, 1.0);
            let ratio_scale = if saved_ratio < 0.04_f32 {
                5.0_f32
            } else {
                1.0_f32 / (saved_ratio + 0.13_f32) - 0.884_f32
            };
            let attack_ms = finite_or(s.attack_ms, 1.0, 1.0);
            let release_ms = finite_or(s.release_ms, 0.0, 100.0);
            let attack_mult =
                (1.0_f64 + 0.289_529_450_721_538_1_f64 * f64::from(attack_ms).ln()) as f32;
            self.enh_excess_scale = (ratio_scale / self.threshold.max(0.0004_f32)) * attack_mult;
            self.enh_attack_k = 2513.2_f32 / (rate * attack_ms);
            self.enh_release_mul = if release_ms < 50.0_f32 {
                1.0_f32 - 35.566_f32 / rate
            } else {
                1.0_f32 - 1778.3_f32 / (rate * release_ms)
            }
            .clamp(0.0_f32, 1.0_f32);
        } else if matches!(s.detector, Detector::Bus { .. }) {
            self.bus_attack = bus_coeff(finite_or(s.attack_ms, 0.05, 10.0), rate_u32);
            self.bus_release = bus_coeff(finite_or(s.release_ms, 1.0, 100.0), rate_u32);
        } else if s.detector == Detector::Lookahead
            && let Some(la) = self.lookahead.as_mut()
        {
            la.configure(s.attack_ms, s.release_ms, rate);
        }
    }

    /// Compresses `io` in place using `io` as the detector signal.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        self.process_inner(io, None);
    }

    /// Compresses `io` in place using an external sidechain `key` signal for
    /// level detection (falls back to `io` past `key.len()`).
    pub fn process_sidechain(&mut self, io: &mut [[f32; 2]], key: &[[f32; 2]]) {
        self.process_inner(io, Some(key));
    }

    #[inline(always)]
    fn detect_frame(
        &mut self,
        frame: [f32; 2],
        sc: Option<&[[f32; 2]]>,
        i: usize,
        has_hp: bool,
    ) -> [f32; 2] {
        let det_in = sc.and_then(|k| k.get(i).copied()).unwrap_or(frame);
        if has_hp {
            self.highpass(det_in)
        } else {
            det_in
        }
    }

    fn process_inner(&mut self, io: &mut [[f32; 2]], sidechain: Option<&[[f32; 2]]>) {
        if io.is_empty() {
            return;
        }
        match self.s.detector {
            Detector::Trigger => return self.trigger_inner(io, sidechain),
            Detector::Enhanced => return self.enhanced_inner(io, sidechain),
            Detector::Bus { auto_release } => return self.bus_inner(io, sidechain, auto_release),
            Detector::Lookahead => {
                if self.lookahead.is_some() {
                    return self.lookahead_inner(io, sidechain);
                }
            }
            Detector::Input | Detector::Output => {}
        }
        if self.reduction == [0.0; 2]
            && self.keyed == [[0.0; 2]; 2]
            && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0)
            && sidechain.is_none_or(|sc| sc.iter().all(|f| f[0] == 0.0 && f[1] == 0.0))
        {
            return;
        }
        let mix = self.s.mix.clamp(0.0, 1.0);
        let (dry, wet_makeup) = (1.0 - mix, mix * self.makeup);
        let slope = 1.0 - 1.0 / self.s.ratio.max(1.0);
        let w = self.s.knee_db.max(0.0);
        let (half_w, inv_2w) = (0.5 * w, if w > 0.0 { 0.5 / w } else { 0.0 });
        let thresh_db = self.s.threshold_db;
        let lin_knee_lo = db_to_gain_f32(thresh_db - half_w);
        let (attack, release, has_hp) = (self.attack, self.release, self.key != 0.0);
        let is_fb = self.s.detector == Detector::Output && sidechain.is_none();

        let target_red = |level: f32| -> f32 {
            if level <= lin_knee_lo {
                return 0.0;
            }
            let over = gain_to_db_f32(level.max(1e-9)) - thresh_db;
            let into = if over <= -half_w {
                0.0
            } else if over < half_w {
                let t = over + half_w;
                t * t * inv_2w
            } else {
                over
            };
            into * slope
        };

        // Fast path: stereo-linked feed-forward without external sidechain.
        if self.s.link && !is_fb && sidechain.is_none() && self.reduction[0] == self.reduction[1] {
            let mut red = self.reduction[0];
            kontra_dsp_core::simd::compressor_ff_linked_block(
                io,
                &mut red,
                &mut self.keyed,
                self.key,
                lin_knee_lo,
                thresh_db,
                half_w,
                inv_2w,
                slope,
                attack,
                release,
                dry,
                wet_makeup,
            );
            self.reduction = [red, red];
            return;
        }

        // A linked detector with equal history has one recurrence. In
        // feedback mode the last output gain is the next detector gain.
        // Keep independent histories when a link change left them unequal.
        if self.s.link && self.reduction[0] == self.reduction[1] {
            let mut red = self.reduction[0];
            let mut previous = if is_fb && red != 0.0 {
                db_to_gain_f32(-red)
            } else {
                1.0
            };
            for (i, frame) in io.iter_mut().enumerate() {
                let [a, b] = self.detect_frame(*frame, sidechain, i, has_hp);
                let level = (a * previous).abs().max((b * previous).abs());
                let target = target_red(level);
                red += (target - red) * if target > red { attack } else { release };
                if red < 1e-6 {
                    red = 0.0;
                }
                let gr = if red == 0.0 {
                    1.0
                } else {
                    db_to_gain_f32(-red)
                };
                if is_fb {
                    previous = gr;
                }
                let g = dry + wet_makeup * gr;
                frame[0] *= g;
                frame[1] *= g;
            }
            self.reduction = [red; 2];
            return;
        }

        for (i, frame) in io.iter_mut().enumerate() {
            let key = self.detect_frame(*frame, sidechain, i, has_hp);
            let [l, r] = if is_fb {
                let ([a, b], [ra, rb]) = (key, self.reduction);
                [
                    (a * if ra == 0.0 { 1.0 } else { db_to_gain_f32(-ra) }).abs(),
                    (b * if rb == 0.0 { 1.0 } else { db_to_gain_f32(-rb) }).abs(),
                ]
            } else {
                [key[0].abs(), key[1].abs()]
            };
            let levels = if self.s.link { [l.max(r); 2] } else { [l, r] };
            for ((x, level), reduction) in frame.iter_mut().zip(levels).zip(&mut self.reduction) {
                let target = target_red(level);
                *reduction +=
                    (target - *reduction) * if target > *reduction { attack } else { release };
                if *reduction < 1e-6 {
                    *reduction = 0.0;
                }
                let gr = if *reduction == 0.0 {
                    1.0
                } else {
                    db_to_gain_f32(-*reduction)
                };
                *x *= dry + wet_makeup * gr;
            }
        }
    }

    /// What the detector reads of `frame`: [`Settings::sidechain_hz`]'s
    /// high-pass, `y = (1 + p)/2·(x − x₁) + p·y₁`.
    fn highpass(&mut self, frame: [f32; 2]) -> [f32; 2] {
        if self.key == 0.0 {
            return frame;
        }
        let p = self.key;
        let mut out = frame;
        for (x, [x1, y1]) in out.iter_mut().zip(&mut self.keyed) {
            let y = 0.5 * (1.0 + p) * (*x - *x1) + p * *y1;
            *y1 = if y.abs() < 1e-20 { 0.0 } else { y };
            *x1 = *x;
            *x = *y1;
        }
        out
    }

    fn trigger_inner(&mut self, io: &mut [[f32; 2]], sidechain: Option<&[[f32; 2]]>) {
        let mix = self.s.mix.clamp(0.0, 1.0);
        let (rise, fall) = (1.0 - self.attack, 1.0 - self.release);
        for (i, frame) in io.iter_mut().enumerate() {
            let [l, r] = self.detect_frame(*frame, sidechain, i, true);
            let levels = if self.s.link {
                [((l + r) * 0.5).abs(); 2]
            } else {
                [l.abs(), r.abs()]
            };
            let states = self.hold.iter_mut().zip(&mut self.envelope);
            for ((x, level), (hold, env)) in frame.iter_mut().zip(levels).zip(states) {
                let v = if level <= self.threshold || *hold >= REARM {
                    *hold *= fall;
                    *hold
                } else {
                    *hold = 1.0;
                    1.0
                };
                *env = if v <= *env {
                    v
                } else {
                    (1.0 - (1.0 - *env) * rise).min(v)
                };
                if v < CATCH.0 && (*env + 1.0) / (v + 1.0) < REARM {
                    *hold = *env * CATCH.1 + (CATCH.1 - 1.0);
                }
                let wet = *x * (1.0 - (1.0 - self.depth) * *env) * self.makeup;
                *x += (wet - *x) * mix;
            }
        }
        for (reduction, env) in self.reduction.iter_mut().zip(self.envelope) {
            *reduction = -20.0 * (1.0 - (1.0 - self.depth) * env).max(1e-9).log10();
        }
    }

    fn enhanced_inner(&mut self, io: &mut [[f32; 2]], sidechain: Option<&[[f32; 2]]>) {
        let mix = self.s.mix.clamp(0.0, 1.0);
        let (dry, makeup) = (1.0 - mix, self.makeup);
        let (thr, scale, k, rel) = (
            self.threshold,
            self.enh_excess_scale,
            self.enh_attack_k,
            self.enh_release_mul,
        );
        let (link, has_hp) = (self.s.link, self.key != 0.0);
        let mut last_g = [1.0_f32; 2];
        for (i, frame) in io.iter_mut().enumerate() {
            let [kl, kr] = self.detect_frame(*frame, sidechain, i, has_hp);
            last_g = if link {
                [self.enh[0].step((0.5_f32 * (kl + kr)).abs(), thr, scale, k, rel); 2]
            } else {
                [
                    self.enh[0].step(kl.abs(), thr, scale, k, rel),
                    self.enh[1].step(kr.abs(), thr, scale, k, rel),
                ]
            };
            apply_wet(frame, last_g, makeup, mix, dry);
        }
        self.reduction = last_g.map(|g| -gain_to_db_f32(g.max(1e-9)).min(0.0));
    }

    fn bus_inner(
        &mut self,
        io: &mut [[f32; 2]],
        sidechain: Option<&[[f32; 2]]>,
        auto_release: bool,
    ) {
        let mix = self.s.mix.clamp(0.0, 1.0);
        let (dry, makeup) = (1.0 - mix, self.makeup);
        let (thr_db, slope) = (self.s.threshold_db, 1.0 - 1.0 / self.s.ratio.max(1.0));
        let [rms_c, fast_rel, slow_att, slow_rel] = self.bus_fixed;
        let (att_c, rel_c, link, has_hp) = (
            self.bus_attack,
            self.bus_release,
            self.s.link,
            self.key != 0.0,
        );

        let step_bus = |d: &mut BusState, x: f32| -> (f32, f32) {
            const KNEE_DB: f32 = 2.0;
            d.rms_sq = rms_c * d.rms_sq + (1.0 - rms_c) * (x * x);
            let over = gain_to_db_f32((0.5 * x.abs() + 0.5 * d.rms_sq.max(0.0).sqrt()).max(1e-12))
                - thr_db;
            let target_gr = if over <= -KNEE_DB * 0.5 {
                0.0
            } else if over >= KNEE_DB * 0.5 {
                over * slope
            } else {
                let t = over + KNEE_DB * 0.5;
                slope * (t * t) / (2.0 * KNEE_DB)
            };
            let gr_db = if auto_release {
                let c_fast = if target_gr > d.env_db {
                    att_c
                } else {
                    fast_rel
                };
                d.env_db = c_fast * d.env_db + (1.0 - c_fast) * target_gr;
                let c_slow = if target_gr > d.slow_db {
                    slow_att
                } else {
                    slow_rel
                };
                d.slow_db = c_slow * d.slow_db + (1.0 - c_slow) * target_gr;
                d.env_db.max(d.slow_db)
            } else {
                let c = if target_gr > d.env_db { att_c } else { rel_c };
                d.env_db = c * d.env_db + (1.0 - c) * target_gr;
                d.env_db
            };
            (db_to_gain_f32(-gr_db), gr_db)
        };

        for (i, frame) in io.iter_mut().enumerate() {
            let [kl, kr] = self.detect_frame(*frame, sidechain, i, has_hp);
            let (g, red) = if link {
                let (g, db) = step_bus(&mut self.bus[0], 0.5 * (kl + kr));
                ([g, g], [db, db])
            } else {
                let (gl, dbl) = step_bus(&mut self.bus[0], kl);
                let (gr, dbr) = step_bus(&mut self.bus[1], kr);
                ([gl, gr], [dbl, dbr])
            };
            self.reduction = red;
            apply_wet(frame, g, makeup, mix, dry);
        }
    }

    fn lookahead_inner(&mut self, io: &mut [[f32; 2]], sidechain: Option<&[[f32; 2]]>) {
        let mix = self.s.mix.clamp(0.0, 1.0);
        let (dry, makeup) = (1.0 - mix, self.makeup);
        let thr_db = self.s.threshold_db;
        let slope = 1.0 - 1.0 / self.s.ratio.max(1.0);
        let knee = self.s.knee_db.max(0.0);
        let half_w = 0.5 * knee;
        let inv_half_w = if half_w > 0.0 { 1.0 / half_w } else { 0.0 };
        let has_hp = self.key != 0.0;

        for (i, frame) in io.iter_mut().enumerate() {
            let [kl, kr] = self.detect_frame(*frame, sidechain, i, has_hp);
            let cur_peak = kl.abs().max(kr.abs());
            let Some(la) = self.lookahead.as_deref_mut() else {
                return;
            };
            let idx = la.pos;
            let delayed = if let Some(slot) = la.delay.get_mut(idx) {
                let prev = *slot;
                *slot = *frame;
                prev
            } else {
                *frame
            };

            // 33-frame sliding peak window: max over stored 32 frames and current sample.
            let mut win_max = cur_peak;
            for &p in &la.peak_win {
                if p > win_max {
                    win_max = p;
                }
            }
            if let Some(slot) = la.peak_win.get_mut(idx) {
                *slot = cur_peak;
            }
            la.pos = (idx + 1) & (LOOKAHEAD_FRAMES - 1);

            let over_db = gain_to_db_f32(win_max.max(1e-12)) - thr_db;
            let knee_out = if half_w > 0.0 {
                let u = (over_db + half_w).max(0.0) * inv_half_w;
                let v = u.min(2.0);
                (u - (v - 0.25 * v * v)) * half_w
            } else {
                over_db.max(0.0)
            };

            // Instant attack into linear-in-dB halving release follower.
            let diff = knee_out - la.env_db;
            la.env_db = if diff <= 0.0 {
                la.env_db + diff * la.rel_coeff
            } else {
                knee_out
            };
            if la.env_db < 1e-12 {
                la.env_db = 0.0;
            }

            // 2nd-order RBJ low-pass smoothing controlled by attack_ms.
            let x0 = la.env_db;
            let y0 = la.b0 * x0 + la.b1 * la.lpf_x[0] + la.b2 * la.lpf_x[1]
                - la.a1 * la.lpf_y[0]
                - la.a2 * la.lpf_y[1];
            let y0 = if y0 > 1e-12 && y0.is_finite() {
                y0
            } else {
                0.0
            };
            la.lpf_x = [x0, la.lpf_x[0]];
            la.lpf_y = [y0, la.lpf_y[0]];

            let gr_db = y0 * slope;
            let g = db_to_gain_f32(-gr_db);
            self.reduction = [gr_db, gr_db];
            let mut out = delayed;
            apply_wet(&mut out, [g, g], makeup, mix, dry);
            *frame = out;
        }
    }

    /// Current gain reduction, dB, per channel.
    #[must_use]
    pub fn reduction(&self) -> [f32; 2] {
        self.reduction
    }

    /// Current peak gain reduction in signed dB (`<= 0.0`, `0.0` at rest; zero-alloc).
    #[inline]
    #[must_use]
    pub fn gain_reduction_db(&self) -> f32 {
        let gr = self.reduction[0].max(self.reduction[1]);
        if gr > 0.0 && gr.is_finite() { -gr } else { 0.0 }
    }

    /// Sets stereo detector linking (`COMP_LINK`).
    pub fn set_link(&mut self, link: bool) {
        self.s.link = link;
    }

    /// Sets detector type (`TYPE`) and updates coefficients at `rate` Hz.
    pub fn set_detector(&mut self, detector: Detector, rate: u32) {
        let mut next = self.s;
        next.detector = detector;
        self.set(next, rate);
    }

    /// Clears all detector, sidechain, and gain-reduction states.
    pub fn reset(&mut self) {
        self.reduction = [0.0; 2];
        self.hold = [0.0; 2];
        self.envelope = [0.0; 2];
        self.enh = [EnhancedState::default(); 2];
        self.bus = [BusState::default(); 2];
        if let Some(la) = self.lookahead.as_mut() {
            la.reset();
        }
        self.keyed = [[0.0; 2]; 2];
    }
}

/// A trigger rearms once the hold falls below this.
const REARM: f32 = 0.985;
/// Below the first, a hold that has outrun its envelope restarts at
/// `envelope·second + (second − 1)`, `second = 1/0.985`.
const CATCH: (f32, f32) = (0.97, 1.015_228_4);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_feedback_matches_two_independent_equal_detectors() {
        for external in [false, true] {
            let mut s = Settings {
                threshold_db: -23.0,
                ratio: 4.0,
                knee_db: 6.0,
                attack_ms: 1.0,
                release_ms: 70.0,
                makeup_db: 3.0,
                link: true,
                mix: 0.8,
                detector: Detector::Output,
                sidechain_hz: Some(63.0),
            };
            let mut linked = Compressor::new(s, 48_000);
            let mut independent = Compressor::new(Settings { link: false, ..s }, 48_000);
            for (block, rate) in [48_000, 48_000, 96_000, 96_000].into_iter().enumerate() {
                if block == 3 {
                    s.attack_ms = 0.0;
                }
                linked.set(s, rate);
                independent.configure(Settings { link: false, ..s }, rate);
                let mut a = std::array::from_fn::<_, 127, _>(|i| {
                    let x = ((i + block * 127) as f32 * 0.17).sin();
                    [x, -x]
                });
                let mut b = a;
                let key = [[-0.5, 0.5]; 61];
                if external {
                    linked.process_sidechain(&mut a, &key);
                    independent.process_sidechain(&mut b, &key);
                } else {
                    linked.process(&mut a);
                    independent.process(&mut b);
                }
                assert_eq!(a, b);
                assert_eq!(linked.reduction, independent.reduction);
                assert_eq!(linked.keyed, independent.keyed);
            }
        }
    }

    #[test]
    fn lookahead_detector_matches_f64_oracle_and_tames_transients() {
        let rate = 48_000u32;
        let s = Settings {
            threshold_db: -18.0,
            ratio: 4.0,
            knee_db: 12.0,
            attack_ms: 2.0,
            release_ms: 80.0,
            makeup_db: 0.0,
            link: true,
            mix: 1.0,
            detector: Detector::Lookahead,
            sidechain_hz: None,
        };
        let mut comp = Compressor::new(s, rate);
        // Silence -> sharp full-scale transient burst -> silence.
        let mut io: Vec<[f32; 2]> = (0..1024)
            .map(|i| {
                if (64..256).contains(&i) {
                    [0.9, -0.4]
                } else {
                    [0.0, 0.0]
                }
            })
            .collect();
        let input = io.clone();
        comp.process(&mut io);

        // Independent f64 oracle of the 32-frame lookahead + 33-frame peak window + RBJ LPF.
        let rate_f = f64::from(rate);
        let rel_coeff = std::f64::consts::LN_2 / (80.0 * 0.001 * rate_f);
        let w0 = std::f64::consts::TAU * (1000.0 / 2.0) / rate_f;
        let (sn, cs) = w0.sin_cos();
        let alpha = sn * 0.91;
        let inv_a0 = 1.0 / (1.0 + alpha);
        let b1 = (1.0 - cs) * inv_a0;
        let (b0, b2) = (0.5 * b1, 0.5 * b1);
        let (a1, a2) = (-2.0 * cs * inv_a0, (1.0 - alpha) * inv_a0);
        let slope = 1.0 - 1.0 / 4.0;

        let mut delay = [[0.0f64; 2]; 32];
        let mut win = [0.0f64; 32];
        let mut pos = 0usize;
        let mut env_db = 0.0f64;
        let mut lx = [0.0f64; 2];
        let mut ly = [0.0f64; 2];
        let mut max_err = 0.0f64;
        let mut transient_peak = 0.0f32;

        for (i, (&src, &got)) in input.iter().zip(&io).enumerate() {
            let cur = f64::from(src[0]).abs().max(f64::from(src[1]).abs());
            let delayed = delay[pos];
            delay[pos] = [f64::from(src[0]), f64::from(src[1])];
            let mut wmax = cur;
            for &p in &win {
                wmax = wmax.max(p);
            }
            win[pos] = cur;
            pos = (pos + 1) & 31;

            let over = 20.0 * wmax.max(1e-12).log10() - (-18.0);
            let u = (over + 6.0).max(0.0) / 6.0;
            let v = u.min(2.0);
            let knee_out = (u - (v - 0.25 * v * v)) * 6.0;
            let diff = knee_out - env_db;
            env_db = if diff <= 0.0 {
                env_db + diff * rel_coeff
            } else {
                knee_out
            };
            let y = (b0 * env_db + b1 * lx[0] + b2 * lx[1] - a1 * ly[0] - a2 * ly[1]).max(0.0);
            lx = [env_db, lx[0]];
            ly = [y, ly[0]];
            let g = 10.0f64.powf(-(y * slope) / 20.0);
            let want = [delayed[0] * g, delayed[1] * g];
            max_err = max_err
                .max((f64::from(got[0]) - want[0]).abs())
                .max((f64::from(got[1]) - want[1]).abs());
            if (96..288).contains(&i) {
                transient_peak = transient_peak.max(got[0].abs());
            }
        }
        assert!(max_err < 2e-4, "lookahead f64 oracle max_err={max_err}");
        // Lookahead compresses the very first sample of the delayed burst (at i = 64 + 32 = 96).
        assert!(
            transient_peak < 0.35,
            "32-frame lookahead must tame transient onset, peak={transient_peak}"
        );
        // Zero-lookahead Input detector lets the initial transient sample overshoot much higher.
        let mut ff = Compressor::new(
            Settings {
                detector: Detector::Input,
                ..s
            },
            rate,
        );
        let mut io_ff = input;
        ff.process(&mut io_ff);
        let ff_onset = io_ff[64][0].abs();
        assert!(
            transient_peak < ff_onset * 0.5,
            "lookahead peak {transient_peak} should be < half of zero-lookahead onset {ff_onset}"
        );
    }
}
