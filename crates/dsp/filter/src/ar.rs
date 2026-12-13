//! Nonlinear Sallen-Key AR filter (`AR LP2/LP4/LP24`, `AR BP2/BP4/BP24`, `AR HP2/HP4/HP24`).

use kontra_dsp_core::{Smoother, finite_clamp, flush, flush_f32};

use crate::sallen_key::SallenKey;

const DEFAULT_CURVE: [f32; 2] = [2.065_561, 1.749_079];
const SMOOTH_TAU_S: f32 = 0.005;
const CHUNK: usize = 64;
const SMOOTH_CHUNK: usize = 16;

use crate::sallen_key::fast_tanh_f64;

/// Rational [5/4] Padé `tan(x)` for `x in [0, 0.49 * pi]` (`max_err < 1e-8`, zero `libm` calls).
#[inline(always)]
fn fast_tan_f64(x: f64) -> f64 {
    let x = x.clamp(0.0, 0.49 * std::f64::consts::PI);
    let (u, recip) = if x > std::f64::consts::FRAC_PI_4 {
        (std::f64::consts::FRAC_PI_2 - x, true)
    } else {
        (x, false)
    };
    let u2 = u * u;
    let u4 = u2 * u2;
    let (num, den) = (
        u * (945.0 - 105.0 * u2 + u4),
        945.0 - 420.0 * u2 + 15.0 * u4,
    );
    if recip { den / num } else { num / den }
}

/// Filter topology mode for [`ArFilter`] (`AR 100..=108`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArMode {
    /// Low-pass (`pole_morph` blends 2-pole LP -> 4-pole LP).
    #[default]
    Low,
    /// Band-pass (`pole_morph` blends 2-pole BP -> 4-pole BP).
    Band,
    /// High-pass (`pole_morph` blends 2-pole HP -> 4-pole HP).
    High,
}

/// Parameters for [`ArFilter`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArSettings {
    /// Pass mode (`Low`, `Band`, `High`).
    pub mode: ArMode,
    /// Continuous 2-pole (`0.0`) to 4-pole (`1.0`) slope morph (`AR_LP24/BP24/HP24`).
    pub pole_morph: f32,
    /// Cutoff/center frequency in Hz.
    pub hz: f32,
    /// Normalized resonance (`0.0..=1.0`).
    pub resonance: f32,
    /// Circuit drive into the nonlinear saturator (`>= 0.05`).
    pub drive: f32,
    /// Feedback curve parameters `[a, b]` for Sallen-Key diode/transistor shaping.
    pub curve: [f32; 2],
    /// Linear output gain.
    pub gain: f32,
}

impl Default for ArSettings {
    fn default() -> Self {
        Self {
            mode: ArMode::Low,
            pole_morph: 1.0,
            hz: 1000.0,
            resonance: 0.0,
            drive: 1.0,
            curve: DEFAULT_CURVE,
            gain: 1.0,
        }
    }
}

#[inline]
fn step_svf2(st: &mut [f64; 2], x: f64, g: f64, k: f64, drive: f64) -> Option<(f64, f64, f64)> {
    let inp = if x.is_finite() { x * drive } else { 0.0 };
    let a1 = 1.0 / (1.0 + g * (g + k));
    let (a2, a3) = (g * a1, g * g * a1);
    let v3 = inp - st[1];
    let v1 = fast_tanh_f64(a1 * st[0] + a2 * v3);
    let v2 = st[1] + a2 * st[0] + a3 * v3;
    (st[0], st[1]) = (2.0 * v1 - st[0], 2.0 * v2 - st[1]);
    if !st[0].is_finite() || !st[1].is_finite() {
        *st = [0.0; 2];
        return None;
    }
    Some((inp, v1, v2))
}

/// Nonlinear 2-pole Sallen-Key band-pass stage (1-pole HP + 1-pole LP with tanh feedback).
#[inline]
fn step_bp2(st: &mut [f64; 2], x: f64, g: f64, k: f64, drive: f64) -> f64 {
    step_svf2(st, x, g, k, drive).map_or(0.0, |(_, v1, _)| (v1 * k.max(0.1)) / drive.max(1e-6))
}

/// Nonlinear 2-pole Sallen-Key high-pass stage (true 12 dB/oct ZDF HP with tanh feedback).
#[inline]
fn step_hp2(st: &mut [f64; 2], x: f64, g: f64, k: f64, drive: f64) -> f64 {
    step_svf2(st, x, g, k, drive).map_or(0.0, |(inp, v1, v2)| (inp - k * v1 - v2) / drive.max(1e-6))
}

