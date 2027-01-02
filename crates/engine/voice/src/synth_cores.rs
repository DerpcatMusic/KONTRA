//! Zero-allocation real-time textbook synthesis cores for [`crate::Oscillator`].

use std::f32::consts::{PI, TAU};

use crate::oscillator::{OSC_PERIOD, poly_blep as blep};
use crate::physical::{render_bowed_modal, render_harmonic_resonator, render_pluck};

pub const MAX_ADDITIVE_PARTIALS: usize = 64;
pub const MAX_UNISON_VOICES: usize = 8;
pub const DELAY_LEN: usize = 8192;
pub const MODAL_COUNT: usize = 8;
pub const RESONATOR_BANDS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SynthKind {
    Additive,
    UnisonSaw,
    Wavefolder,
    PhaseDistortion,
    Fm3Op,
    FormantPulse,
    PluckedString,
    BowedModal,
    HarmonicResonator,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SynthCore {
    pub kind: SynthKind,
    pub p: [f32; 36],
    pub u: [u8; 8],
}

impl SynthCore {
    #[inline(always)]
    pub(crate) fn v(&self, i: usize, lo: f32, hi: f32, d: f32) -> f32 {
        let x = self.p.get(i).copied().unwrap_or(d);
        if x.is_finite() { x.clamp(lo, hi) } else { d }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SynthScalars {
    pub init: bool,
    pub count: u64,
    pub wpos: usize,
    pub lfo: f32,
    pub env: f32,
    pub ph: [f32; 4],
    pub fb: [f32; 4],
    pub lp: [f32; 4],
    pub ic: [f32; 2],
    pub re: [f32; MODAL_COUNT],
    pub im: [f32; MODAL_COUNT],
    pub ap: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct SynthWorkBuf {
    pub seed: u64,
    pub delay: [[f32; DELAY_LEN]; 2],
    pub phases: [[f32; 2]; MAX_ADDITIVE_PARTIALS],
    pub unison_phase: [f64; MAX_UNISON_VOICES],
    pub(crate) sc: SynthScalars,
}

impl SynthWorkBuf {
    #[must_use]
    pub fn allocate() -> Box<Self> {
        let mut s = Box::new(Self {
            seed: 0x9E37_79B9_7F4A_7C15,
            delay: [[0.0; DELAY_LEN]; 2],
            phases: [[0.0; 2]; MAX_ADDITIVE_PARTIALS],
            unison_phase: [0.0; MAX_UNISON_VOICES],
            sc: SynthScalars::default(),
        });
        s.sc.env = 1.0;
        s
    }

    pub fn reset(&mut self, seed: u64) {
        self.seed = seed | 1;
        self.sc = SynthScalars::default();
        self.sc.env = 1.0;
    }

    #[inline(always)]
    pub fn next_rand(&mut self) -> f32 {
        next_noise(&mut self.seed)
    }
}

/// White noise in -1..1 from a linear congruential `seed`.
#[inline(always)]
pub(crate) fn next_noise(seed: &mut u64) -> f32 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    ((*seed >> 40) as u32) as f32 * (1.0 / 8_388_608.0) - 1.0
}

pub(crate) struct RenderCtx<'a> {
    pub c: &'a SynthCore,
    pub w: &'a mut SynthWorkBuf,
    pub sr: f32,
}

#[inline(always)]
pub(crate) fn soft_clip(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let c = x.clamp(-6.0, 6.0);
    c * (27.0 + c * c) / (27.0 + 9.0 * c * c)
}

#[inline(always)]
pub(crate) fn svf_step(x: f32, ic: &mut [f32; 2], g: f32, k: f32) -> (f32, f32) {
    let a1 = 1.0 / (1.0 + g * (g + k));
    let (a2, v3) = (g * a1, x - ic[1]);
    let (v1, v2) = (a1 * ic[0] + a2 * v3, ic[1] + a2 * ic[0] + g * a2 * v3);
    (ic[0], ic[1]) = (2.0 * v1 - ic[0], 2.0 * v2 - ic[1]);
    (v1, v2)
}

#[inline(always)]
pub(crate) fn pan_lr(pan: f32) -> (f32, f32) {
    let a = (pan.clamp(-1.0, 1.0) * 0.5 + 0.5) * (PI * 0.5);
    (a.cos(), a.sin())
}

pub fn render_synth_core(
    core: SynthCore,
    work: &mut SynthWorkBuf,
    step_at: impl Fn(u64) -> f64,
    sr: f32,
    out: &mut [[f32; 2]],
) {
    let mut ctx = RenderCtx {
        c: &core,
        w: work,
        sr: if sr.is_finite() {
            sr.clamp(8000.0, 768_000.0)
        } else {
            48_000.0
        },
    };
    match core.kind {
        SynthKind::Additive => render_additive(&mut ctx, step_at, out),
        SynthKind::UnisonSaw => render_unison_saw(&mut ctx, step_at, out),
        SynthKind::Wavefolder => render_wavefolder(&mut ctx, step_at, out),
        SynthKind::PhaseDistortion => render_phase_distortion(&mut ctx, step_at, out),
        SynthKind::Fm3Op => render_fm3op(&mut ctx, step_at, out),
        SynthKind::FormantPulse => render_vosim(&mut ctx, step_at, out),
        SynthKind::PluckedString => render_pluck(&mut ctx, step_at, out),
        SynthKind::BowedModal => render_bowed_modal(&mut ctx, step_at, out),
        SynthKind::HarmonicResonator => render_harmonic_resonator(&mut ctx, step_at, out),
    }
}

fn render_additive(ctx: &mut RenderCtx<'_>, step_at: impl Fn(u64) -> f64, out: &mut [[f32; 2]]) {
    let (c, w, sr) = (ctx.c, &mut *ctx.w, ctx.sr);
    let n_harm = usize::from(c.u[0]).clamp(1, MAX_ADDITIVE_PARTIALS);
    let (eo, slope) = (c.v(0, -1.0, 1.0, 0.0), c.v(1, -2.0, 3.0, 0.0));
    let (diss, beat) = (c.v(2, 0.0, 1.0, 0.0), c.v(3, 0.0, 1.0, 0.0));
    let (cf, cd) = (c.v(4, 0.01, 4.0, 0.25), c.v(5, 0.0, 1.0, 0.0));
    let (cutoff, fq) = (c.v(6, 40.0, 22_000.0, 18_000.0), c.v(7, 0.2, 8.0, 0.707));
    let (hs, fs) = (c.v(8, -12.0, 12.0, 0.0), c.v(9, -1000.0, 1000.0, 0.0));
    let n_voices = f32::from(c.u[3].clamp(1, 8));
    let voice_chorus = (n_voices - 1.0) * 0.0035;
    let (stretch, det) = (
        c.v(10, -0.5, 1.0, 0.0),
        (c.v(13, 0.0, 2.0, 0.0) * 0.015 + voice_chorus).min(0.06),
    );
    let (order, inv_sr) = (f32::from(c.u[2].clamp(1, 4)), 1.0 / sr);
    if !w.sc.init {
        let (sp, bp, mut s) = (c.v(11, 0.0, 1.0, 0.0), c.v(12, 0.0, 1.0, 0.0), w.seed);
        for (k, slot) in w.phases.iter_mut().take(n_harm).enumerate() {
            s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let ph = (bp + sp * ((s >> 40) as u32) as f32 * (1.0 / 16_777_216.0)).rem_euclid(1.0);
            *slot = [
                ph,
                (ph + sp * 0.25 * (k as f32 * 0.37).fract()).rem_euclid(1.0),
            ];
        }
        (w.seed, w.sc.init) = (s | 1, true);
    }
    let mut parts = [(0.0f32, 1.0f32, 0.0f32); MAX_ADDITIVE_PARTIALS];
    let f0_ref = ((step_at(0) / OSC_PERIOD).clamp(0.0, 0.45) as f32 * sr).max(20.0);
    let mut norm_sq = 0.0f32;
    for (k, slot) in parts.iter_mut().take(n_harm).enumerate() {
        let (idx, km1) = ((k + 1) as f32, k as f32);
        let ratio =
            (idx + hs).max(0.25) * (1.0 + stretch * 0.03 * km1) * (1.0 + diss * 0.035 * km1 * km1);
        let fk = (f0_ref * ratio + fs).max(1.0);
        let mut amp = idx.powf(-(1.0 + slope * 0.75).clamp(0.25, 3.5));
        if eo < 0.0 && (k + 1) % 2 == 0 {
            amp *= 1.0 + eo;
        } else if eo > 0.0 && (k + 1) % 2 != 0 && !(c.u[4] != 0 && k == 0) {
            amp *= 1.0 - eo;
        }
        if cd > 1e-4 {
            amp *= 1.0 - cd * 0.5 * (1.0 - (TAU * idx * cf).cos());
        }
        let r = fk / cutoff;
        let d = (r - 1.0 / r.max(1e-4)) * fq;
        let filt = match c.u[1] {
            1 => 1.0 / (1.0 + (cutoff / fk).powf(order).powi(2)).sqrt(),
            2 => 1.0 / (1.0 + d * d).sqrt(),
            3 => d.abs() / (1.0 + d * d).sqrt(),
            _ => {
                let u = ((r - 1.0) / 0.35).clamp(-1.0, 1.0);
                let bump = 1.0 + (fq - 0.707).max(0.0) * 0.6 * (1.0 - u * u);
                (bump / (1.0 + r.powf(order).powi(2)).sqrt()).min(2.5)
            }
        };
        amp *= filt;
        let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
        *slot = (amp, ratio, sign * beat * (0.6 + 0.18 * km1));
        norm_sq += amp * amp;
    }
    let inv_n = 0.7 / norm_sq.sqrt().max(0.25);
    for (i, frame) in out.iter_mut().enumerate() {
        let f0 = (step_at(i as u64) / OSC_PERIOD).clamp(0.0, 0.45) as f32 * sr;
        let (mut l, mut r) = (0.0f32, 0.0f32);
        for (&(g, ratio, bh), p_lr) in parts.iter().zip(&mut w.phases).take(n_harm) {
            if g <= 1e-5 {
                continue;
            }
            let dtl = (f0 * ratio * (1.0 - det) + fs + bh) * inv_sr;
            let dtr = (f0 * ratio * (1.0 + det) + fs - bh) * inv_sr;
            if dtl > 0.0 && dtl < 0.47 {
                (l, p_lr[0]) = (l + g * (p_lr[0] * TAU).sin(), (p_lr[0] + dtl).fract());
            }
            if dtr > 0.0 && dtr < 0.47 {
                (r, p_lr[1]) = (r + g * (p_lr[1] * TAU).sin(), (p_lr[1] + dtr).fract());
            }
        }
        *frame = [soft_clip(l * inv_n), soft_clip(r * inv_n)];
    }
}

fn render_unison_saw(ctx: &mut RenderCtx<'_>, step_at: impl Fn(u64) -> f64, out: &mut [[f32; 2]]) {
    let (c, w, sr) = (ctx.c, &mut *ctx.w, ctx.sr);
    let n = usize::from(c.u[0]).clamp(1, MAX_UNISON_VOICES);
    let (detune, curve) = (c.v(0, 0.0, 1.0, 0.25), c.v(1, 0.0, 1.0, 0.3));
    let (blend, pan_sp) = (c.v(3, 0.0, 1.0, 0.75), c.v(4, 0.0, 1.0, 0.65));
    let (mod_d, lfo_inc) = (c.v(6, 0.0, 1.0, 0.0), c.v(7, 0.01, 40.0, 1.5) / sr);
    if !w.sc.init {
        let (ps, mut s) = (f64::from(c.v(5, 0.0, 1.0, 0.5)), w.seed);
        for (v, ph) in w.unison_phase.iter_mut().take(n).enumerate() {
            s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            *ph =
                (((s >> 40) as u32) as f64 / 16_777_216.0 * ps + v as f64 * 0.137).rem_euclid(1.0);
        }
        (w.seed, w.sc.init) = (s | 1, true);
    }
    let mut voices = [(1.0f64, 0.0f32, 0.0f32); MAX_UNISON_VOICES];
    let f0_ref = (step_at(0) / OSC_PERIOD).clamp(1e-5, 0.45) as f32 * sr;
    let max_s = detune
        * 0.85
        * (f0_ref / 261.63)
            .clamp(0.25, 4.0)
            .powf(c.v(2, -1.0, 1.0, 0.0) * 0.5);
    let mut w_sq = 0.0f32;
    for (v, slot) in voices.iter_mut().take(n).enumerate() {
        let u = if n <= 1 {
            0.0
        } else {
            2.0 * v as f32 / (n - 1) as f32 - 1.0
        };
        let st = match c.u[2] {
            1 if v % 2 == 1 => 12.0,
            2 if v % 3 == 1 => 7.0,
            2 if v % 3 == 2 => 12.0,
            _ => 0.0,
        };
        let wt = if u.abs() < 0.15 {
            1.0
        } else {
            0.35 + 0.65 * blend
        };
        let (gl, gr) = pan_lr(u * pan_sp);
        let semi = u.signum() * u.abs().powf(1.0 + 2.0 * curve) * max_s + st;
        *slot = (2.0f64.powf(f64::from(semi) / 12.0), wt * gl, wt * gr);
        w_sq += wt * wt;
    }
    let norm = 0.72 / w_sq.sqrt().max(0.5);
    for (i, frame) in out.iter_mut().enumerate() {
        let base = (step_at(i as u64) / OSC_PERIOD).clamp(0.0, 0.45);
        let mod_m = 1.0 + f64::from(mod_d * 0.025 * (w.sc.lfo * TAU).sin());
        w.sc.lfo = (w.sc.lfo + lfo_inc).fract();
        let (mut l, mut r) = (0.0f32, 0.0f32);
        for (&(ratio, gl, gr), ph) in voices.iter().zip(&mut w.unison_phase).take(n) {
            let dt = (base * ratio * mod_m).clamp(0.0, 0.48);
            let (t, d) = (*ph as f32, dt as f32);
            let s = match c.u[1] {
                1 => {
                    let sq = if t < 0.5 { 1.0 } else { -1.0 };
                    sq + blep(t, d) - blep((t + 0.5).fract(), d)
                }
                2 => 0.5 * ((2.0 * t - 1.0) - blep(t, d)) + 0.5 * (t * TAU).sin(),
                _ => (1.0 - 2.0 * t) + blep(t, d),
            };
            (l, r) = (l + s * gl, r + s * gr);
            *ph = (*ph + dt).rem_euclid(1.0);
        }
        *frame = [soft_clip(l * norm), soft_clip(r * norm)];
    }
}

fn render_wavefolder(ctx: &mut RenderCtx<'_>, step_at: impl Fn(u64) -> f64, out: &mut [[f32; 2]]) {
    let (c, w, sr) = (ctx.c, &mut *ctx.w, ctx.sr);
    let order = c.u[0].clamp(1, 5);
    let drive =
        1.0 + c.v(0, 0.0, 1.0, 0.35) * (2.5 + 1.4 * f32::from(order)) + c.v(1, 0.0, 1.0, 0.5) * 1.5;
    let (sym, round) = (c.v(2, -1.0, 1.0, 0.0), c.v(3, 0.0, 1.0, 0.35));
    let (dm, gate) = (c.v(5, 0.0, 1.0, 0.0), c.v(8, 0.0, 1.0, 0.85));
    let m_ratio = c.v(4, 0.0, 16.0, 1.0).max(0.25) * c.v(7, 0.125, 16.0, 1.0);
    let (k_damp, auto_dec) = (
        2.0 - 1.9 * c.v(9, 0.0, 0.92, 0.15),
        (-1.0 / (0.18 * sr)).exp(),
    );
    if !w.sc.init {
        (w.sc.ph[1], w.sc.init) = (c.v(6, 0.0, 1.0, 0.0), true);
    }
    for (i, frame) in out.iter_mut().enumerate() {
        let dt = (step_at(i as u64) / OSC_PERIOD).clamp(0.0, 0.45) as f32;
        let mp = w.sc.ph[1];
        let ms = match c.u[1] {
            1 => 1.0 - 4.0 * (mp - 0.5).abs(),
            2 => 2.0 * mp - 1.0,
            3 => (0.5 - mp).signum(),
            _ => (mp * TAU).sin(),
        };
        let off = match c.u[2] {
            1 => ms * dm * 0.75,
            2 => 0.0,
            _ => ms * dm * 0.45,
        };
        let cp = (w.sc.ph[0] + off).rem_euclid(1.0);
        let mut x = match c.u[3] {
            1 => 0.7 * (cp * TAU).sin() + 0.3 * (1.0 - 4.0 * (cp - 0.5).abs()),
            2 => (cp * TAU).sin() + 0.18 * (cp * 2.0 * TAU).sin(),
            _ => (cp * TAU).sin(),
        };
        if c.u[2] == 2 {
            x *= 1.0 - dm * 0.5 + dm * 0.5 * ms;
        }
        let mut y = x * drive + sym * 0.65;
        for _ in 0..order {
            let tri = 1.0 - 2.0 * ((y * 0.5 + 0.5).rem_euclid(2.0) - 1.0).abs();
            y = tri * (1.0 - round) + (y * (PI * 0.5)).sin() * round;
        }
        y = soft_clip(y * 0.9);
        let lpg = if c.u[5] != 0 {
            w.sc.env *= auto_dec;
            (gate * (0.15 + 0.85 * w.sc.env)).clamp(0.02, 1.0)
        } else {
            gate.clamp(0.02, 1.0)
        };
        let o = if c.u[4] == 2 {
            y * (0.2 + 0.8 * lpg)
        } else {
            let g = (PI * (90.0 * 180.0f32.powf(lpg)).clamp(60.0, sr * 0.42) / sr)
                .tan()
                .min(4.0);
            let (_, lp) = svf_step(y, &mut w.sc.ic, g, k_damp);
            soft_clip(lp * if c.u[4] == 0 { 0.25 + 0.75 * lpg } else { 1.0 })
        };
        *frame = [o, o];
        w.sc.ph[0] = (w.sc.ph[0] + dt).rem_euclid(1.0);
        w.sc.ph[1] = (w.sc.ph[1] + (dt * m_ratio).clamp(0.0, 0.45)).rem_euclid(1.0);
    }
}

fn render_phase_distortion(
    ctx: &mut RenderCtx<'_>,
    step_at: impl Fn(u64) -> f64,
    out: &mut [[f32; 2]],
) {
    let (c, w) = (ctx.c, &mut *ctx.w);
    let (depth, infl) = (c.v(0, 0.0, 1.0, 0.5), c.v(1, 0.05, 0.95, 0.5));
    let (sym, swing) = (c.v(2, 0.05, 0.95, 0.5), c.v(3, -0.45, 0.45, 0.0));
    let (scale, fuzz) = (c.v(4, 1.0, 8.0, 2.0), c.v(5, 0.0, 1.0, 0.0));
    let (rnd, os) = (c.v(6, 0.0, 1.0, 0.0), usize::from(c.u[1].clamp(1, 4)));
    let (inv_os, knee) = (
        1.0 / os as f32,
        (0.5 + (infl - 0.5) * 0.85 * (0.2 + 0.8 * depth)).clamp(0.03, 0.97),
    );
    for (i, frame) in out.iter_mut().enumerate() {
        let dt = (step_at(i as u64) / OSC_PERIOD).clamp(0.0, 0.45) as f32 * inv_os;
        let mut acc = 0.0f32;
        for _ in 0..os {
            let ph = w.sc.ph[0];
            let ps = (ph + swing * (ph * TAU).sin() * 0.12 + w.sc.fb[0]).rem_euclid(1.0);
            let wp = if ps < knee {
                0.5 * ps / knee
            } else {
                0.5 + 0.5 * (ps - knee) / (1.0 - knee)
            };
            let s = match c.u[0] {
                1 => {
                    let wd = (0.5 * (1.0 - (0.05 + 0.92 * depth))).clamp(0.02, 0.48);
                    let q = if ps < wd {
                        0.5 * ps / wd
                    } else if ps < sym {
                        0.5
                    } else if ps < (sym + wd).min(0.99) {
                        0.5 + 0.5 * (ps - sym) / wd
                    } else {
                        1.0
                    };
                    -(q * TAU).cos()
                }
                2 => -((wp * (1.0 + 2.0 * depth)).min(1.0) * TAU).cos(),
                3 => -(wp * (1.0 + depth) * TAU).cos() * (1.0 - ps * 0.5 * depth),
                4 => (1.0 - ps) * (-(ps * (1.0 + depth * scale * 3.0) * TAU).cos()),
                _ => -((ps * (1.0 - depth) + wp * depth) * TAU).cos(),
            };
            acc += if fuzz > 1e-4 {
                soft_clip(s * (1.0 + 5.0 * fuzz) + 0.25 * fuzz * s * s)
            } else {
                s
            };
            let np = ph + dt;
            if np >= 1.0 {
                w.sc.ph[0] = np - 1.0;
                w.sc.fb[0] = w.next_rand() * rnd * 0.04;
            } else {
                w.sc.ph[0] = np;
            }
        }
        let y = (acc * inv_os * 0.85).clamp(-1.0, 1.0);
        *frame = [y, y];
    }
}

fn render_fm3op(ctx: &mut RenderCtx<'_>, step_at: impl Fn(u64) -> f64, out: &mut [[f32; 2]]) {
    let (c, w, sr) = (ctx.c, &mut *ctx.w, ctx.sr);
    let (morph, depth) = (c.v(0, 0.0, 1.0, 0.25), c.v(1, 0.0, 1.0, 0.4));
    let (bal, fb_b) = (c.v(2, 0.0, 1.0, 0.5), c.v(3, 0.0, 1.0, 0.0));
    let (fb_c, wb) = (c.v(4, 0.0, 1.0, 0.0), c.v(7, 0.0, 1.0, 0.0));
    let (wc, ring) = (c.v(8, 0.0, 1.0, 0.0), c.v(9, 0.0, 1.0, 0.0));
    let (trans, os) = (c.v(10, 0.0, 1.0, 0.0), usize::from(c.u[1].clamp(1, 4)));
    let rb = (1.0 + 2.0 * morph + c.v(5, -4.0, 8.0, 0.0)).clamp(0.125, 16.0);
    let rc = (2.0 + 3.0 * morph + c.v(6, -4.0, 8.0, 0.0)).clamp(0.125, 16.0);
    let (inv_os, tr_dec) = (1.0 / os as f32, (-1.0 / (0.04 * sr * os as f32)).exp());
    let warp_op = |x: f32, k: f32| {
        if k > 1e-4 {
            (1.0 - k) * x + k * (x * 2.0).sin()
        } else {
            x
        }
    };
    for (i, frame) in out.iter_mut().enumerate() {
        let dt = (step_at(i as u64) / OSC_PERIOD).clamp(0.0, 0.45) as f32 * inv_os;
        let mut acc = 0.0f32;
        for _ in 0..os {
            w.sc.env *= tr_dec;
            let idx = (depth * 4.5 + trans * 4.0 * w.sc.env).clamp(0.0, 10.0);
            let oc = warp_op(((w.sc.ph[2] + fb_c * 0.28 * w.sc.fb[1]) * TAU).sin(), wc);
            w.sc.fb[1] = 0.5 * (w.sc.fb[1] + oc);
            let pb = w.sc.ph[1] + fb_b * 0.28 * w.sc.fb[0] + morph * idx * 0.35 * oc;
            let ob = warp_op((pb * TAU).sin(), wb);
            w.sc.fb[0] = 0.5 * (w.sc.fb[0] + ob);
            let ms = (1.0 - bal) * ob + bal * oc;
            let pa = w.sc.ph[0] + idx * 0.35 * ms;
            let car = match c.u[0] {
                1 => (pa * TAU).sin() + 0.35 * (pa * 2.0 * TAU).sin(),
                2 => soft_clip((pa * TAU).sin() * 1.8),
                _ => (pa * TAU).sin(),
            };
            acc += car * (1.0 - ring) + (car * ms) * ring;
            w.sc.ph = [
                (w.sc.ph[0] + dt).fract(),
                (w.sc.ph[1] + dt * rb).fract(),
                (w.sc.ph[2] + dt * rc).fract(),
                0.0,
            ];
        }
        let y = soft_clip(acc * inv_os * 0.8);
        *frame = [y, y];
    }
}

fn render_vosim(ctx: &mut RenderCtx<'_>, step_at: impl Fn(u64) -> f64, out: &mut [[f32; 2]]) {
    const VOW: [[f32; 2]; 5] = [
        [730., 1090.],
        [530., 1840.],
        [270., 2290.],
        [570., 840.],
        [300., 870.],
    ];
    let (c, w, sr) = (ctx.c, &mut *ctx.w, ctx.sr);
    let (n_p, pw) = (f32::from(c.u[0].clamp(1, 8)), c.v(2, 0.1, 1.0, 0.7));
    let dec_b = (0.35 + 0.58 * c.v(3, 0.0, 1.0, 0.5)).clamp(0.25, 0.95);
    let (f_sh, mod_d) = (2.0f32.powf(c.v(1, -2.0, 2.0, 0.0)), c.v(5, 0.0, 1.0, 0.0));
    let lfo_inc = c.v(6, 0.05, 40.0, 2.0) / sr;
    let morph_c = (1.0 / (c.v(7, 0.002, 5.0, 0.05) * sr).max(1.0)).min(1.0);
    let (bf1, bf2) = if c.u[1] == 1 {
        let ph = c.v(4, 0.0, 1.0, 0.0) * 4.0;
        let idx = (ph.floor() as usize).min(3);
        let (a, b, t) = (
            VOW.get(idx).copied().unwrap_or([730., 1090.]),
            VOW.get(idx + 1).copied().unwrap_or([300., 870.]),
            ph - idx as f32,
        );
        (
            (a[0] + (b[0] - a[0]) * t) * f_sh,
            (a[1] + (b[1] - a[1]) * t) * f_sh,
        )
    } else {
        let f1 = (c.v(0, 80.0, 12_000.0, 900.0) * f_sh).clamp(80.0, 14_000.0);
        (f1, (f1 * 1.75).min(14_000.0))
    };
    if !w.sc.init {
        (w.sc.lp[0], w.sc.init) = (bf1, true);
    }
    let dc = (1.0 - 25.0 * TAU / sr).clamp(0.95, 0.999);
    let burst = |ph: f32| -> f32 {
        let (k, f) = (ph.floor(), (ph - ph.floor()) / pw);
        if ph < n_p && f < 1.0 {
            (f * PI).sin().powi(2) * dec_b.powf(k)
        } else {
            0.0
        }
    };
    for (i, frame) in out.iter_mut().enumerate() {
        let dt = (step_at(i as u64) / OSC_PERIOD).clamp(0.0, 0.45) as f32;
        let lfo = match c.u[2] {
            1 => 1.0 - 4.0 * (w.sc.lfo - 0.5).abs(),
            2 => {
                if w.sc.lfo < lfo_inc {
                    w.sc.fb[2] = w.next_rand();
                }
                w.sc.fb[2]
            }
            3 => w.sc.env * 2.0 - 1.0,
            _ => (w.sc.lfo * TAU).sin(),
        };
        (w.sc.lfo, w.sc.env) = ((w.sc.lfo + lfo_inc).fract(), w.sc.env * 0.9997);
        let tf = (bf1 * 2.0f32.powf(lfo * mod_d * 1.5)).clamp(80.0, sr * 0.42);
        w.sc.lp[0] += (tf - w.sc.lp[0]) * morph_c;
        let mut s = burst(w.sc.ph[1]);
        if c.u[1] >= 1 {
            s = 0.65 * s + 0.45 * burst(w.sc.ph[2]);
            w.sc.ph[2] += (bf2 / sr).clamp(dt, 0.45);
        }
        let y = s - w.sc.fb[0] + dc * w.sc.lp[1];
        (w.sc.fb[0], w.sc.lp[1]) = (s, y);
        let o = soft_clip(y * 1.45);
        *frame = [o, o];
        w.sc.ph[0] += dt;
        w.sc.ph[1] += (w.sc.lp[0] / sr).clamp(dt, 0.45);
        if w.sc.ph[0] >= 1.0 {
            (w.sc.ph[0], w.sc.ph[1], w.sc.ph[2]) = (w.sc.ph[0] - 1.0, 0.0, 0.0);
        }
    }
}
