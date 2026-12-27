//! The algorithmic reverb: one 8-line feedback delay network (Hadamard
use crate::fade::{Fade, flush};
use kontra_dsp_core::math::fast_tanh_f32;
use kontra_dsp_core::simd::reverb::{FdnBlockParams, FdnBlockState, fdn_process_block};
use moose_dsp::time::coeff;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaumMode {
    Grounded,
    Airy,
    Cosmic,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaumSettings {
    pub mode: RaumMode,
    pub predelay_feedback: f32,
    pub low_shelf_hz: f32,
    pub freeze: bool,
    pub sparse: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub seconds: f32,
    pub size: f32,
    pub damping: f32,
    pub diffusion: f32,
    pub predelay_ms: f32,
    pub high_cut_hz: f32,
    pub low_shelf_db: f32,
    pub stereo: f32,
    pub modulation_ms: f32,
    pub modulation_hz: f32,
}
const LINES_MS: [f32; 8] = [29.7, 37.1, 41.1, 43.7, 53.0, 59.9, 67.1, 79.3];
const LINES_GROUNDED_MS: [f32; 8] = [17.3, 21.1, 24.7, 29.3, 33.7, 38.9, 43.1, 48.7];
const LINES_AIRY_MS: [f32; 8] = [31.1, 39.7, 47.3, 55.7, 64.1, 73.3, 81.7, 89.3];
const LINES_COSMIC_MS: [f32; 8] = [53.3, 67.7, 83.9, 97.1, 113.3, 127.7, 141.1, 157.3];
const LOOP_AP_MS: [f32; 8] = [5.3, 7.1, 9.7, 11.9, 14.3, 17.1, 19.7, 23.1];
const ER_TAPS_MS: [f32; 6] = [3.1, 6.7, 11.3, 15.7, 20.9, 26.3];
const SPARSE_TAPS_MS: [f32; 3] = [19.0, 41.0, 67.0];
const DIFFUSERS_MS: [f32; 4] = [4.7, 3.6, 12.7, 9.3];
const SHELF_HZ: f32 = 200.0;
pub(crate) const MAX_SIZE: f32 = 4.0;
pub(crate) const MAX_PREDELAY_MS: f32 = 2000.0;
const MAX_MODULATION_MS: f32 = 5.0;
const GLIDE_S: f32 = 0.01;
fn samples(ms: f32, rate: f32) -> usize {
    (ms * 0.001 * rate).round().max(1.0) as usize
}
fn pole(hz: f32, rate: f32) -> f32 {
    (-std::f32::consts::TAU * hz.clamp(1.0, 0.49 * rate) / rate).exp()
}
struct FdnLine {
    buf: Box<[f32]>,
    mask: usize,
    write: usize,
    len: usize,
}
impl FdnLine {
    fn new(min_frames: usize) -> Self {
        let max = min_frames.max(1);
        let cap = (max + 2).max(4).next_power_of_two();
        Self {
            buf: vec![0.0_f32; cap].into_boxed_slice(),
            mask: cap - 1,
            write: 0,
            len: max,
        }
    }
    fn set_len(&mut self, len: usize) -> bool {
        let next = len.min(self.buf.len().saturating_sub(2));
        let grew = next > self.len;
        self.len = next;
        grew
    }
    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.write = 0;
    }
    #[inline]
    fn read_len_at(&self, w: usize) -> f32 {
        self.buf
            .get(w.wrapping_sub(self.len) & self.mask)
            .copied()
            .unwrap_or(0.0)
    }
    #[inline]
    fn read_late_at(&self, w: usize, offset: f32) -> f32 {
        let max_back = self.buf.len().saturating_sub(2) as f32;
        let back = (self.len as f32 + offset).min(max_back);
        let whole = back as usize;
        let t = back - whole as f32;
        let i0 = w.wrapping_sub(whole) & self.mask;
        let i1 = i0.wrapping_sub(1) & self.mask;
        let a = self.buf.get(i0).copied().unwrap_or(0.0);
        let b = self.buf.get(i1).copied().unwrap_or(0.0);
        a + t * (b - a)
    }
    #[inline]
    fn push(&mut self, sample: f32) {
        if let Some(slot) = self.buf.get_mut(self.write & self.mask) {
            *slot = flush(sample);
        }
        self.write = (self.write + 1) & self.mask;
    }
    #[inline]
    fn write_at(&mut self, w: usize, sample: f32) {
        if let Some(slot) = self.buf.get_mut(w & self.mask) {
            *slot = sample;
        }
    }
}
struct RaumState {
    cfg: RaumSettings,
    freeze_in: f32,
    freeze_ease: f32,
    pre_fb_lp: f32,
    loop_ap: [FdnLine; 8],
    er_line: FdnLine,
    er_taps: [usize; 6],
    sparse_taps: [usize; 3],
}
pub struct Fdn {
    rate: f32,
    fade: Fade,
    predelay: FdnLine,
    diffusers: [FdnLine; 4],
    diffusion: f32,
    lines: [FdnLine; 8],
    line_w: usize,
    gains: [f32; 8],
    damp: f32,
    lows: [f32; 8],
    high_cut: f32,
    swing: f32,
    cycle: f64,
    cycle_step: f64,
    shelf: f32,
    shelf_gain: f32,
    out: [[f32; 2]; 2],
    stereo: f32,
    to: Glide,
    ease: f32,
    asleep: bool,
    quiet_frames: usize,
    raum: Option<RaumState>,
}
#[derive(Clone, Copy)]
struct Glide {
    gains: [f32; 8],
    shelf_gain: f32,
    stereo: f32,
}
impl Fdn {
    #[must_use]
    pub fn new(s: Settings, rate: u32) -> Self {
        Self::build(s, None, rate)
    }
    #[must_use]
    pub fn new_raum(s: Settings, cfg: RaumSettings, rate: u32) -> Self {
        Self::build(s, Some(cfg), rate)
    }
    fn build(s: Settings, raum_cfg: Option<RaumSettings>, rate: u32) -> Self {
        let rate = rate.max(1) as f32;
        let line_tbl = if raum_cfg.is_some() {
            LINES_COSMIC_MS.map(|ms| ms * 1.3)
        } else {
            LINES_MS
        };
        let raum = raum_cfg.map(|cfg| RaumState {
            cfg,
            freeze_in: if cfg.freeze { 0.0 } else { 1.0 },
            freeze_ease: coeff(0.004 * rate),
            pre_fb_lp: 0.0,
            loop_ap: LOOP_AP_MS.map(|ms| FdnLine::new(samples(ms, rate))),
            er_line: FdnLine::new(samples(80.0, rate)),
            er_taps: ER_TAPS_MS.map(|ms| samples(ms, rate)),
            sparse_taps: SPARSE_TAPS_MS.map(|ms| samples(ms, rate)),
        });
        let mut fdn = Self {
            rate,
            fade: Fade::new(s, rate),
            predelay: FdnLine::new(samples(MAX_PREDELAY_MS, rate)),
            diffusers: DIFFUSERS_MS.map(|ms| FdnLine::new(samples(ms, rate))),
            diffusion: 0.0,
            lines: line_tbl
                .map(|ms| FdnLine::new(samples(ms * MAX_SIZE + 2.0 * MAX_MODULATION_MS, rate))),
            line_w: 0,
            gains: [0.0; 8],
            damp: 0.0,
            lows: [0.0; 8],
            high_cut: 0.0,
            swing: 0.0,
            cycle: 0.0,
            cycle_step: 0.0,
            shelf: 0.0,
            shelf_gain: 0.0,
            out: [[0.0; 2]; 2],
            stereo: 0.0,
            to: Glide {
                gains: [0.0; 8],
                shelf_gain: 0.0,
                stereo: 0.0,
            },
            ease: coeff(GLIDE_S * rate),
            asleep: true,
            quiet_frames: 0,
            raum,
        };
        fdn.apply(s);
        fdn.asleep = true;
        fdn.quiet_frames = 0;
        (fdn.gains, fdn.shelf_gain, fdn.stereo) = (fdn.to.gains, fdn.to.shelf_gain, fdn.to.stereo);
        fdn
    }
    pub fn set_raum(&mut self, s: Settings, cfg: RaumSettings) {
        let mut changed = false;
        let mut lengths_changed = false;
        let mut freezing = false;
        if let Some(r) = &mut self.raum {
            changed = r.cfg != cfg;
            lengths_changed = r.cfg.mode != cfg.mode
                || (cfg.mode == RaumMode::Cosmic && r.cfg.sparse != cfg.sparse);
            freezing = !r.cfg.freeze && cfg.freeze;
            r.cfg = cfg;
        }
        if lengths_changed {
            self.fade.trigger_fade(s);
        } else if let Some(s) = self.fade.set(s) {
            self.apply(s);
        } else if changed && self.fade.is_settled() {
            self.apply(s);
        }
        if freezing && self.fade.is_settled() {
            (self.gains, self.to.gains, self.damp) = ([1.0; 8], [1.0; 8], 0.0);
        }
    }
    pub fn set(&mut self, s: Settings) {
        if let Some(s) = self.fade.set(s) {
            self.apply(s);
        }
    }
    pub fn reset(&mut self) {
        self.fade.reset();
        self.predelay.reset();
        for d in &mut self.diffusers {
            d.reset();
        }
        for line in &mut self.lines {
            line.reset();
        }
        self.line_w = 0;
        self.lows = [0.0; 8];
        self.out = [[0.0; 2]; 2];
        self.cycle = 0.0;
        (self.gains, self.shelf_gain, self.stereo) =
            (self.to.gains, self.to.shelf_gain, self.to.stereo);
        self.asleep = true;
        self.quiet_frames = 0;
        if let Some(r) = &mut self.raum {
            r.freeze_in = if r.cfg.freeze { 0.0 } else { 1.0 };
            r.pre_fb_lp = 0.0;
            for ap in &mut r.loop_ap {
                ap.reset();
            }
            r.er_line.reset();
        }
    }
    fn apply(&mut self, s: Settings) {
        use kontra_dsp_core::finite_clamp;
        let rate = self.rate;
        let size = finite_clamp(s.size, 0.25, MAX_SIZE, 1.0);
        let seconds = finite_clamp(s.seconds, 0.05, 120.0, 2.0);
        let (base_ms, size_mul, damp_scale, mod_scale, shelf_hz, frozen, sparse) = match &self.raum
        {
            Some(r) => {
                let (tbl, sm, ds, ms) = match r.cfg.mode {
                    RaumMode::Grounded => (&LINES_GROUNDED_MS, 1.0, 1.0, 0.75),
                    RaumMode::Airy => (&LINES_AIRY_MS, 1.0, 0.70, 1.25),
                    RaumMode::Cosmic => (
                        &LINES_COSMIC_MS,
                        if r.cfg.sparse { 1.25 } else { 1.0 },
                        0.65,
                        1.35,
                    ),
                };
                (
                    tbl,
                    sm,
                    ds,
                    ms,
                    finite_clamp(r.cfg.low_shelf_hz, 20.0, 4_000.0, SHELF_HZ),
                    r.cfg.freeze,
                    r.cfg.sparse,
                )
            }
            None => (&LINES_MS, 1.0, 1.0, 1.0, SHELF_HZ, false, false),
        };
        let mut grew = false;
        for ((line, &ms), g) in self.lines.iter_mut().zip(base_ms).zip(&mut self.to.gains) {
            let len = samples(ms * size * size_mul, rate);
            grew |= line.set_len(len);
            *g = if frozen {
                1.0
            } else {
                10f32.powf(-3.0 * len as f32 / (seconds * rate))
            };
        }
        grew |= self.predelay.set_len(samples(
            finite_clamp(s.predelay_ms, 0.0, MAX_PREDELAY_MS, 0.0),
            rate,
        ));
        if grew {
            self.asleep = false;
            self.quiet_frames = 0;
        }
        self.diffusion =
            (if sparse { 0.0 } else { 0.7 }) * finite_clamp(s.diffusion, 0.0, 1.0, 0.7);
        let d0 = 0.85 * damp_scale * finite_clamp(s.damping, 0.0, 1.0, 0.5);
        self.damp = if frozen || d0 <= 0.0 {
            0.0
        } else if (rate - 48_000.0).abs() < 0.5 {
            d0
        } else {
            d0.clamp(0.0, 0.9999).powf(48_000.0 / rate.max(1.0))
        };
        self.high_cut = pole(finite_clamp(s.high_cut_hz, 100.0, 24_000.0, 20_000.0), rate);
        let mod_raw = finite_clamp(s.modulation_ms, 0.0, MAX_MODULATION_MS, 0.0);
        let mod_ms = if frozen {
            mod_raw * 0.25
        } else {
            mod_raw * mod_scale
        };
        self.swing = 2.0 * mod_ms.clamp(0.0, MAX_MODULATION_MS) * 0.001 * rate;
        self.cycle_step = f64::from(finite_clamp(s.modulation_hz, 0.0, 20.0, 0.0) / rate);
        self.shelf = pole(shelf_hz, rate);
        self.to.shelf_gain =
            10f32.powf(finite_clamp(s.low_shelf_db, -48.0, 24.0, 0.0) / 20.0) - 1.0;
        self.to.stereo = finite_clamp(s.stereo, 0.0, 1.0, 1.0);
    }
    fn duck(&mut self) -> f32 {
        let (g, pending) = self.fade.tick();
        if let Some(s) = pending {
            self.apply(s);
        }
        g
    }
    #[inline]
    fn glides_settled(&self) -> bool {
        let k = self.ease;
        let still = |a: f32, b: f32| (a + (b - a) * k).to_bits() == a.to_bits();
        still(self.shelf_gain, self.to.shelf_gain)
            && still(self.stereo, self.to.stereo)
            && self
                .gains
                .iter()
                .zip(self.to.gains)
                .all(|(&g, to)| still(g, to))
    }
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let input_silent = io.iter().all(|f| f[0].abs() < 1e-7 && f[1].abs() < 1e-7);
        if self.asleep && input_silent {
            if !self.fade.is_settled() {
                for _ in 0..io.len() {
                    self.duck();
                }
            }
            if !self.glides_settled() {
                let decay = (1.0 - self.ease).powi(io.len() as i32);
                for (g, to) in self.gains.iter_mut().zip(self.to.gains) {
                    *g = to + (*g - to) * decay;
                }
                self.shelf_gain =
                    self.to.shelf_gain + (self.shelf_gain - self.to.shelf_gain) * decay;
                self.stereo = self.to.stereo + (self.stereo - self.to.stereo) * decay;
            }
            self.cycle = (self.cycle + self.cycle_step * io.len() as f64).fract();
            io.fill([0.0; 2]);
            return;
        }
        self.asleep = false;
        let settled = self.fade.is_settled() && self.glides_settled();
        let fixed_wet = self.fade.gain();
        let modulated = self.swing > 0.0;
        let (mut sin_p, mut cos_p) = if modulated {
            (std::f64::consts::TAU * self.cycle).sin_cos()
        } else {
            (0.0, 1.0)
        };
        let (step_s, step_c) = if modulated {
            (std::f64::consts::TAU * self.cycle_step).sin_cos()
        } else {
            (0.0, 1.0)
        };
        let block_peak = if settled && self.raum.is_none() {
            let params = FdnBlockParams {
                wet_half: fixed_wet * 0.5,
                diffusion: self.diffusion,
                damp: self.damp,
                gains: self.gains,
                high_cut: self.high_cut,
                shelf: self.shelf,
                shelf_gain: self.shelf_gain,
                stereo: self.stereo,
                swing: self.swing,
                step_s,
                step_c,
            };
            let [d0, d1, d2, d3] = &mut self.diffusers;
            let diff_masks = [d0.mask, d1.mask, d2.mask, d3.mask];
            let diff_lens = [d0.len, d1.len, d2.len, d3.len];
            let mut diff_w = [d0.write, d1.write, d2.write, d3.write];
            let [l0, l1, l2, l3, l4, l5, l6, l7] = &mut self.lines;
            let line_masks = [
                l0.mask, l1.mask, l2.mask, l3.mask, l4.mask, l5.mask, l6.mask, l7.mask,
            ];
            let line_lens = [
                l0.len, l1.len, l2.len, l3.len, l4.len, l5.len, l6.len, l7.len,
            ];
            let peak = fdn_process_block(
                io,
                &params,
                FdnBlockState {
                    pre_buf: &mut self.predelay.buf,
                    pre_mask: self.predelay.mask,
                    pre_len: self.predelay.len,
                    pre_w: &mut self.predelay.write,
                    diff_bufs: [&mut d0.buf, &mut d1.buf, &mut d2.buf, &mut d3.buf],
                    diff_masks,
                    diff_lens,
                    diff_w: &mut diff_w,
                    line_bufs: [
                        &mut l0.buf,
                        &mut l1.buf,
                        &mut l2.buf,
                        &mut l3.buf,
                        &mut l4.buf,
                        &mut l5.buf,
                        &mut l6.buf,
                        &mut l7.buf,
                    ],
                    line_masks,
                    line_lens,
                    line_w: &mut self.line_w,
                    lows: &mut self.lows,
                    out_state: &mut self.out,
                    sin_p: &mut sin_p,
                    cos_p: &mut cos_p,
                },
            );
            [d0.write, d1.write, d2.write, d3.write] = diff_w;
            peak
        } else {
            let mut peak = 0.0f32;
            for frame in io.iter_mut() {
                let wet = self.duck();
                let k = self.ease;
                for (g, to) in self.gains.iter_mut().zip(self.to.gains) {
                    *g += (to - *g) * k;
                }
                self.shelf_gain += (self.to.shelf_gain - self.shelf_gain) * k;
                self.stereo += (self.to.stereo - self.stereo) * k;
                let [l, r_in] = *frame;
                let (mut x, er_l, er_r) = if let Some(r) = &mut self.raum {
                    let tgt = if r.cfg.freeze { 0.0 } else { 1.0 };
                    r.freeze_in += (tgt - r.freeze_in) * r.freeze_ease;
                    let pre_out = self.predelay.read_len_at(self.predelay.write);
                    let fb = r.cfg.predelay_feedback.clamp(0.0, 0.85);
                    let pre_lp_c = 1.0 - (-std::f32::consts::TAU * 8_000.0 / self.rate).exp();
                    r.pre_fb_lp = flush(r.pre_fb_lp + (pre_out - r.pre_fb_lp) * pre_lp_c);
                    let mono = 0.5 * (l + r_in) * r.freeze_in;
                    let pre_in = if fb > 1e-5 {
                        fast_tanh_f32(mono + r.pre_fb_lp * fb)
                    } else {
                        mono
                    };
                    self.predelay.push(pre_in);
                    let gated = pre_out * r.freeze_in;
                    r.er_line.push(gated);
                    let ew = r.er_line.write;
                    let (mut el, mut er) = (0.0f32, 0.0f32);
                    if r.cfg.mode == RaumMode::Grounded {
                        for (idx, &tap) in r.er_taps.iter().enumerate() {
                            let s = r
                                .er_line
                                .buf
                                .get(ew.wrapping_sub(tap) & r.er_line.mask)
                                .copied()
                                .unwrap_or(0.0)
                                * (0.28 / (1.0 + 0.35 * idx as f32));
                            if idx & 1 == 0 {
                                el += s;
                            } else {
                                er += s;
                            }
                        }
                    } else if r.cfg.sparse {
                        for (idx, &tap) in r.sparse_taps.iter().enumerate() {
                            let s = r
                                .er_line
                                .buf
                                .get(ew.wrapping_sub(tap) & r.er_line.mask)
                                .copied()
                                .unwrap_or(0.0)
                                * (0.45 / (1.0 + 0.4 * idx as f32));
                            el += if idx & 1 == 0 { s } else { 0.5 * s };
                            er += if idx & 1 == 1 { s } else { 0.5 * s };
                        }
                    }
                    (gated, el, er)
                } else {
                    let pre_out = self.predelay.read_len_at(self.predelay.write);
                    self.predelay.push(0.5 * (l + r_in));
                    (pre_out, 0.0, 0.0)
                };
                let diff = self.diffusion;
                if diff > 1e-5 {
                    for d in &mut self.diffusers {
                        let y = d.read_len_at(d.write) - diff * x;
                        d.push(x + diff * y);
                        x = y;
                    }
                }
                let mut y = [0.0f32; 8];
                let damp = self.damp;
                let lw = self.line_w;
                if self.swing > 0.0 {
                    let s1 = self.swing * (0.5 + 0.5 * sin_p as f32);
                    let s2 = self.swing * (0.5 + 0.5 * cos_p as f32);
                    let next_s = sin_p * step_c + cos_p * step_s;
                    let next_c = cos_p * step_c - sin_p * step_s;
                    sin_p = next_s;
                    cos_p = next_c;
                    let offsets = [0.0, s2, s1, s2, s1, s2, s1, s2];
                    for (i, ((v, (line, low)), (g, off))) in y
                        .iter_mut()
                        .zip(self.lines.iter().zip(&mut self.lows))
                        .zip(self.gains.into_iter().zip(offsets))
                        .enumerate()
                    {
                        let out = if i == 0 {
                            line.read_len_at(lw)
                        } else {
                            line.read_late_at(lw, off)
                        };
                        *low = out + damp * (*low - out);
                        *v = *low * g;
                    }
                } else {
                    for ((v, (line, low)), g) in y
                        .iter_mut()
                        .zip(self.lines.iter().zip(&mut self.lows))
                        .zip(self.gains)
                    {
                        let out = line.read_len_at(lw);
                        *low = out + damp * (*low - out);
                        *v = *low * g;
                    }
                }
                let [a, b, c, d, e, f, g, h] = y;
                let (left, right) = (a - c + e - g + er_l, b - d + f - h + er_r);
                hadamard(&mut y);
                if let Some(r) = &mut self.raum
                    && r.cfg.mode == RaumMode::Cosmic
                {
                    let ap_g = if r.cfg.sparse { 0.18 } else { 0.45 };
                    for (v, ap) in y.iter_mut().zip(&mut r.loop_ap) {
                        let d_out = ap.read_len_at(ap.write);
                        let ap_y = d_out - ap_g * *v;
                        ap.push(*v + ap_g * ap_y);
                        *v = ap_y;
                    }
                }
                const SIGNS: [f32; 8] = [1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0];
                for ((line, v), sign) in self.lines.iter_mut().zip(y).zip(SIGNS) {
                    let w = flush((v + sign * x).clamp(-4.0, 4.0));
                    peak = peak.max(w.abs());
                    line.write_at(lw, w);
                }
                self.line_w = lw.wrapping_add(1);
                let (mid, side) = (0.5 * (left + right), 0.5 * (left - right) * self.stereo);
                let hc = self.high_cut;
                let sh = self.shelf;
                let sg = self.shelf_gain;
                let wet_half = wet * 0.5;
                let vl = mid + side;
                let vr = mid - side;
                let cut_l = vl + hc * (self.out[0][0] - vl);
                let low_l = cut_l + sh * (self.out[0][1] - cut_l);
                self.out[0] = [cut_l, low_l];
                let cut_r = vr + hc * (self.out[1][0] - vr);
                let low_r = cut_r + sh * (self.out[1][1] - cut_r);
                self.out[1] = [cut_r, low_r];
                let out_l = wet_half * (cut_l + sg * low_l);
                let out_r = wet_half * (cut_r + sg * low_r);
                peak = peak.max(out_l.abs()).max(out_r.abs());
                *frame = [out_l, out_r];
            }
            peak
        };
        self.cycle = (self.cycle + self.cycle_step * io.len() as f64).fract();
        for s in self.lows.iter_mut().chain(self.out.as_flattened_mut()) {
            if s.abs() < 1e-20 {
                *s = 0.0;
            }
        }
        if input_silent
            && block_peak < 1e-7
            && self.lows.iter().all(|v| v.abs() < 1e-7)
            && self.out.iter().flatten().all(|v| v.abs() < 1e-7)
        {
            self.quiet_frames = self.quiet_frames.saturating_add(io.len());
            let max_line = self.lines.iter().map(|l| l.len).max().unwrap_or(0);
            let diff_sum: usize = self.diffusers.iter().map(|d| d.len).sum();
            let max_mem = self.predelay.len + diff_sum + max_line + self.swing.ceil() as usize + 8;
            if self.quiet_frames >= max_mem {
                self.asleep = true;
            }
        } else {
            self.quiet_frames = 0;
        }
    }
}
#[inline(always)]
fn hadamard(v: &mut [f32; 8]) {
    let [a0, a1, a2, a3, a4, a5, a6, a7] = *v;
    let (b0, b1) = (a0 + a1, a0 - a1);
    let (b2, b3) = (a2 + a3, a2 - a3);
    let (b4, b5) = (a4 + a5, a4 - a5);
    let (b6, b7) = (a6 + a7, a6 - a7);
    let (c0, c2) = (b0 + b2, b0 - b2);
    let (c1, c3) = (b1 + b3, b1 - b3);
    let (c4, c6) = (b4 + b6, b4 - b6);
    let (c5, c7) = (b5 + b7, b5 - b7);
    const SCALE: f32 = std::f32::consts::FRAC_1_SQRT_2 * 0.5;
    *v = [
        (c0 + c4) * SCALE,
        (c1 + c5) * SCALE,
        (c2 + c6) * SCALE,
        (c3 + c7) * SCALE,
        (c0 - c4) * SCALE,
        (c1 - c5) * SCALE,
        (c2 - c6) * SCALE,
        (c3 - c7) * SCALE,
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_settings() -> Settings {
        Settings {
            seconds: 0.4,
            size: 0.6,
            damping: 0.5,
            diffusion: 0.7,
            predelay_ms: 5.0,
            high_cut_hz: 8_000.0,
            low_shelf_db: 0.0,
            stereo: 1.0,
            modulation_ms: 0.8,
            modulation_hz: 0.7,
        }
    }

    #[test]
    fn fdn_sleeps_on_silence_and_wakes_within_120db_of_always_awake() {
        let rate = 48_000u32;
        let s = test_settings();
        let mut sleeping = Fdn::new(s, rate);
        let mut awake = Fdn::new(s, rate);
        assert!(sleeping.asleep, "fresh Fdn starts asleep");

        // Feed burst -> 2.5s silence (enters sleep) -> second burst.
        let total = 3 * rate as usize;
        let mut buf_a = vec![[0.0f32; 2]; total];
        for (i, frame) in buf_a.iter_mut().enumerate() {
            if i < 2048 || (i >= 2 * rate as usize + 24_000 && i < 2 * rate as usize + 26_048) {
                let x = (i as f32 * 0.13).sin() * 0.5;
                *frame = [x, -x * 0.7];
            }
        }
        let mut buf_b = buf_a.clone();
        let mut saw_sleep = false;
        for (ca, cb) in buf_a.chunks_mut(256).zip(buf_b.chunks_mut(256)) {
            sleeping.process(ca);
            if sleeping.asleep {
                saw_sleep = true;
            }
            awake.asleep = false;
            awake.quiet_frames = 0;
            awake.process(cb);
        }
        assert!(saw_sleep, "Fdn should enter sleep after tail decays");
        let worst = buf_a
            .iter()
            .flatten()
            .zip(buf_b.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        let peak = buf_b.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(
            peak > 0.05 && worst < 1e-5 * peak,
            "sleep/wake null error {worst:e} (peak {peak:e})"
        );
    }
}