/// Nonlinear AR Sallen-Key 2/4-pole morphing filter (`AR LP/BP/HP 2/4/24`).
#[derive(Clone, Debug, PartialEq)]
pub struct ArFilter {
    settings: ArSettings,
    rate: f32,
    stage1_lp: SallenKey,
    stage2_lp: SallenKey,
    hp2_state: [[[f64; 2]; 2]; 2],
    bp2_state: [[f64; 2]; 2],
    hz: Smoother,
    res: Smoother,
    morph: Smoother,
    drive: Smoother,
    gain: Smoother,
}

#[inline]
fn sanitize_ar(mut s: ArSettings, rate_f: f32) -> ArSettings {
    use kontra_dsp_core::finite_clamp as fc;
    let hi = (0.48 * rate_f).max(10.0);
    s.hz = fc(s.hz, 10.0, hi, 1000.0);
    s.resonance = fc(s.resonance, 0.0, 1.0, 0.0);
    s.pole_morph = fc(s.pole_morph, 0.0, 1.0, 0.0);
    s.drive = fc(s.drive, 0.05, 64.0, 1.0);
    s.gain = fc(s.gain, 0.0, 16.0, 1.0);
    s.curve = [
        fc(s.curve[0], 0.01, 10.0, DEFAULT_CURVE[0]),
        fc(s.curve[1], 0.01, 10.0, DEFAULT_CURVE[1]),
    ];
    s
}

impl ArFilter {
    /// Creates a new [`ArFilter`] tuned to `settings` at `rate` Hz.
    #[must_use]
    pub fn new(settings: ArSettings, rate: u32) -> Self {
        let rate_f = rate.max(1) as f32;
        let s = sanitize_ar(settings, rate_f);
        let mut f = Self {
            settings: s,
            rate: rate_f,
            stage1_lp: SallenKey::new(1.0, s.curve),
            stage2_lp: SallenKey::new(1.0, s.curve),
            hp2_state: [[[0.0; 2]; 2]; 2],
            bp2_state: [[0.0; 2]; 2],
            hz: Smoother::new(s.hz, SMOOTH_TAU_S, rate_f),
            res: Smoother::new(s.resonance, SMOOTH_TAU_S, rate_f),
            morph: Smoother::new(s.pole_morph, SMOOTH_TAU_S, rate_f),
            drive: Smoother::new(s.drive, SMOOTH_TAU_S, rate_f),
            gain: Smoother::new(s.gain, SMOOTH_TAU_S, rate_f),
        };
        f.tune_stages(s.hz, s.resonance);
        f
    }

    fn tune_stages(&mut self, hz: f32, res: f32) {
        let (hz64, rate64, q) = (f64::from(hz), f64::from(self.rate), f64::from(res));
        self.stage1_lp.tune(hz64, rate64, q);
        self.stage2_lp.tune(hz64, rate64, q * 0.85);
    }

    /// Updates all settings at `rate` Hz without clearing state.
    pub fn set(&mut self, settings: ArSettings, rate: u32) {
        let rate_f = rate.max(1) as f32;
        if (rate_f - self.rate).abs() > 0.5 {
            self.rate = rate_f;
            for sm in [
                &mut self.hz,
                &mut self.res,
                &mut self.morph,
                &mut self.drive,
                &mut self.gain,
            ] {
                sm.set_tau(SMOOTH_TAU_S, rate_f);
            }
        }
        let s = sanitize_ar(settings, self.rate);
        if s.curve != self.settings.curve {
            self.stage1_lp.set_params(1.0, s.curve);
            self.stage2_lp.set_params(1.0, s.curve);
        }
        self.settings = s;
    }

    /// Updates the feedback curve `[a, b]` in place without clearing filter state.
    pub fn set_curve(&mut self, curve: [f32; 2]) {
        let curve = [
            finite_clamp(curve[0], 0.01, 10.0, DEFAULT_CURVE[0]),
            finite_clamp(curve[1], 0.01, 10.0, DEFAULT_CURVE[1]),
        ];
        if curve != self.settings.curve {
            self.settings.curve = curve;
            self.stage1_lp.set_params(1.0, curve);
            self.stage2_lp.set_params(1.0, curve);
        }
    }

