//! Real-time, zero-allocation granular voice engine
//! (`kontra_ir::Generator::Granular`).
//!
//! The cloud renders through `moose-grain`: an inline pool of
//! [`MAX_GRAINS`], spawns on exact frames (the same at any block size), a
//! full pool skips a spawn rather than cut a grain, and the level follows
//! the grains that can play. This file supplies the reader: a region's
//! resident/streamed pages through caller-provided scratch, Hermite at or
//! below the recorded rate and the band-limited sinc bank above it,
//! silence outside the region's frames.

use std::f32::consts::{PI, TAU};

use kontra_stream::{Decoded, Mix, StreamClient};
use moose_grain::{Grain, GrainSource, Hann, Pool, Rng, Scatter, Scheduler, Shape};

use crate::synth_cores::{soft_clip, svf_step};
use crate::zone::Region;

/// Maximum simultaneously active grains per voice (inline, zero allocation).
pub const MAX_GRAINS: usize = 256;

/// Operating mode for the [`Granular`] sample/texture synthesis engine.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum GranularMode {
    /// Standard overlapping grain cloud.
    #[default]
    Cloud,
    /// `[sample_start, sample_start_ms, window_ms, tempo_mult, transient_sens, legato]`.
    AdaptiveStretch([f32; 6]),
    /// `[direction, speed, noise_mix, sin_mix, transient_mix, env_preserve, preserve_stereo, window_ms, overlap]`.
    SpectralScrub([f32; 9]),
    /// `[g1, g2, pan1, pan2, p1, p2, hp, lp, bp, bw, bp_on, pk_on, pk_f, pk_g, pk_q, mix, width, start, rnd, legato]`.
    DualTexture([f32; 20]),
}

/// A grain's envelope.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum GrainEnvelope {
    /// `0.5 · (1 − cos 2πp)`.
    #[default]
    Hann,
    /// Polynomial shape: attack, plateau and curve.
    Shaped(Shape),
}

/// Declarative granular synthesis parameters prepared per group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GranularSpec {
    /// Grain duration in milliseconds (clamped to `>= 2.0`).
    pub grain_ms: f32,
    /// Grain spawn density in grains per second (clamped to `0.1..=200.0`,
    /// and to [`MAX_GRAINS`] per grain length).
    pub density: f32,
    /// Normalized cloud center within `region.start..region.end` (`0.0..=1.0`).
    pub position: f32,
    /// Additional grain pitch shift in semitones on top of the note's pitch.
    pub pitch_semitones: f32,
    /// Stereo pan and subtle position scatter amount (`0.0..=1.0`).
    pub spread: f32,
    /// Envelope (default Hann).
    pub envelope: GrainEnvelope,
    /// Per-grain pitch scatter, `±` semitones (default 0).
    pub pitch_spread: f32,
    /// Per-grain level drop range in `0..=1` (default 0).
    pub level_spread: f32,
    /// Probability in `0..=1` that a grain plays backwards (default 0).
    pub reverse_prob: f32,
    /// Synthesis engine mode (default [`GranularMode::Cloud`]).
    pub mode: GranularMode,
}

impl Default for GranularSpec {
    fn default() -> Self {
        Self {
            grain_ms: 50.0,
            density: 12.0,
            position: 0.0,
            pitch_semitones: 0.0,
            spread: 0.0,
            envelope: GrainEnvelope::Hann,
            pitch_spread: 0.0,
            level_spread: 0.0,
            reverse_prob: 0.0,
            mode: GranularMode::Cloud,
        }
    }
}