    /// Sets cutoff frequency in Hz.
    pub fn set_cutoff(&mut self, hz: f32, rate: u32) {
        let mut s = self.settings;
        s.hz = hz;
        self.set(s, rate);
    }

    /// Sets resonance (`0.0..=1.0`).
    pub fn set_resonance(&mut self, resonance: f32) {
        self.settings.resonance = finite_clamp(resonance, 0.0, 1.0, 0.0);
    }

    /// Sets the 2-pole (`0.0`) to 4-pole (`1.0`) morph amount.
    pub fn set_pole_morph(&mut self, pole_morph: f32) {
        self.settings.pole_morph = finite_clamp(pole_morph, 0.0, 1.0, 0.0);
    }

    /// Sets the pass mode (`Low`, `Band`, `High`).
    pub fn set_mode(&mut self, mode: ArMode) {
        self.settings.mode = mode;
    }

    /// Sets the circuit drive (`>= 0.05`).
    pub fn set_drive(&mut self, drive: f32) {
        self.settings.drive = drive.max(0.05);
    }

    fn is_settled(&self) -> bool {
        (self.hz.get() - self.settings.hz).abs() < 1e-4
            && (self.res.get() - self.settings.resonance).abs() < 1e-5
            && (self.morph.get() - self.settings.pole_morph).abs() < 1e-5
            && (self.drive.get() - self.settings.drive).abs() < 1e-5
            && (self.gain.get() - self.settings.gain).abs() < 1e-5
    }

    fn process_block(
        &mut self,
        chunk: &mut [[f32; 2]],
        hz: f32,
        res: f32,
        morph: f32,
        drive: f64,
        gain: f32,
    ) {
        self.tune_stages(hz, res);
        let n = chunk.len();
        let mut buf2 = [[0.0f32; 2]; CHUNK];
        let mut buf4 = [[0.0f32; 2]; CHUNK];
        let (Some(b2), Some(b4)) = (buf2.get_mut(..n), buf4.get_mut(..n)) else {
            return;
        };

        match self.settings.mode {
            ArMode::Low => {
                if morph <= 1e-6 || morph >= 1.0 - 1e-6 {
                    self.stage1_lp.process(chunk, drive);
                    if morph >= 1.0 - 1e-6 {
                        self.stage2_lp.process(chunk, drive);
                    }
                    if (gain - 1.0).abs() > 1e-6 {
                        for f in chunk.iter_mut() {
                            (f[0], f[1]) = (flush_f32(f[0] * gain), flush_f32(f[1] * gain));
                        }
                    }
                    return;
                }
                b2.copy_from_slice(chunk);
                self.stage1_lp.process(b2, drive);
                b4.copy_from_slice(b2);
                self.stage2_lp.process(b4, drive);
            }
            ArMode::High => {
                let g = fast_tan_f64(std::f64::consts::PI * f64::from(hz) / f64::from(self.rate));
                let k1 = (2.0 * (1.0 - 0.90 * f64::from(res))).max(0.16);
                let k2 = (2.0 * (1.0 - 0.76 * f64::from(res))).max(0.24);
                for (dst, src) in b2.iter_mut().zip(chunk.iter()) {
                    dst[0] =
                        step_hp2(&mut self.hp2_state[0][0], f64::from(src[0]), g, k1, drive) as f32;
                    dst[1] =
                        step_hp2(&mut self.hp2_state[1][0], f64::from(src[1]), g, k1, drive) as f32;
                }
                if morph <= 1e-6 {
                    for (dst, src) in chunk.iter_mut().zip(b2.iter()) {
                        dst[0] = flush_f32(src[0] * gain);
                        dst[1] = flush_f32(src[1] * gain);
                    }
                    return;
                }
                for (dst, src) in b4.iter_mut().zip(b2.iter()) {
                    dst[0] =
                        step_hp2(&mut self.hp2_state[0][1], f64::from(src[0]), g, k2, drive) as f32;
                    dst[1] =
                        step_hp2(&mut self.hp2_state[1][1], f64::from(src[1]), g, k2, drive) as f32;
                }
            }
            ArMode::Band => {
                let g = fast_tan_f64(std::f64::consts::PI * f64::from(hz) / f64::from(self.rate));
                let k = (2.0 * (1.0 - 0.92 * f64::from(res))).max(0.16);
                for (dst, src) in b2.iter_mut().zip(chunk.iter()) {
                    dst[0] =
                        step_bp2(&mut self.bp2_state[0], f64::from(src[0]), g, k, drive) as f32;
                    dst[1] =
                        step_bp2(&mut self.bp2_state[1], f64::from(src[1]), g, k, drive) as f32;
                }
                if morph <= 1e-6 {
                    for (dst, src) in chunk.iter_mut().zip(b2.iter()) {
                        dst[0] = flush_f32(src[0] * gain);
                        dst[1] = flush_f32(src[1] * gain);
                    }
                    return;
                }
                for (dst, src) in b4.iter_mut().zip(chunk.iter()) {
                    dst[0] =
                        step_hp2(&mut self.hp2_state[0][0], f64::from(src[0]), g, k, drive) as f32;
                    dst[1] =
                        step_hp2(&mut self.hp2_state[1][0], f64::from(src[1]), g, k, drive) as f32;
                }
                self.stage2_lp.process(b4, drive);
                for frame in b4.iter_mut() {
                    frame[0] *= 2.0;
                    frame[1] *= 2.0;
                }
            }
        }

        let w2 = (1.0 - morph) * gain;
        let w4 = morph * gain;
        for ((dst, y2), y4) in chunk.iter_mut().zip(b2.iter()).zip(b4.iter()) {
            dst[0] = flush_f32(y2[0] * w2 + y4[0] * w4);
            dst[1] = flush_f32(y2[1] * w2 + y4[1] * w4);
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

        let step = if settled { CHUNK } else { SMOOTH_CHUNK };
        for chunk in io.chunks_mut(step) {
            let (hz, res, morph, drive, gain) = self.advance_smoothers(chunk.len());
            self.process_block(chunk, hz, res, morph, f64::from(drive), gain);
        }
        flush(self.bp2_state.as_flattened_mut());
        flush(self.hp2_state.as_flattened_mut().as_flattened_mut());
    }

    /// Returns the active [`ArMode`].
    #[must_use]
    #[inline]
    pub fn mode(&self) -> ArMode {
        self.settings.mode
    }

    /// Processes 4 `ArMode::Low` filters in lockstep via 8-lane AVX2+FMA SoA.
    #[inline]
    pub fn process_4_lp_batch(mut filters: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        let total = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if total == 0 {
            return;
        }
        let step = if filters.iter().all(|f| f.is_settled()) {
            CHUNK
        } else {
            SMOOTH_CHUNK
        };
        let (mut offset, mut b2_bufs) = (0, [[[0.0f32; 2]; CHUNK]; 4]);
        while offset < total {
            let n = (total - offset).min(step);
            let mut params = [(1.0f64, 0.0f32, 1.0f32); 4];
            for (f, p) in filters.iter_mut().zip(&mut params) {
                let (hz, res, morph, drive, gain) = f.advance_smoothers(n);
                f.tune_stages(hz, res);
                *p = (f64::from(drive), morph, gain);
            }
            let drives = params.map(|p| p.0);
            let any_stage2 = params.iter().any(|p| p.1 > 1e-6);
            let all_4pole = params.iter().all(|p| p.1 >= 1.0 - 1e-6);
            let [f0, f1, f2, f3] = &mut filters;
            let [i0, i1, i2, i3] = &mut io;
            if let (Some(c0), Some(c1), Some(c2), Some(c3)) = (
                i0.get_mut(offset..offset + n),
                i1.get_mut(offset..offset + n),
                i2.get_mut(offset..offset + n),
                i3.get_mut(offset..offset + n),
            ) {
                SallenKey::process_4_batch(
                    [
                        &mut f0.stage1_lp,
                        &mut f1.stage1_lp,
                        &mut f2.stage1_lp,
                        &mut f3.stage1_lp,
                    ],
                    [&mut *c0, &mut *c1, &mut *c2, &mut *c3],
                    drives,
                );
                if any_stage2 {
                    if !all_4pole {
                        for (dst, src) in b2_bufs.iter_mut().zip([&*c0, &*c1, &*c2, &*c3]) {
                            for (d, s) in dst.iter_mut().zip(src.iter()) {
                                *d = *s;
                            }
                        }
                    }
                    SallenKey::process_4_batch(
                        [
                            &mut f0.stage2_lp,
                            &mut f1.stage2_lp,
                            &mut f2.stage2_lp,
                            &mut f3.stage2_lp,
                        ],
                        [&mut *c0, &mut *c1, &mut *c2, &mut *c3],
                        drives,
                    );
                }
                for (dst, (b2, &(_, m, g))) in [c0, c1, c2, c3]
                    .into_iter()
                    .zip(b2_bufs.iter().zip(&params))
                {
                    if any_stage2 && !all_4pole {
                        let (w2, w4) = ((1.0 - m) * g, m * g);
                        for (d, y2) in dst.iter_mut().zip(b2.iter()) {
                            *d = [
                                flush_f32(y2[0] * w2 + d[0] * w4),
                                flush_f32(y2[1] * w2 + d[1] * w4),
                            ];
                        }
                    } else if (g - 1.0).abs() > 1e-6 {
                        for f in dst.iter_mut() {
                            *f = [flush_f32(f[0] * g), flush_f32(f[1] * g)];
                        }
                    }
                }
            }
            offset += n;
        }
    }

    /// Processes 8 `ArMode::Low` filters in lockstep via 16-lane AVX-512 SoA
    /// (falling back to 2x 4-voice AVX2).
    #[inline]
    pub fn process_8_lp_batch(mut filters: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        let total = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if total == 0 {
            return;
        }
        let step = if filters.iter().all(|f| f.is_settled()) {
            CHUNK
        } else {
            SMOOTH_CHUNK
        };
        let mut offset = 0usize;
        while offset < total {
            let n = (total - offset).min(step);
            let mut params = [(1.0f64, 0.0f32, 1.0f32); 8];
            for (f, p) in filters.iter_mut().zip(&mut params) {
                let (hz, res, morph, drive, gain) = f.advance_smoothers(n);
                f.tune_stages(hz, res);
                *p = (f64::from(drive), morph, gain);
            }
            let drives = params.map(|p| p.0);
            let any_stage2 = params.iter().any(|p| p.1 > 1e-6);
            let all_4pole = params.iter().all(|p| p.1 >= 1.0 - 1e-6);
            let [f0, f1, f2, f3, f4, f5, f6, f7] = &mut filters;
            let [i0, i1, i2, i3, i4, i5, i6, i7] = &mut io;
            if let (
                Some(c0),
                Some(c1),
                Some(c2),
                Some(c3),
                Some(c4),
                Some(c5),
                Some(c6),
                Some(c7),
            ) = (
                i0.get_mut(offset..offset + n),
                i1.get_mut(offset..offset + n),
                i2.get_mut(offset..offset + n),
                i3.get_mut(offset..offset + n),
                i4.get_mut(offset..offset + n),
                i5.get_mut(offset..offset + n),
                i6.get_mut(offset..offset + n),
                i7.get_mut(offset..offset + n),
            ) {
                SallenKey::process_8_batch(
                    [
                        &mut f0.stage1_lp,
                        &mut f1.stage1_lp,
                        &mut f2.stage1_lp,
                        &mut f3.stage1_lp,
                        &mut f4.stage1_lp,
                        &mut f5.stage1_lp,
                        &mut f6.stage1_lp,
                        &mut f7.stage1_lp,
                    ],
                    [
                        &mut *c0, &mut *c1, &mut *c2, &mut *c3, &mut *c4, &mut *c5, &mut *c6,
                        &mut *c7,
                    ],
                    drives,
                );
                if any_stage2 {
                    if !all_4pole {
                        let mut b2_bufs = [[[0.0f32; 2]; CHUNK]; 8];
                        for (dst, src) in b2_bufs
                            .iter_mut()
                            .zip([&*c0, &*c1, &*c2, &*c3, &*c4, &*c5, &*c6, &*c7])
                        {
                            for (d, s) in dst.iter_mut().zip(src.iter()) {
                                *d = *s;
                            }
                        }
                        SallenKey::process_8_batch(
                            [
                                &mut f0.stage2_lp,
                                &mut f1.stage2_lp,
                                &mut f2.stage2_lp,
                                &mut f3.stage2_lp,
                                &mut f4.stage2_lp,
                                &mut f5.stage2_lp,
                                &mut f6.stage2_lp,
                                &mut f7.stage2_lp,
                            ],
                            [
                                &mut *c0, &mut *c1, &mut *c2, &mut *c3, &mut *c4, &mut *c5,
                                &mut *c6, &mut *c7,
                            ],
                            drives,
                        );
                        for (dst, (b2, &(_, m, g))) in [c0, c1, c2, c3, c4, c5, c6, c7]
                            .into_iter()
                            .zip(b2_bufs.iter().zip(&params))
                        {
                            let (w2, w4) = ((1.0 - m) * g, m * g);
                            for (d, y2) in dst.iter_mut().zip(b2.iter()) {
                                *d = [
                                    flush_f32(y2[0] * w2 + d[0] * w4),
                                    flush_f32(y2[1] * w2 + d[1] * w4),
                                ];
                            }
                        }
                    } else {
                        SallenKey::process_8_batch(
                            [
                                &mut f0.stage2_lp,
                                &mut f1.stage2_lp,
                                &mut f2.stage2_lp,
                                &mut f3.stage2_lp,
                                &mut f4.stage2_lp,
                                &mut f5.stage2_lp,
                                &mut f6.stage2_lp,
                                &mut f7.stage2_lp,
                            ],
                            [
                                &mut *c0, &mut *c1, &mut *c2, &mut *c3, &mut *c4, &mut *c5,
                                &mut *c6, &mut *c7,
                            ],
                            drives,
                        );
                        for (dst, &(_, _, g)) in
                            [c0, c1, c2, c3, c4, c5, c6, c7].into_iter().zip(&params)
                        {
                            if (g - 1.0).abs() > 1e-6 {
                                for f in dst.iter_mut() {
                                    *f = [flush_f32(f[0] * g), flush_f32(f[1] * g)];
                                }
                            }
                        }
                    }
                } else {
                    for (dst, &(_, _, g)) in
                        [c0, c1, c2, c3, c4, c5, c6, c7].into_iter().zip(&params)
                    {
                        if (g - 1.0).abs() > 1e-6 {
                            for f in dst.iter_mut() {
                                *f = [flush_f32(f[0] * g), flush_f32(f[1] * g)];
                            }
                        }
                    }
                }
            }
            offset += n;
        }
    }

    #[inline]
    fn advance_smoothers(&mut self, n: usize) -> (f32, f32, f32, f32, f32) {
        if self.is_settled() {
            let s = self.settings;
            return (s.hz, s.resonance, s.pole_morph, s.drive, s.gain);
        }
        let (mut hz, mut res, mut morph, mut drive, mut gain) = (
            self.hz.get(),
            self.res.get(),
            self.morph.get(),
            self.drive.get(),
            self.gain.get(),
        );
        for _ in 0..n {
            hz = self.hz.tick(self.settings.hz);
            res = self.res.tick(self.settings.resonance);
            morph = self.morph.tick(self.settings.pole_morph);
            drive = self.drive.tick(self.settings.drive);
            gain = self.gain.tick(self.settings.gain);
        }
        (hz, res, morph, drive, gain)
    }

    /// Returns `true` when all AR filter stages are silent.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.stage1_lp.is_silent()
            && self.stage2_lp.is_silent()
            && self
                .hp2_state
                .iter()
                .flatten()
                .flatten()
                .all(|s| s.abs() < 1e-10)
            && self.bp2_state.iter().flatten().all(|s| s.abs() < 1e-10)
    }