/// `v` clamped to `lo..=hi`, or `fallback` when not finite.
fn finite(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

/// Compact inline DSP state for non-cloud [`GranularMode`] variants.
#[derive(Clone, Copy, Debug, Default)]
struct ModeState {
    initialized: bool,
    cursor: f64,
    heads: [f64; 2],
    phase: [f64; 2],
    ola_pos: u32,
    lp: [f32; 4],
    hp: [f32; 2],
    bp: [[f32; 2]; 2],
    pk: [[f32; 2]; 2],
    env_prev: f32,
    noise_seed: u64,
}

impl ModeState {
    #[inline(always)]
    fn next_noise(&mut self) -> f32 {
        self.noise_seed = self
            .noise_seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        ((self.noise_seed >> 40) as u32) as f32 * (1.0 / 8_388_608.0) - 1.0
    }
}

/// Per-voice real-time granular synthesizer state (inline, zero heap allocation).
#[derive(Clone, Copy, Debug)]
pub struct Granular {
    spec: GranularSpec,
    pool: Pool<(), MAX_GRAINS>,
    sched: Scheduler,
    rng: Rng,
    output_rate: f32,
    state: ModeState,
}

impl Granular {
    /// Resets this granular generator in place (zero allocation, zero large stack copy).
    pub fn reset(&mut self, spec: GranularSpec, output_rate: u32) {
        let seed = spec.position.to_bits()
            ^ spec.grain_ms.to_bits().rotate_left(11)
            ^ spec.density.to_bits().rotate_left(23)
            ^ 0x9E37_79B9;
        self.spec = GranularSpec {
            grain_ms: finite(spec.grain_ms, 2.0, f32::MAX, 50.0),
            density: finite(spec.density, 0.1, 200.0, 12.0),
            position: finite(spec.position, 0.0, 1.0, 0.0),
            pitch_semitones: finite(spec.pitch_semitones, -48.0, 48.0, 0.0),
            spread: finite(spec.spread, 0.0, 1.0, 0.0),
            pitch_spread: finite(spec.pitch_spread, 0.0, 48.0, 0.0),
            level_spread: finite(spec.level_spread, 0.0, 1.0, 0.0),
            reverse_prob: finite(spec.reverse_prob, 0.0, 1.0, 0.0),
            ..spec
        };
        self.pool.reset();
        self.sched.reset();
        self.rng = Rng::default();
        self.rng.seed(seed);
        self.output_rate = output_rate.max(1) as f32;
        self.state = ModeState {
            noise_seed: u64::from(seed) ^ 0x517C_C1B7_2722_0A95 | 1,
            ..ModeState::default()
        };
    }

    /// Creates a granular generator ready to fire its first grain immediately.
    #[must_use]
    pub fn new(spec: GranularSpec, output_rate: u32) -> Self {
        let mut g = Self {
            spec,
            pool: Pool::default(),
            sched: Scheduler::new(),
            rng: Rng::default(),
            output_rate: output_rate.max(1) as f32,
            state: ModeState::default(),
        };
        g.reset(spec, output_rate);
        g
    }

    /// Renders `out.len()` stereo frames into `out`, returning the number of
    /// missing (non-resident) source frames encountered.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        region: &Region,
        client: &StreamClient,
        mix: Option<&Mix>,
        decoded: &mut Decoded,
        scratch_win: &mut [[f32; 2]],
        step: f64,
        out: &mut [[f32; 2]],
    ) -> u32 {
        out.fill([0.0; 2]);
        if out.is_empty() {
            return 0;
        }
        let (start_f, end_f) = (region.start, region.end.min(region.sample.frames()));
        match self.spec.mode {
            GranularMode::Cloud => {}
            GranularMode::AdaptiveStretch(_) | GranularMode::SpectralScrub(_) => {
                let mut src = PageReader {
                    region,
                    client,
                    mix,
                    decoded,
                    win: scratch_win,
                    start: start_f,
                    end: end_f,
                };
                return self.render_ola_mode(&mut src, step, out);
            }
            GranularMode::DualTexture(p) => {
                let mut src = PageReader {
                    region,
                    client,
                    mix,
                    decoded,
                    win: scratch_win,
                    start: start_f,
                    end: end_f,
                };
                return self.render_dual_texture(&mut src, p, step, out);
            }
        }
        if end_f.saturating_sub(start_f) < 2 || scratch_win.len() < 4 {
            return 0;
        }

        let spec = self.spec;
        let len = ((spec.grain_ms * 0.001 * self.output_rate).round() as u32).max(4);
        let rate = spec.density / self.output_rate;
        let interval = 1.0 / f64::from(moose_grain::capped_rate(rate, len, MAX_GRAINS));
        let norm = moose_grain::level_norm(rate, len, MAX_GRAINS);
        let base_step = step * 2.0_f64.powf(f64::from(spec.pitch_semitones) / 12.0);
        let scatter = Scatter {
            spray: 0.05 * spec.spread,
            pitch_semis: spec.pitch_spread,
            level: spec.level_spread,
            pan: spec.spread,
            reverse_prob: spec.reverse_prob,
        };
        let span = (end_f - start_f) as f64;
        let rng = &mut self.rng;
        let spawn = |_: &mut PageReader<'_>, _: usize| {
            let s = scatter.draw(rng);
            let norm_pos = (spec.position + s.offset).clamp(0.0, 1.0);
            let semis = f64::from(s.semitones) / 12.0;
            let abs_step = (base_step * semis.exp2()).clamp(0.01, 16.0);
            // The pan law keeps a centred grain at unity.
            let gain = moose_grain::pan_gains(s.pan)
                .map(|g| g * std::f32::consts::SQRT_2 * s.level * norm);
            let grain = Grain {
                pos: start_f as f64 + f64::from(norm_pos) * (span - 1.0).max(0.0),
                step: if s.reverse { -abs_step } else { abs_step },
                age: 0,
                len,
                gain,
                extra: (),
            };
            (Some(grain), interval)
        };
        let mut src = PageReader {
            region,
            client,
            mix,
            decoded,
            win: scratch_win,
            start: start_f,
            end: end_f,
        };
        let (pool, sched) = (&mut self.pool, &mut self.sched);
        match spec.envelope {
            GrainEnvelope::Hann => {
                moose_grain::render_cloud(pool, sched, &mut src, Hann, out, spawn)
            }
            GrainEnvelope::Shaped(shape) => {
                moose_grain::render_cloud(pool, sched, &mut src, shape, out, spawn)
            }
        }
    }

    fn read_src(
        src: &mut PageReader<'_>,
        pos: f64,
        step: f64,
        ph: f64,
        m: f32,
        miss: &mut u32,
    ) -> [f32; 2] {
        let span = src.end.saturating_sub(src.start);
        let abs = step.abs();
        let bank = (abs > 1.0 + 1e-6)
            .then(|| crate::resample::SincBank::of(abs))
            .flatten();
        let (before, after) = bank.map_or((1, 2), |b| (b.half, b.padded_frames - b.half));
        if span >= 8
            && let Some(win) = src.win.get_mut(..before + after + 3)
        {
            let w = src.start as f64 + pos.rem_euclid(span as f64);
            let first = w.floor() as i64 - before as i64;
            let bounds = (src.start, src.end);
            *miss += fill_source(
                src.region,
                src.client,
                src.mix,
                src.decoded,
                bounds,
                first,
                win,
            );
            return read_at(win, w - first as f64, bank);
        }
        let (p, m) = ((ph.rem_euclid(1.0) as f32) * TAU, m.clamp(0.0, 1.0));
        let h1 = p.sin() * (0.65 - 0.25 * m);
        let h2 = (2.0 * p + m * 1.4).sin() * (0.28 + 0.22 * m);
        let h3 = (3.0 * p + m * 2.7).sin() * (0.12 + 0.30 * (m * PI).sin());
        let h5 = (5.0 * p + m * 4.1).sin() * (0.06 + 0.24 * m * m);
        let h7 = (7.0 * p).sin() * (0.04 + 0.16 * (1.0 - m));
        [
            (h1 + h2 + h3 + h5 + h7) * 0.65,
            (h1 - 0.15 * h2 + h3 * 0.9 - h5 * 0.8 + h7) * 0.65,
        ]
    }

    fn render_ola_mode(
        &mut self,
        src: &mut PageReader<'_>,
        step: f64,
        out: &mut [[f32; 2]],
    ) -> u32 {
        let sr = if self.output_rate.is_finite() {
            self.output_rate.clamp(8000.0, 768_000.0)
        } else {
            48_000.0
        };
        let span = src.end.saturating_sub(src.start).max(1) as f64;
        let pmul =
            2.0_f64.powf(f64::from(finite(self.spec.pitch_semitones, -48.0, 48.0, 0.0)) / 12.0);
        let pos = finite(self.spec.position, 0.0, 1.0, 0.0);
        let (is_scrub, init_cur, base_win, t_step, r_step, sens) = match self.spec.mode {
            GranularMode::AdaptiveStretch(p) => {
                let cur = (f64::from(finite(p[0], 0.0, 1.0, 0.0)) * span
                    + f64::from(finite(p[1], 0.0, 60_000.0, 0.0) * 0.001 * sr))
                .rem_euclid(span);
                let win = ((finite(p[2], 4.0, 200.0, 32.0) * 0.001 * sr) as u32).clamp(64, 16_384);
                let ts = f64::from(finite(p[3], 0.1, 8.0, 1.0));
                (
                    false,
                    cur,
                    win,
                    ts,
                    (step * pmul).clamp(0.05, 16.0),
                    finite(p[4], 0.0, 1.0, 0.5),
                )
            }
            GranularMode::SpectralScrub(p) => {
                let dir = if p[0] < 0.0 { -1.0 } else { 1.0 };
                let ov = finite(p[8], 0.25, 0.9, 0.5);
                let win = ((finite(p[7], 8.0, 200.0, 40.0) * (0.6 + 0.8 * ov) * 0.001 * sr) as u32)
                    .clamp(64, 16_384);
                let ts = dir * f64::from(finite(p[1], 0.0, 4.0, 0.0));
                (
                    true,
                    f64::from(pos) * span,
                    win,
                    ts,
                    (step * pmul).clamp(0.05, 16.0) * dir,
                    0.0,
                )
            }
            _ => return 0,
        };
        let sp = match self.spec.mode {
            GranularMode::SpectralScrub(p) => p,
            _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 40.0, 0.5],
        };
        let n_mix = finite(sp[2], 0.0, 1.0, 0.2);
        let s_mix = finite(sp[3], 0.0, 2.0, 1.0);
        let t_mix = finite(sp[4], 0.0, 2.0, 0.5);
        let rate_scale = 48_000.0 / sr;
        let base_lp = (0.08 + 0.35 * (1.0 - finite(sp[5], 0.0, 1.0, 0.5))).clamp(0.05, 0.65);
        let lp_a = (1.0 - (1.0 - base_lp).powf(rate_scale)).clamp(0.005, 0.95);
        let env_a = (1.0 - 0.95_f32.powf(rate_scale)).clamp(0.001, 0.5);
        let st_ok = sp[6] >= 0.5;
        let overlap_shape = finite(sp[8], 0.25, 0.9, 0.5);
        let vhz = if is_scrub {
            220.0 + 380.0 * f64::from(pos)
        } else {
            261.63
        };
        if !self.state.initialized {
            self.state.cursor = init_cur;
            self.state.heads = [init_cur, init_cur];
            self.state.phase = [0.0, 0.35];
            self.state.initialized = true;
        }
        let vdt = (r_step.abs() * vhz / f64::from(sr)).clamp(1e-4, 0.45);
        let wlen = (base_win & !1).max(64);
        let half_w = wlen / 2;
        let mut miss = 0u32;
        for frame in out.iter_mut() {
            let st = &mut self.state;
            let p0 = st.ola_pos % wlen;
            let p1 = st.ola_pos.wrapping_add(half_w) % wlen;
            if p0 == 0 {
                st.heads[0] = st.cursor;
            }
            if p1 == 0 {
                st.heads[1] = st.cursor;
            }
            let h0 = 0.5 - 0.5 * ((p0 as f32 / wlen as f32) * TAU).cos();
            let h1 = 0.5 - 0.5 * ((p1 as f32 / wlen as f32) * TAU).cos();
            let (w0, w1) = if is_scrub {
                // WindowOverlap shapes grain crossfade taper while preserving unity COLA sum.
                let exp = (1.5 - overlap_shape).clamp(0.6, 1.25);
                let a = h0.powf(exp);
                let b = h1.powf(exp);
                let inv = 1.0 / (a + b).max(1e-6);
                (a * inv, b * inv)
            } else {
                (h0, h1)
            };
            let m0 = if is_scrub {
                ((st.cursor / span) as f32).rem_euclid(1.0)
            } else {
                ((st.heads[0] / f64::from(sr)) * 0.5).fract() as f32
            };
            let s0 = Self::read_src(src, st.heads[0], r_step, st.phase[0], m0, &mut miss);
            let s1 = Self::read_src(src, st.heads[1], r_step, st.phase[1], m0, &mut miss);
            let rl = s0[0] * w0 + s1[0] * w1;
            let rr = if st_ok { s0[1] * w0 + s1[1] * w1 } else { rl };
            let env = rl.abs().max(rr.abs());
            let tr = (env - st.env_prev).max(0.0);
            st.env_prev += (env - st.env_prev) * env_a;
            *frame = if is_scrub {
                st.lp[0] += (rl - st.lp[0]) * lp_a;
                st.lp[1] += (rr - st.lp[1]) * lp_a;
                let (dl, dr) = (rl - st.lp[0], rr - st.lp[1]);
                let nl = st.next_noise() * (0.25 + dl.abs());
                let nr = st.next_noise() * (0.25 + dr.abs());
                let tm = 0.4 + t_mix * (0.4 + tr * 4.0);
                [
                    soft_clip((st.lp[0] * s_mix + nl * n_mix + dl * tm) * 0.85),
                    soft_clip((st.lp[1] * s_mix + nr * n_mix + dr * tm) * 0.85),
                ]
            } else {
                let t_boost = 1.0 + sens * tr.min(0.5) * 0.6;
                [soft_clip(rl * t_boost), soft_clip(rr * t_boost)]
            };
            st.heads[0] += r_step;
            st.heads[1] += r_step;
            st.cursor += t_step;
            st.phase[0] = (st.phase[0] + vdt).rem_euclid(1.0);
            st.phase[1] = (st.phase[1] + vdt).rem_euclid(1.0);
            st.ola_pos = st.ola_pos.wrapping_add(1);
        }
        miss
    }

    fn render_dual_texture(
        &mut self,
        src: &mut PageReader<'_>,
        p: [f32; 20],
        step: f64,
        out: &mut [[f32; 2]],
    ) -> u32 {
        let sr = if self.output_rate.is_finite() {
            self.output_rate.clamp(8000.0, 768_000.0)
        } else {
            48_000.0
        };
        let span = src.end.saturating_sub(src.start);
        let span_f = span.max(1) as f64;
        let base_tune =
            2.0_f64.powf(f64::from(finite(self.spec.pitch_semitones, -48.0, 48.0, 0.0)) / 12.0);
        let (g1, g2) = (finite(p[0], 0.0, 2.0, 0.8), finite(p[1], 0.0, 2.0, 0.6));
        let (l1, r1) = crate::synth_cores::pan_lr(finite(p[2], -1.0, 1.0, -0.3));
        let (l2, r2) = crate::synth_cores::pan_lr(finite(p[3], -1.0, 1.0, 0.3));
        let p_step = |x: f32| {
            (step * base_tune * 2.0_f64.powf(f64::from(finite(x, -24.0, 24.0, 0.0)) / 12.0))
                .clamp(0.05, 16.0)
        };
        let (st1, st2) = (p_step(p[4]), p_step(p[5]));
        let (hp_hz, lp_hz) = (
            finite(p[6], 20.0, 18_000.0, 20.0),
            finite(p[7], 80.0, 22_000.0, 20_000.0),
        );
        let (hp_a, lp_a) = (
            (TAU * hp_hz / sr).clamp(0.001, 0.95),
            (TAU * lp_hz / sr).clamp(0.005, 0.99),
        );
        let svf_g = |f: f32, d: f32| {
            (PI * finite(f, 60.0, 16_000.0, d).min(sr * 0.42) / sr)
                .tan()
                .clamp(0.001, 4.0)
        };
        let (bp_g, bp_k) = (
            svf_g(p[8], 1200.0),
            (1.0 / finite(p[9], 0.25, 12.0, 1.5)).clamp(0.08, 4.0),
        );
        let (pk_g, pk_k) = (
            svf_g(p[12], 1000.0),
            (1.0 / finite(p[14], 0.3, 12.0, 1.5)).clamp(0.08, 4.0),
        );
        let pk_lin = 10.0_f32.powf(finite(p[13], -18.0, 18.0, 0.0) / 20.0) - 1.0;
        let (wet, w_st) = (finite(p[15], 0.0, 1.0, 1.0), finite(p[16], 0.0, 1.0, 1.0));
        if !self.state.initialized {
            let ro =
                f64::from(finite(p[18], 0.0, 1.0, 0.0) * (self.state.next_noise() * 0.5 + 0.5));
            let base = f64::from(finite(p[17], 0.0, 1.0, 0.0));
            let h0 = ((base + ro * 0.5) * span_f).rem_euclid(span_f);
            let h1 = ((base + 0.37 + ro) * span_f).rem_euclid(span_f);
            (self.state.heads, self.state.phase, self.state.initialized) =
                ([h0, h1], [0.0, 0.33], true);
        }
        let mut miss = 0u32;
        let rate_scale = 48_000.0 / sr;
        let (n1_a, n2_a) = (
            1.0 - 0.72_f32.powf(rate_scale),
            1.0 - 0.55_f32.powf(rate_scale),
        );
        let dt1 = (st1 * 180.0 / f64::from(sr)).clamp(1e-4, 0.45);
        let dt2 = (st2 * 270.0 / f64::from(sr)).clamp(1e-4, 0.45);
        for frame in out.iter_mut() {
            let st = &mut self.state;
            let (s1, s2) = if span >= 8 {
                let a = Self::read_src(src, st.heads[0], st1, st.phase[0], 0.2, &mut miss);
                let b = Self::read_src(src, st.heads[1], st2, st.phase[1], 0.8, &mut miss);
                (a, b)
            } else {
                let (n1, n2) = (st.next_noise(), st.next_noise());
                st.lp[2] += (n1 - st.lp[2]) * n1_a;
                st.lp[3] += (n2 - st.lp[3]) * n2_a;
                let t1 = (st.phase[0] as f32 * TAU).sin() * 0.35 + st.lp[2] * 0.85;
                let t2 = (st.phase[1] as f32 * TAU).sin() * 0.35 + st.lp[3] * 0.85;
                ([t1, t1], [t2, t2])
            };
            let mut y = [
                s1[0] * g1 * l1 + s2[0] * g2 * l2,
                s1[1] * g1 * r1 + s2[1] * g2 * r2,
            ];
            for ch in 0..2 {
                let (hp, lp) = (st.hp.get_mut(ch), st.lp.get_mut(ch));
                let (bp, pk) = (st.bp.get_mut(ch), st.pk.get_mut(ch));
                if let (Some(yv), Some(hp), Some(lp), Some(bp), Some(pk)) =
                    (y.get_mut(ch), hp, lp, bp, pk)
                {
                    let d_in = *yv;
                    *hp += (d_in - *hp) * hp_a;
                    let hpo = if hp_hz > 25.0 { d_in - *hp } else { d_in };
                    *lp += (hpo - *lp) * lp_a;
                    let mut sig = if lp_hz < 19_500.0 { *lp } else { hpo };
                    if p[10] >= 0.5 {
                        sig = svf_step(sig, bp, bp_g, bp_k).0 * (1.2 + 0.4 * bp_k);
                    }
                    if p[11] >= 0.5 && pk_lin.abs() > 1e-4 {
                        sig += pk_lin * pk_k * svf_step(sig, pk, pk_g, pk_k).0;
                    }
                    *yv = d_in * (1.0 - wet) + sig * wet;
                }
            }
            let (mid, side) = (0.5 * (y[0] + y[1]), 0.5 * (y[0] - y[1]) * w_st);
            *frame = [soft_clip(mid + side), soft_clip(mid - side)];
            (st.heads[0], st.heads[1]) = (st.heads[0] + st1, st.heads[1] + st2);
            st.phase[0] = (st.phase[0] + dt1).rem_euclid(1.0);
            st.phase[1] = (st.phase[1] + dt2).rem_euclid(1.0);
        }
        miss
    }
}