    /// Clears all internal filter state.
    pub fn reset(&mut self) {
        self.stage1_lp.reset();
        self.stage2_lp.reset();
        self.hp2_state = [[[0.0; 2]; 2]; 2];
        self.bp2_state = [[0.0; 2]; 2];
    }
}

impl crate::Svf {
    #[must_use]
    #[inline]
    pub fn is_ar_lp_simd_eligible(&self) -> bool {
        matches!(&self.ladder, Some(crate::Kernel::Ar(ar)) if ar.mode() == ArMode::Low)
    }

    #[must_use]
    #[inline]
    pub fn is_ar_lp_linear(&self) -> bool {
        let last = usize::from(self.shape.stages.clamp(1, 3) - 1);
        self.is_ar_lp_simd_eligible() && self.shape.damping.get(last).copied().unwrap_or(2.0) >= 2.0
    }

    #[inline]
    pub fn process_4_ar_lp_batch(mut filters: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        for f in &mut filters {
            let k = f
                .shape
                .damping
                .get(usize::from(f.shape.stages.clamp(1, 3) - 1))
                .copied()
                .unwrap_or(2.0);
            if let Some(crate::Kernel::Ar(ar)) = &mut f.ladder {
                ar.set_cutoff(f.hz, f.rate.max(1.0) as u32);
                ar.set_resonance((1.0 - f64::from(k) / 2.0) as f32);
                ar.set_drive(f.shape.gain);
            }
        }
        let [f0, f1, f2, f3] = filters;
        if let (
            Some(crate::Kernel::Ar(a0)),
            Some(crate::Kernel::Ar(a1)),
            Some(crate::Kernel::Ar(a2)),
            Some(crate::Kernel::Ar(a3)),
        ) = (
            &mut f0.ladder,
            &mut f1.ladder,
            &mut f2.ladder,
            &mut f3.ladder,
        ) {
            ArFilter::process_4_lp_batch([a0, a1, a2, a3], io);
        } else {
            for (f, buf) in [f0, f1, f2, f3].into_iter().zip(io.iter_mut()) {
                f.process(buf);
            }
        }
    }