/// The voice's reader for one region: fills a window of source frames per
/// chunk, then interpolates within it. Grains wrap inside the region.
struct PageReader<'a> {
    region: &'a Region,
    client: &'a StreamClient,
    mix: Option<&'a Mix>,
    decoded: &'a mut Decoded,
    win: &'a mut [[f32; 2]],
    start: u64,
    end: u64,
}

impl GrainSource<()> for PageReader<'_> {
    fn read(&mut self, grain: &mut Grain<()>, out: &mut [[f32; 2]]) -> u32 {
        let step = grain.step;
        let abs = step.abs();
        let min_pos = self.start as f64;
        let max_pos = (self.end - 1) as f64;
        let region_len = (self.end - self.start) as f64;
        // Hermite at or below the recorded rate, the band-limited sinc bank
        // above it, so a grain pitched up does not fold back. A chunk's
        // window holds their taps either side.
        let bank = crate::resample::SincBank::of(abs);
        // The bank reads `padded_frames` taps from `half` before the centre.
        let (before, after) = bank.map_or((1, 2), |b| (b.half, b.padded_frames - b.half));
        let fit = ((self.win.len().saturating_sub(before + after + 4) as f64 / abs).floor()
            as usize)
            .max(1);
        let mut missing = 0;
        let mut done = 0;
        while done < out.len() {
            // A chunk ends where the grain wraps, so its window holds one
            // stretch of the source.
            let room = if step >= 0.0 {
                max_pos - grain.pos
            } else {
                grain.pos - min_pos
            };
            let to_wrap = ((room / abs).ceil() as usize).max(1);
            let count = (out.len() - done).min(fit).min(to_wrap);
            let far = grain.pos + (count - 1) as f64 * step;
            let first = grain.pos.min(far).floor() as i64 - before as i64;
            let last = grain.pos.max(far).floor() as i64 + after as i64 + 1;
            let span = usize::try_from(last - first + 1)
                .unwrap_or(0)
                .min(self.win.len());
            let Some(win) = self.win.get_mut(..span) else {
                break;
            };
            missing += fill_source(
                self.region,
                self.client,
                self.mix,
                self.decoded,
                (self.start, self.end),
                first,
                win,
            );
            let origin = first as f64;
            for o in out.get_mut(done..done + count).unwrap_or_default() {
                *o = read_at(win, grain.pos - origin, bank);
                grain.pos += step;
            }
            // Wrap inside the region so sustained clouds never stall.
            if grain.pos >= max_pos {
                grain.pos = min_pos + (grain.pos - min_pos) % region_len;
            } else if grain.pos < min_pos {
                grain.pos = max_pos - (max_pos - grain.pos) % region_len;
            }
            done += count;
        }
        missing
    }
}