    /// Processes 8 AR lowpass SVF filters in lockstep via 16-lane AVX-512 SoA.
    #[inline]
    pub fn process_8_ar_lp_batch(mut filters: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        for f in &mut filters {
            let k = f
                .shape
                .damping
                .get(usize::from(f.shape.stages.clamp(1, 3) - 1))
                .copied()
                .unwrap_or(2.0);
            if let Some(crate::Kernel::Ar(ar)) = &mut f.ladder {
                ar.set_cutoff(f.hz, f.rate.max(1.0) as u32);
                ar.set_resonance((1.0 - f64::from(k) / 2.0) as f32);
                ar.set_drive(f.shape.gain);
            }
        }
        let [f0, f1, f2, f3, f4, f5, f6, f7] = filters;
        if let (
            Some(crate::Kernel::Ar(a0)),
            Some(crate::Kernel::Ar(a1)),
            Some(crate::Kernel::Ar(a2)),
            Some(crate::Kernel::Ar(a3)),
            Some(crate::Kernel::Ar(a4)),
            Some(crate::Kernel::Ar(a5)),
            Some(crate::Kernel::Ar(a6)),
            Some(crate::Kernel::Ar(a7)),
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
            ArFilter::process_8_lp_batch([a0, a1, a2, a3, a4, a5, a6, a7], io);
        } else {
            for (f, buf) in [f0, f1, f2, f3, f4, f5, f6, f7]
                .into_iter()
                .zip(io.iter_mut())
            {
                f.process(buf);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    fn sine_gain_db(mode: ArMode, pole_morph: f32, probe_hz: f64, res: f32, level: f32) -> f64 {
        let mut f = ArFilter::new(
            ArSettings {
                mode,
                pole_morph,
                hz: 1000.0,
                resonance: res,
                drive: 1.0,
                curve: DEFAULT_CURVE,
                gain: 1.0,
            },
            48_000,
        );
        let n = 24_000usize;
        let mut buf: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                [level * (std::f64::consts::TAU * probe_hz * i as f64 / 48_000.0).sin() as f32; 2]
            })
            .collect();
        let ref_pow: f64 = buf[n / 2..].iter().map(|s| f64::from(s[0]).powi(2)).sum();
        f.process(&mut buf);
        let out_pow: f64 = buf[n / 2..].iter().map(|s| f64::from(s[0]).powi(2)).sum();
        10.0 * (out_pow / ref_pow.max(1e-30)).log10()
    }

    #[test]
    fn lp_hp_bp_two_and_four_pole_morph_slopes() {
        let lp2_slope = sine_gain_db(ArMode::Low, 0.0, 4000.0, 0.0, 0.01)
            - sine_gain_db(ArMode::Low, 0.0, 8000.0, 0.0, 0.01);
        let lp4_slope = sine_gain_db(ArMode::Low, 1.0, 4000.0, 0.0, 0.01)
            - sine_gain_db(ArMode::Low, 1.0, 8000.0, 0.0, 0.01);
        assert!((lp2_slope - 12.0).abs() < 1.5, "lp2={lp2_slope}");
        assert!((lp4_slope - 24.0).abs() < 2.5, "lp4={lp4_slope}");

        let hp2_slope = sine_gain_db(ArMode::High, 0.0, 250.0, 0.0, 0.01)
            - sine_gain_db(ArMode::High, 0.0, 125.0, 0.0, 0.01);
        let hp4_slope = sine_gain_db(ArMode::High, 1.0, 250.0, 0.0, 0.01)
            - sine_gain_db(ArMode::High, 1.0, 125.0, 0.0, 0.01);
        assert!((hp2_slope - 12.0).abs() < 1.5, "hp2={hp2_slope}");
        assert!((hp4_slope - 24.0).abs() < 2.5, "hp4={hp4_slope}");

        let bp2_low = sine_gain_db(ArMode::Band, 0.0, 100.0, 0.3, 0.01);
        let bp4_center = sine_gain_db(ArMode::Band, 1.0, 1000.0, 0.3, 0.01);
        let bp4_low = sine_gain_db(ArMode::Band, 1.0, 100.0, 0.3, 0.01);
        let bp4_high = sine_gain_db(ArMode::Band, 1.0, 10_000.0, 0.3, 0.01);
        assert!(bp4_center > bp4_low + 30.0, "c={bp4_center} l={bp4_low}");
        assert!(bp4_center > bp4_high + 30.0, "c={bp4_center} h={bp4_high}");
        assert!(
            bp4_low < bp2_low - 6.0,
            "bp4_low={bp4_low} bp2_low={bp2_low}"
        );
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "ArFilter",
            || {
                ArFilter::new(
                    ArSettings {
                        mode: ArMode::Low,
                        pole_morph: 0.5,
                        hz: 1200.0,
                        resonance: 0.5,
                        ..ArSettings::default()
                    },
                    48_000,
                )
            },
            512,
            1e-6,
        );
    }