/// Fills `win` with the source frames from `first` on (it may start before
/// the sample): the region's frames, silence outside `start..end`. Returns
/// the frames not in memory.
fn fill_source(
    region: &Region,
    client: &StreamClient,
    mix: Option<&Mix>,
    decoded: &mut Decoded,
    (start, end): (u64, u64),
    first: i64,
    win: &mut [[f32; 2]],
) -> u32 {
    let len = win.len();
    let at = |frame: u64| {
        usize::try_from(
            i64::try_from(frame)
                .unwrap_or(i64::MAX)
                .saturating_sub(first),
        )
        .unwrap_or(0)
        .min(len)
    };
    let (from, to) = (at(start), at(end));
    let (head, rest) = win.split_at_mut(from);
    head.fill([0.0; 2]);
    let (body, tail) = rest.split_at_mut(to.saturating_sub(from));
    tail.fill([0.0; 2]);
    if body.is_empty() {
        return 0;
    }
    let source = u64::try_from(first.saturating_add(from as i64)).unwrap_or(0);
    region
        .sample
        .read_cached(client, source, body, mix, Some(decoded))
        .missing
}

/// The frame at window position `x`: through the sinc `bank`'s kernel when
/// there is one, Hermite otherwise; silence where the window ends.
#[inline]
pub(crate) fn read_at(
    win: &[[f32; 2]],
    x: f64,
    bank: Option<&crate::resample::SincBank>,
) -> [f32; 2] {
    if let Some(bank) = bank {
        let centre = x.round();
        return usize::try_from(centre as i64 - bank.half as i64)
            .ok()
            .and_then(|from| win.get(from..from + bank.padded_frames))
            .and_then(|taps| bank.read(taps, x - centre))
            .unwrap_or([0.0; 2]);
    }
    let b = x.floor();
    let t = (x - b) as f32;
    match usize::try_from(b as i64 - 1)
        .ok()
        .and_then(|from| win.get(from..from + 4))
    {
        Some(&[y0, y1, y2, y3]) => [
            crate::resample::hermite(y0[0], y1[0], y2[0], y3[0], t),
            crate::resample::hermite(y0[1], y1[1], y2[1], y3[1], t),
        ],
        _ => [0.0; 2],
    }
}
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::f32::consts::TAU;
    use std::sync::Arc;

    use kontra_stream::{BlobKey, Encoding, LoadRequest, MemSource, SampleFmt, Store, StoreConfig};

    use super::*;

    fn sine_region(store: &mut Store, frames: usize, hz: f32, rate: u32) -> Region {
        tone_region(store, frames, |i| (TAU * hz * i as f32 / rate as f32).sin())
    }

    /// A mono region whose frame `i` is `tone(i)`.
    fn tone_region(store: &mut Store, frames: usize, tone: impl Fn(usize) -> f32) -> Region {
        let mut bytes = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            bytes.extend_from_slice(&tone(i).to_le_bytes());
        }
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let sample = store
            .load_many_now(vec![LoadRequest {
                key: BlobKey {
                    file: "<grain-test>".into(),
                    offset: 0,
                    fmt,
                },
                source: Arc::new(MemSource::new(fmt, bytes)),
                frames: frames as u64,
                pin: std::iter::once(0..frames as u64).collect(),
            }])
            .into_iter()
            .next()
            .unwrap()
            .unwrap();
        Region {
            sample,
            start: 0,
            end: frames as u64,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        }
    }

    /// The level in dB of the `hz` component of `x` (Hann-windowed).
    fn tone_db(x: &[f32], hz: f64, rate: u32) -> f64 {
        let n = x.len() as f64;
        let w = std::f64::consts::TAU * hz / f64::from(rate);
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &v) in x.iter().enumerate() {
            let hann = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n).cos();
            let (s, c) = (w * i as f64).sin_cos();
            re += f64::from(v) * hann * c;
            im -= f64::from(v) * hann * s;
        }
        20.0 * ((re * re + im * im).sqrt() * 4.0 / n).max(1e-12).log10()
    }

    /// A grain pitched up reads through the voice's band-limited kernel: a
    /// tone the shift carries 1.5 times past Nyquist (where the voice's own
    /// reads reject it by more than 50 dB) is not folded back into the band.
    #[test]
    fn a_grain_pitched_up_an_octave_does_not_fold_back() {
        const RATE: u32 = 48_000;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        // 3 kHz plays at 6 kHz; 18 kHz would play at 36 kHz, past Nyquist,
        // and fold back to 12 kHz.
        let tone = |i: usize| {
            let t = i as f32 / RATE as f32;
            0.4 * (TAU * 3_000.0 * t).sin() + 0.4 * (TAU * 18_000.0 * t).sin()
        };
        let region = tone_region(&mut store, 48_000, tone);
        let client = store.client();
        let mut decoded = Decoded::new();
        let mut scratch = vec![[0.0; 2]; 512];
        let mut gran = Granular::new(
            GranularSpec {
                grain_ms: 40.0,
                density: 50.0,
                position: 0.3,
                pitch_semitones: 12.0,
                spread: 0.0,
                ..GranularSpec::default()
            },
            RATE,
        );
        let mut out = vec![[0.0; 2]; 32_768];
        for chunk in out.chunks_mut(256) {
            gran.render(
                &region,
                &client,
                None,
                &mut decoded,
                &mut scratch,
                1.0,
                chunk,
            );
        }
        let left: Vec<f32> = out[8_192..24_576].iter().map(|f| f[0]).collect();
        let kept = tone_db(&left, 6_000.0, RATE);
        let folded = tone_db(&left, 12_000.0, RATE);
        assert!(
            folded - kept < -50.0,
            "the folded tone is {:.1} dB under the kept one",
            kept - folded
        );
    }

    #[test]
    fn granular_renders_smooth_audible_stereo_cloud_with_spread() {
        const RATE: u32 = 48_000;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let region = sine_region(&mut store, 8192, 440.0, RATE);
        let client = store.client();
        let mut decoded = Decoded::new();
        let mut scratch = vec![[0.0; 2]; 512];

        let mut gran = Granular::new(
            GranularSpec {
                grain_ms: 40.0,
                density: 30.0,
                position: 0.25,
                pitch_semitones: 0.0,
                spread: 0.8,
                ..GranularSpec::default()
            },
            RATE,
        );
        let mut out = vec![[0.0; 2]; 4096];
        let mut missing = 0;
        for chunk in out.chunks_mut(256) {
            missing += gran.render(
                &region,
                &client,
                None,
                &mut decoded,
                &mut scratch,
                1.0,
                chunk,
            );
        }
        assert_eq!(missing, 0);
        let peak_l = out.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        let peak_r = out.iter().map(|f| f[1].abs()).fold(0.0_f32, f32::max);
        let diff = out
            .iter()
            .map(|f| (f[0] - f[1]).abs())
            .fold(0.0_f32, f32::max);
        assert!(peak_l > 0.2 && peak_l < 4.0, "peak_l={peak_l}");
        assert!(peak_r > 0.2 && peak_r < 4.0, "peak_r={peak_r}");
        assert!(
            diff > 0.05,
            "spread must produce stereo decorrelation: {diff}"
        );
    }
}