    #[test]
    fn fast_tanh_and_tan_match_f64_reference_below_80db() {
        let mut max_tanh_err = 0.0f64;
        for i in -20_000..=20_000 {
            let x = f64::from(i) * 0.001;
            let approx = fast_tanh_f64(x);
            let exact = x.tanh();
            assert!(approx.is_finite() && approx.abs() <= 1.0);
            max_tanh_err = max_tanh_err.max((approx - exact).abs());
        }
        assert!(max_tanh_err < 1e-4, "max_tanh_err={max_tanh_err:.3e}");

        let mut max_tan_err = 0.0f64;
        for i in 0..=4800 {
            let x = f64::from(i) * 1e-4 * std::f64::consts::PI;
            let approx = fast_tan_f64(x);
            let exact = x.tan();
            let rel = (approx - exact).abs() / exact.abs().max(1.0);
            max_tan_err = max_tan_err.max(rel);
        }
        assert!(max_tan_err < 1e-5, "max_tan_err={max_tan_err:.3e}");
    }

    #[test]
    fn ar_lp_4voice_batch_matches_single_voice_settled_and_morphed() {
        let settings = [
            ArSettings {
                mode: ArMode::Low,
                pole_morph: 0.0,
                hz: 800.0,
                resonance: 0.0,
                drive: 1.0,
                ..ArSettings::default()
            },
            ArSettings {
                mode: ArMode::Low,
                pole_morph: 1.0,
                hz: 1600.0,
                resonance: 0.65,
                drive: 1.4,
                ..ArSettings::default()
            },
            ArSettings {
                mode: ArMode::Low,
                pole_morph: 0.45,
                hz: 2400.0,
                resonance: 0.5,
                drive: 1.2,
                ..ArSettings::default()
            },
            ArSettings {
                mode: ArMode::Low,
                pole_morph: 0.8,
                hz: 600.0,
                resonance: 0.8,
                drive: 1.1,
                ..ArSettings::default()
            },
        ];
        let mut batched: [ArFilter; 4] =
            std::array::from_fn(|i| ArFilter::new(settings[i], 48_000));
        let mut single = batched.clone();
        let mut bufs_b: [Vec<[f32; 2]>; 4] = std::array::from_fn(|v| {
            (0..256)
                .map(|n| {
                    let t = n as f64 / 48_000.0;
                    let f = 140.0 * (v + 1) as f64;
                    [
                        0.4 * (std::f64::consts::TAU * f * t).sin() as f32,
                        0.3 * (std::f64::consts::TAU * f * 1.3 * t).cos() as f32,
                    ]
                })
                .collect()
        });
        let mut bufs_s = bufs_b.clone();
        for (f, b) in single.iter_mut().zip(bufs_s.iter_mut()) {
            f.process(b);
        }
        let [f0, f1, f2, f3] = &mut batched;
        let [b0, b1, b2, b3] = &mut bufs_b;
        ArFilter::process_4_lp_batch([f0, f1, f2, f3], [b0, b1, b2, b3]);
        for v in 0..4 {
            let max_err = bufs_b[v]
                .iter()
                .flatten()
                .zip(bufs_s[v].iter().flatten())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(max_err < 1e-4, "ar voice {v} max_err={max_err:.3e}");
        }
    }
}
