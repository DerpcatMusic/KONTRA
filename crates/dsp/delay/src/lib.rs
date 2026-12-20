//! One modulated delay line (an echo, a chorus, a flanger) and one phaser;
use kontra_dsp_core::{Biquad, DelayLine, Side, high_pass, shelf};
use moose_dsp::time::coeff;
use std::borrow::Cow;
use std::f64::consts::TAU;
mod choir;
mod comb;
mod comb_bank;
mod dual;
mod gater;
mod mangling;
mod scanner;
mod shifter;
pub mod slice_buf;
mod tremolo;
mod wow_flutter;
pub use choir::{CHOIR_MAX_S, CHOIR_VOICES, Choir, ChoirSettings};
pub use comb::{Comb, line_frames};
pub use comb_bank::{COMB_VOICES, CombBank, CombSettings, ScanShape};
pub use dual::{DUAL_MAX_MS, DualDelay, DualDelaySettings};
pub use gater::{Gater, GaterSettings};
pub use mangling::{
    BeatMasher, BeatMasherSettings, BeatSlicer, BeatSlicerSettings, ReverseGrain,
    ReverseGrainSettings, TransposeStretch, TransposeStretchSettings,
};
pub use scanner::{SCANNER_SECTIONS, SCANNER_TAPS, Scanner, ScannerSettings};
pub use shifter::{SHIFTER_MAX_MS, Shifter, ShifterSettings};
pub use tremolo::{Tremolo, TremoloSettings, TremoloShape};
pub use wow_flutter::{WowFlutter, WowFlutterSettings};
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplikaSettings {
    pub duck_amount: f32,
    pub duck_sense: f32,
    pub duck_release: f32,
    pub shuffle: f32,
    pub feel: f32,
    pub accent: f32,
    pub diffuse: bool,
    pub diffuse_size: f32,
    pub diffuse_amount: f32,
    pub diffuse_dense: bool,
}
const DIFF_L_MS: [f32; 4] = [3.7, 7.1, 13.3, 21.7];
const DIFF_R_MS: [f32; 4] = [4.3, 8.3, 14.9, 23.9];
pub const MAX_MS: f32 = 6000.0;
const GLIDE_S: f32 = 0.02;
const SPAN: usize = 64;
const SECOND_AHEAD: f64 = 0.015;
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub ms: f32,
    pub depth_ms: f32,
    pub second_head: bool,
    pub input: [[f32; 2]; 2],
    pub feedback: [[f32; 2]; 2],
    pub output: [[f32; 2]; 2],
    pub damping_hz: f32,
    pub low_cut_hz: f32,
    pub steep_low_cut: bool,
    pub body: Cow<'static, [kontra_law::Section]>,
    pub triangle_s: Option<f32>,
    pub shape: Cow<'static, [f32]>,
    pub noise: [f32; 2],
    pub high_shelf: Option<Shelf>,
    pub spread_ms: f32,
    pub lfo_hz: f32,
    pub phase: f32,
    pub direct: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shelf {
    pub hz: f32,
    pub gain_db: f32,
    pub slope: f32,
}
fn lfo(cycles: f64) -> f32 {
    -sine(cycles) as f32
}
#[must_use]
pub fn sine(cycles: f64) -> f64 {
    let mut t = cycles - round(cycles);
    if t > 0.25 {
        t = 0.5 - t;
    } else if t < -0.25 {
        t = -0.5 - t;
    }
    let x = TAU * t;
    let x2 = x * x;
    let p = -1.0 / 39_916_800.0 * x2 + 1.0 / 362_880.0;
    let p = p * x2 - 1.0 / 5_040.0;
    let p = p * x2 + 1.0 / 120.0;
    let p = p * x2 - 1.0 / 6.0;
    x * (p * x2 + 1.0)
}
const WHOLE: f64 = 4_503_599_627_370_496.0;
fn trunc(x: f64) -> f64 {
    if x.abs() < WHOLE {
        (x as i64 as f64).copysign(x)
    } else {
        x
    }
}
fn fract(x: f64) -> f64 {
    x - trunc(x)
}
fn round(x: f64) -> f64 {
    let whole = trunc(x);
    let rest = x - whole;
    if rest >= 0.5 {
        whole + 1.0
    } else if rest <= -0.5 {
        whole - 1.0
    } else {
        whole
    }
}
fn triangle(cycles: f64) -> f32 {
    (4.0 * ((cycles + 0.25).rem_euclid(1.0) - 0.5).abs() - 1.0) as f32
}
fn averaged_triangle(cycles: f64, window: f64) -> f32 {
    if window < 1e-9 {
        return triangle(cycles);
    }
    let integral = |c: f64| {
        let u = (c + 0.25).rem_euclid(1.0);
        if u <= 0.5 {
            u - 2.0 * u * u
        } else {
            2.0 * (u - 0.5) * (u - 0.5) - u + 0.5
        }
    };
    ((integral(cycles + 0.5 * window) - integral(cycles - 0.5 * window)) / window) as f32
}
use kontra_dsp_core::flush_f32 as flush;
fn one_pole(hz: f32, rate: f32) -> f32 {
    1.0 - (-std::f32::consts::TAU * hz.max(0.0) / rate).exp()
}
fn apply(m: [[f32; 2]; 2], x: [f32; 2]) -> [f32; 2] {
    m.map(|[a, b]| a * x[0] + b * x[1])
}
#[derive(Debug)]
struct ReplikaState {
    cfg: ReplikaSettings,
    duck_env: f32,
    duck_att: f32,
    duck_rel: f32,
    ring_b: Box<[[f32; 2]]>,
    at_b: usize,
    delay_b: Option<f32>,
    diff_l: [DelayLine; 4],
    diff_r: [DelayLine; 4],
    diff_g: f32,
}
impl ReplikaState {
    fn new(cfg: ReplikaSettings, rate: f32, frames: usize) -> Self {
        let f = |ms: f32| (ms * 0.001 * rate).round().max(1.0) as usize;
        let mut st = Self {
            cfg,
            duck_env: 0.0,
            duck_att: 1.0 - (-1.0 / (0.003 * rate)).exp(),
            duck_rel: 0.0,
            ring_b: vec![[0.0; 2]; frames].into(),
            at_b: 0,
            delay_b: None,
            diff_l: DIFF_L_MS.map(|ms| DelayLine::new(f(ms * 2.2))),
            diff_r: DIFF_R_MS.map(|ms| DelayLine::new(f(ms * 2.2))),
            diff_g: 0.0,
        };
        st.retune(cfg, rate);
        st
    }
    fn retune(&mut self, cfg: ReplikaSettings, rate: f32) {
        self.cfg = cfg;
        let rel_s = 0.015 * 40.0f32.powf(cfg.duck_release.clamp(0.0, 1.0));
        self.duck_rel = 1.0 - (-1.0 / (rel_s * rate)).exp();
        let sz = 0.35 + 1.65 * cfg.diffuse_size.clamp(0.0, 1.0);
        let f = |ms: f32| (ms * 0.001 * rate).round().max(1.0) as usize;
        for (line, ms) in self.diff_l.iter_mut().zip(DIFF_L_MS) {
            line.set_len(f(ms * sz));
        }
        for (line, ms) in self.diff_r.iter_mut().zip(DIFF_R_MS) {
            line.set_len(f(ms * sz));
        }
        let base_g = 0.32 + 0.44 * cfg.diffuse_amount.clamp(0.0, 1.0);
        self.diff_g = if cfg.diffuse_dense {
            base_g
        } else {
            base_g * 0.78
        };
    }
    #[inline(always)]
    fn duck_gain(&mut self, dry: [f32; 2]) -> f32 {
        let amt = self.cfg.duck_amount.clamp(0.0, 1.0);
        if amt <= 1e-4 {
            return 1.0;
        }
        let peak = dry[0].abs().max(dry[1].abs());
        let c = if peak > self.duck_env {
            self.duck_att
        } else {
            self.duck_rel
        };
        self.duck_env = flush(self.duck_env + (peak - self.duck_env) * c);
        let thresh = 0.015 + 0.35 * (1.0 - self.cfg.duck_sense.clamp(0.0, 1.0));
        if self.duck_env <= thresh {
            1.0
        } else {
            let excess = (self.duck_env - thresh) / (thresh + 0.05);
            1.0 - amt * 0.94 * (excess / (1.0 + excess))
        }
    }
    #[inline(always)]
    fn diffuse_frame(&mut self, mut x: [f32; 2]) -> [f32; 2] {
        if !self.cfg.diffuse {
            return x;
        }
        let g = self.diff_g;
        for (l, r) in self.diff_l.iter_mut().zip(&mut self.diff_r) {
            let dl = l.read_len();
            let yl = flush(dl - g * x[0]);
            l.push(flush(x[0] + g * yl));
            x[0] = yl;
            let dr = r.read_len();
            let yr = flush(dr - g * x[1]);
            r.push(flush(x[1] + g * yr));
            x[1] = yr;
        }
        if self.cfg.diffuse_dense {
            let (l, r) = (x[0], x[1]);
            x = [0.85 * l + 0.15 * r, 0.85 * r + 0.15 * l];
        }
        x
    }
    #[inline(always)]
    fn read_b(&self, at: usize, c: usize, d: f32) -> f32 {
        let n = self.ring_b.len();
        let d = d.max(2.0).min(n.saturating_sub(3) as f32);
        let whole = d as usize;
        let t = d - whole as f32;
        let get = |back: usize| {
            let i = (at + n - back) % n;
            self.ring_b
                .get(i)
                .map_or(0.0, |f| if c == 0 { f[0] } else { f[1] })
        };
        let (ym1, y0, y1, y2) = (get(whole - 1), get(whole), get(whole + 1), get(whole + 2));
        let a = -0.5 * ym1 + 1.5 * y0 - 1.5 * y1 + 0.5 * y2;
        let b = ym1 - 2.5 * y0 + 2.0 * y1 - 0.5 * y2;
        let k = -0.5 * ym1 + 0.5 * y1;
        ((a * t + b) * t + k) * t + y0
    }
}
#[derive(Debug)]
pub struct ModDelay {
    s: Settings,
    rate: f32,
    ring: Box<[[f32; 2]]>,
    at: usize,
    delay: Option<f32>,
    glide: f32,
    damping: f32,
    low_cut: f32,
    cycle: f64,
    lp: [[f32; 2]; 2],
    hp: [[f32; 2]; 2],
    cut: Option<Biquad>,
    shelf: Option<Biquad>,
    body: [Option<Biquad>; 4],
    written: f32,
    power: [f32; 2],
    seed: u32,
    smooth: f32,
    replika: Option<ReplikaState>,
}
impl ModDelay {
    #[must_use]
    pub fn new(s: Settings, rate: u32, max_ms: f32) -> Self {
        let rate = rate as f32;
        let ms = (max_ms.max(s.ms) + s.depth_ms.abs() + s.spread_ms.abs()).clamp(0.0, MAX_MS);
        let frames = (ms * 0.001 * rate) as usize + 8;
        let mut d = Self {
            s: s.clone(),
            rate,
            ring: vec![[0.0; 2]; frames].into(),
            at: 0,
            delay: None,
            glide: coeff(GLIDE_S * rate),
            damping: 1.0,
            low_cut: 0.0,
            cycle: 0.0,
            lp: [[0.0; 2]; 2],
            hp: [[0.0; 2]; 2],
            cut: None,
            shelf: None,
            body: Default::default(),
            written: 0.0,
            power: [0.0; 2],
            seed: 0x9e37_79b9,
            smooth: coeff(0.01 * rate),
            replika: None,
        };
        d.set(s);
        d
    }
    #[must_use]
    pub fn new_replika(s: Settings, ext: ReplikaSettings, rate: u32, max_ms: f32) -> Self {
        let mut d = Self::new(s, rate, max_ms);
        d.replika = Some(ReplikaState::new(ext, d.rate, d.ring.len()));
        d
    }
    pub fn set_replika(&mut self, s: Settings, ext: ReplikaSettings) {
        self.set(s);
        if let Some(r) = &mut self.replika {
            r.retune(ext, self.rate);
        }
    }
    pub fn set(&mut self, s: Settings) {
        // A plan can be updated live (snapshot recall, scripted parameters),
        // so a delay time longer than the one it was built with must not be
        // clipped to the old ring. Grow the history in place, keeping every
        // sample the old ring still held.
        let need_ms = (s.ms.max(0.0) + s.depth_ms.abs() + s.spread_ms.abs()).clamp(0.0, MAX_MS);
        let need = (need_ms * 0.001 * self.rate) as usize + 8;
        if need > self.ring.len() {
            let old_len = self.ring.len();
            let old_at = self.at;
            let delta = need - old_len;
            let mut ring = vec![[0.0f32; 2]; need].into_boxed_slice();
            let split = old_at.min(old_len);
            if let (Some(dst), Some(src)) = (ring.get_mut(..split), self.ring.get(..split)) {
                dst.copy_from_slice(src);
            }
            if let (Some(dst), Some(src)) = (
                ring.get_mut(split + delta..split + delta + (old_len - split)),
                self.ring.get(split..old_len),
            ) {
                dst.copy_from_slice(src);
            }
            self.ring = ring;
            self.at = old_at + delta;
        }
        self.damping = one_pole(s.damping_hz, self.rate).clamp(0.0, 1.0);
        let rate = self.rate as u32;
        let steep = s.steep_low_cut && s.low_cut_hz > 0.0;
        let one_pole_hz = if s.steep_low_cut { 0.0 } else { s.low_cut_hz };
        self.low_cut = one_pole(one_pole_hz, self.rate).clamp(0.0, 1.0);
        let cut = steep.then(|| high_pass(s.low_cut_hz, 0.5, rate));
        let tone = s
            .high_shelf
            .map(|t| shelf(t.hz, t.gain_db, t.slope, Side::High, rate));
        let mut sections = s.body.iter().map(|&b| Biquad::analog(b, rate));
        let body: [Option<Biquad>; 4] = std::array::from_fn(|_| sections.next());
        self.s = s;
        let filters = [&mut self.cut, &mut self.shelf]
            .into_iter()
            .zip([cut, tone]);
        for (old, new) in filters.chain(self.body.iter_mut().zip(body)) {
            match (old, new) {
                (Some(old), Some(new)) => old.retune(&new),
                (old, new) => *old = new,
            }
        }
    }
    #[inline(always)]
    fn read(&self, at: usize, c: usize, d: f32) -> f32 {
        let n = self.ring.len();
        let d = d.max(2.0).min(n.saturating_sub(3) as f32);
        let whole = d as usize;
        let t = d - whole as f32;
        let base_raw = at + n - whole;
        let base = if base_raw >= n {
            base_raw - n
        } else {
            base_raw
        };
        let [ym1, y0, y1, y2] = if let Some(win) =
            base.checked_sub(2).and_then(|lo| self.ring.get(lo..lo + 4))
            && let &[f3, f2, f1, f0] = win
        {
            if c == 0 {
                [f0[0], f1[0], f2[0], f3[0]]
            } else {
                [f0[1], f1[1], f2[1], f3[1]]
            }
        } else {
            let at_back = |back: usize| {
                let i = at + n - back;
                self.ring
                    .get(if i >= n { i - n } else { i })
                    .map_or(0.0, |f| if c == 0 { f[0] } else { f[1] })
            };
            [
                at_back(whole - 1),
                at_back(whole),
                at_back(whole + 1),
                at_back(whole + 2),
            ]
        };
        let a = -0.5 * ym1 + 1.5 * y0 - 1.5 * y1 + 0.5 * y2;
        let b = ym1 - 2.5 * y0 + 2.0 * y1 - 0.5 * y2;
        let k = -0.5 * ym1 + 0.5 * y1;
        ((a * t + b) * t + k) * t + y0
    }
    #[must_use]
    pub fn deaf(&self) -> bool {
        self.s.input == [[0.0; 2]; 2] && self.s.direct == 0.0
    }
    #[must_use]
    pub fn memory(&self) -> usize {
        self.ring.len()
    }
    pub fn idle(&mut self, frames: usize) {
        let longest = self.ring.len().saturating_sub(3) as f32;
        let per_ms = 0.001 * self.rate;
        let target = (self.s.ms * per_ms).max(0.0).min(longest);
        let mut delay = self.delay.unwrap_or(target);
        for _ in 0..frames {
            let next = delay + (target - delay) * self.glide;
            if next == delay {
                break;
            }
            delay = next;
        }
        self.delay = Some(delay);
        let ring_len = self.ring.len().max(1);
        self.at = (self.at + frames) % ring_len;
        if let Some(r) = &mut self.replika {
            r.at_b = (r.at_b + frames) % r.ring_b.len().max(1);
            r.delay_b = Some(delay);
            let rel_s = 0.015 * 40.0f32.powf(r.cfg.duck_release.clamp(0.0, 1.0));
            r.duck_env = flush(r.duck_env * (-(frames as f32) / (rel_s * self.rate)).exp());
        }
        let step = f64::from(self.s.lfo_hz / self.rate);
        self.cycle = fract(self.cycle + step * frames as f64);
    }
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        let written = if self.replika.is_some() {
            self.run_replika(io)
        } else {
            match self.s.second_head {
                true => self.run::<2>(io),
                false => self.run::<1>(io),
            }
        };
        let held = self.lp.iter().chain(&self.hp).flatten();
        let filters = [&self.cut, &self.shelf]
            .into_iter()
            .chain(&self.body)
            .flatten();
        let ringing = filters.into_iter().any(|f| !f.is_silent());
        self.written = match ringing {
            true => f32::INFINITY,
            false => held.fold(written, |m, v| m.max(v.abs())),
        };
    }
    fn run<const H: usize>(&mut self, io: &mut [[f32; 2]]) -> f32 {
        let mut written = 0.0f32;
        for span in io.chunks_mut(SPAN) {
            written = self.span::<H>(span, written);
        }
        written
    }
    /// Fast path for a shallow static stereo alignment delay: one
    /// unmodulated wet head, unity input/output
    /// matrices, no feedback, filters, shaping or noise. Builds a contiguous
    /// window from the old ring tail plus this chunk's input, then evaluates
    /// the same cubic as [`Self::read`] without per-frame ring lookups.
    fn try_simple(&mut self, io: &mut [[f32; 2]], n: usize, mut written: f32) -> Option<f32> {
        const ID: [[f32; 2]; 2] = [[1.0, 0.0], [0.0, 1.0]];
        const ZERO2: [f32; 2] = [0.0; 2];
        if self.replika.is_some()
            || self.s.second_head
            || self.s.direct != 0.0
            || self.s.depth_ms != 0.0
            || self.s.lfo_hz != 0.0
            || self.s.input != ID
            || self.s.output != ID
            || self.s.feedback != [[0.0; 2]; 2]
            || self.s.shape.len() > 1
            || self.s.noise != ZERO2
            || self.cut.is_some()
            || self.shelf.is_some()
            || self.body.iter().any(Option::is_some)
            || self.damping != 1.0
            || self.low_cut != 0.0
            || self.hp != [[0.0; 2]; 2]
            || n == 0
        {
            return None;
        }
        let len = self.ring.len();
        let longest = len.saturating_sub(3) as f32;
        let per_ms = 0.001 * self.rate;
        let target = (self.s.ms * per_ms).max(0.0).min(longest);
        if self.delay.is_some_and(|d| d != target) {
            return None;
        }
        let spread = [-self.s.spread_ms * per_ms, self.s.spread_ms * per_ms];
        let v0 = (target + spread[0]).max(2.0).min(longest);
        let v1 = (target + spread[1]).max(2.0).min(longest);
        let (w0, w1) = (v0 as usize, v1 as usize);
        let (t0, t1) = (v0 - w0 as f32, v1 - w1 as f32);
        let prefix = w0.max(w1) + 3;
        if prefix + n > 512 || prefix > len {
            return None;
        }
        let mut buf = [[0.0f32; 2]; 512];
        if self.at >= prefix {
            let old = self.ring.get(self.at - prefix..self.at)?;
            buf.get_mut(..prefix)?.copy_from_slice(old);
        } else {
            for k in 0..prefix {
                let idx = (self.at + len - prefix + k) % len;
                if let (Some(dst), Some(src)) = (buf.get_mut(k), self.ring.get(idx)) {
                    *dst = *src;
                }
            }
        }
        let mut new = [[0.0f32; 2]; SPAN];
        for (f, frame) in io.iter().take(n).enumerate() {
            let line = [flush(frame[0]), flush(frame[1])];
            written = written.max(line[0].abs()).max(line[1].abs());
            if let Some(slot) = new.get_mut(f) {
                *slot = line;
            }
            if let Some(slot) = buf.get_mut(prefix + f) {
                *slot = line;
            }
        }
        let eval = |win: &[[f32; 2]], t: f32, c: usize| -> f32 {
            let (ym1, y0, y1, y2) = (win[3][c], win[2][c], win[1][c], win[0][c]);
            let a = -0.5 * ym1 + 1.5 * y0 - 1.5 * y1 + 0.5 * y2;
            let b = ym1 - 2.5 * y0 + 2.0 * y1 - 0.5 * y2;
            let k = -0.5 * ym1 + 0.5 * y1;
            ((a * t + b) * t + k) * t + y0
        };
        let base0 = prefix - w0 - 2;
        let base1 = prefix - w1 - 2;
        let mut lp = self.lp;
        for (f, frame) in io.iter_mut().take(n).enumerate() {
            let win0 = buf.get(base0 + f..base0 + f + 4)?;
            let win1 = buf.get(base1 + f..base1 + f + 4)?;
            let xl = eval(win0, t0, 0);
            let xr = eval(win1, t1, 1);
            let l0 = flush(lp[0][0] + (xl - lp[0][0]) * self.damping);
            let l1 = flush(lp[0][1] + (xr - lp[0][1]) * self.damping);
            lp[0] = [l0, l1];
            *frame = [l0, l1];
        }
        self.lp = lp;
        if self.at + n <= len {
            if let (Some(dst), Some(src)) = (self.ring.get_mut(self.at..self.at + n), new.get(..n))
            {
                dst.copy_from_slice(src);
            }
        } else {
            for (f, frame) in new.iter().take(n).enumerate() {
                let idx = (self.at + f) % len;
                if let Some(dst) = self.ring.get_mut(idx) {
                    *dst = *frame;
                }
            }
        }
        self.at = (self.at + n) % len;
        self.delay = Some(target);
        self.written = written;
        Some(written)
    }

    #[allow(
        clippy::indexing_slicing,
        reason = "hot DSP loop over fixed-size per-channel/per-line arrays and span-sized buffers"
    )]
    fn span<const H: usize>(&mut self, io: &mut [[f32; 2]], written: f32) -> f32 {
        let n = io.len().min(SPAN);
        if H == 1
            && let Some(w) = self.try_simple(io, n, written)
        {
            return w;
        }
        self.span_generic::<H>(io, written)
    }

    #[allow(
        clippy::indexing_slicing,
        reason = "hot DSP loop over fixed-size per-channel/per-line arrays and span-sized buffers"
    )]
    fn span_generic<const H: usize>(&mut self, io: &mut [[f32; 2]], mut written: f32) -> f32 {
        let n = io.len().min(SPAN);
        let per_ms = 0.001 * self.rate;
        let len = self.ring.len();
        let longest = len.saturating_sub(3) as f32;
        let target = (self.s.ms * per_ms).max(0.0).min(longest);
        let mut delay = self.delay.unwrap_or(target);
        let swing = self.s.depth_ms * per_ms;
        let spread = [-self.s.spread_ms * per_ms, self.s.spread_ms * per_ms];
        let step = f64::from(self.s.lfo_hz / self.rate);
        let phase_r = f64::from(self.s.phase);
        let window = self
            .s
            .triangle_s
            .map(|t| f64::from(t.max(0.0) * self.s.lfo_hz));
        let mut d = [[[0f32; SPAN]; 2]; H];
        let mut nearest = f32::INFINITY;
        let mut cycle = self.cycle;
        if swing == 0.0 {
            for f in 0..n {
                delay += (target - delay) * self.glide;
                let bases = [delay, delay * 0.5];
                for h in 0..H {
                    let b = bases[h];
                    let v0 = (b + spread[0]).max(2.0).min(longest);
                    let v1 = (b + spread[1]).max(2.0).min(longest);
                    nearest = nearest.min(v0).min(v1);
                    d[h][0][f] = v0;
                    d[h][1][f] = v1;
                }
                cycle = fract(cycle + step);
            }
        } else if window.is_none() && H == 2 {
            for f in 0..n {
                delay += (target - delay) * self.glide;
                let s4 = kontra_dsp_core::simd::fx::sine_4_f64([
                    cycle,
                    cycle + phase_r,
                    cycle + SECOND_AHEAD,
                    cycle + phase_r + SECOND_AHEAD,
                ]);
                let b0 = delay;
                let b1 = delay * 0.5;
                let v00 = (b0 + spread[0] - swing * (-s4[0] as f32))
                    .max(2.0)
                    .min(longest);
                let v01 = (b0 + spread[1] - swing * (-s4[1] as f32))
                    .max(2.0)
                    .min(longest);
                let v10 = (b1 + spread[0] - swing * (-s4[2] as f32))
                    .max(2.0)
                    .min(longest);
                let v11 = (b1 + spread[1] - swing * (-s4[3] as f32))
                    .max(2.0)
                    .min(longest);
                nearest = nearest.min(v00).min(v01).min(v10).min(v11);
                d[0][0][f] = v00;
                d[0][1][f] = v01;
                d[1][0][f] = v10;
                d[1][1][f] = v11;
                cycle = fract(cycle + step);
            }
        } else {
            let offsets = [0.0, phase_r];
            for f in 0..n {
                delay += (target - delay) * self.glide;
                let all = [(delay, 0.0), (delay * 0.5, SECOND_AHEAD)];
                for (d_h, &(base, ahead)) in d.iter_mut().zip(&all) {
                    for ((d_c, offset), sp) in d_h.iter_mut().zip(offsets).zip(spread) {
                        let at = cycle + offset + ahead;
                        let sway =
                            swing * window.map_or_else(|| lfo(at), |w| averaged_triangle(at, w));
                        let v = (base + sp - sway).max(2.0).min(longest);
                        nearest = nearest.min(v);
                        d_c[f] = v;
                    }
                }
                cycle = fract(cycle + step);
            }
        }
        self.cycle = cycle;
        self.delay = Some(delay);
        let ahead = nearest >= (n + 1) as f32;
        let mut x = [[[0f32; SPAN]; 2]; H];
        if ahead {
            let at0 = self.at;
            for h in 0..H {
                for c in 0..2 {
                    for f in 0..n {
                        let ai = at0 + f;
                        x[h][c][f] =
                            self.read(if ai >= len { ai - len } else { ai }, c, d[h][c][f]);
                    }
                }
            }
        }
        let mut lp = self.lp;
        let mut hp = self.hp;
        let damping = self.damping;
        let low_cut = self.low_cut;
        let has_filters =
            self.cut.is_some() || self.shelf.is_some() || self.body.iter().any(Option::is_some);
        let inp_m = self.s.input;
        let fb_m = self.s.feedback;
        let out_m = self.s.output;
        let direct = self.s.direct;
        let mut at_idx = self.at;
        for (f, frame) in io.iter_mut().enumerate().take(n) {
            let mut y = [0.0f32; 2];
            for h in 0..H {
                let xl = if ahead {
                    x[h][0][f]
                } else {
                    self.read(at_idx, 0, d[h][0][f])
                };
                let xr = if ahead {
                    x[h][1][f]
                } else {
                    self.read(at_idx, 1, d[h][1][f])
                };
                let l0 = flush(lp[h][0] + (xl - lp[h][0]) * damping);
                let h0 = flush(hp[h][0] + (l0 - hp[h][0]) * low_cut);
                let l1 = flush(lp[h][1] + (xr - lp[h][1]) * damping);
                let h1 = flush(hp[h][1] + (l1 - hp[h][1]) * low_cut);
                lp[h] = [l0, l1];
                hp[h] = [h0, h1];
                y[0] += l0 - h0;
                y[1] += l1 - h1;
            }
            if has_filters {
                self.filter_head(&mut y);
            }
            let [a, b] = apply(inp_m, *frame);
            let [c, d_fb] = apply(fb_m, y);
            let mut line = [a + c, b + d_fb];
            self.shape_and_noise(&mut line);
            written = written.max(line[0].abs()).max(line[1].abs());
            if let Some(slot) = self.ring.get_mut(at_idx) {
                *slot = line;
            }
            at_idx += 1;
            if at_idx >= len {
                at_idx = 0;
            }
            let [l, r] = apply(out_m, y);
            *frame = [l + direct * frame[0], r + direct * frame[1]];
        }
        self.at = at_idx;
        self.lp = lp;
        self.hp = hp;
        written
    }
    #[inline(always)]
    fn filter_head(&mut self, y: &mut [f32; 2]) {
        if let Some(filt) = &mut self.cut {
            filt.process(std::slice::from_mut(y));
        }
        if let Some(filt) = &mut self.shelf {
            filt.process(std::slice::from_mut(y));
        }
        for filt in self.body.iter_mut().flatten() {
            filt.process(std::slice::from_mut(y));
        }
    }
    #[inline(always)]
    fn shape_and_noise(&mut self, line: &mut [f32; 2]) {
        let has_shape = self.s.shape.len() > 1;
        let [noise_level, noise_power] = self.s.noise;
        if has_shape || noise_level > 0.0 {
            for (v, p) in line.iter_mut().zip(&mut self.power) {
                if has_shape {
                    *v = shaped(&self.s.shape, *v);
                }
                if noise_level > 0.0 {
                    *p = flush(*p + (*v * *v - *p) * self.smooth);
                    self.seed ^= self.seed << 13;
                    self.seed ^= self.seed >> 17;
                    self.seed ^= self.seed << 5;
                    let white = self.seed as f32 * (2.0 / u32::MAX as f32) - 1.0;
                    *v += white * 3f32.sqrt() * noise_level * p.powf(0.5 * noise_power);
                }
                *v = flush(*v);
            }
        } else {
            *line = [flush(line[0]), flush(line[1])];
        }
    }
    fn run_replika(&mut self, io: &mut [[f32; 2]]) -> f32 {
        let Some(cfg) = self.replika.as_ref().map(|r| r.cfg) else {
            return 0.0;
        };
        let len = self.ring.len();
        let longest = len.saturating_sub(3) as f32;
        let per_ms = 0.001 * self.rate;
        let (swing, spread) = (
            self.s.depth_ms * per_ms,
            [-self.s.spread_ms * per_ms, self.s.spread_ms * per_ms],
        );
        let (step, phase_r) = (
            f64::from(self.s.lfo_hz / self.rate),
            f64::from(self.s.phase),
        );
        let window = self
            .s
            .triangle_s
            .map(|s| f64::from((s * self.s.lfo_hz).min(0.5)));
        let groove = cfg.shuffle.abs() > 1e-4
            || (cfg.feel - 0.5).abs() > 1e-4
            || (cfg.accent - 0.5).abs() > 1e-4;
        let (feel_s, sw_r) = (
            0.20 * (cfg.feel.clamp(0.0, 1.0) - 0.5),
            0.35 * cfg.shuffle.clamp(0.0, 1.0),
        );
        let base_f = (self.s.ms * per_ms).max(0.0);
        let target_a = (base_f * (1.0 + feel_s + sw_r)).clamp(2.0, longest);
        let target_b = (base_f * (1.0 + feel_s - sw_r)).clamp(2.0, longest);
        let gain_a = (1.0 + 0.70 * (cfg.accent.clamp(0.0, 1.0) - 0.5)).max(0.25);
        let gain_b = (1.0 - 0.70 * (cfg.accent.clamp(0.0, 1.0) - 0.5)).max(0.25);
        let mut delay_a = self.delay.unwrap_or(target_a);
        let mut delay_b = self
            .replika
            .as_ref()
            .and_then(|r| r.delay_b)
            .unwrap_or(target_b);
        let (mut cycle, mut lp, mut hp) = (self.cycle, self.lp, self.hp);
        let (damping, low_cut) = (self.damping, self.low_cut);
        let (inp_m, fb_m, out_m, direct) =
            (self.s.input, self.s.feedback, self.s.output, self.s.direct);
        let mut at_a = self.at;
        let mut at_b = self.replika.as_ref().map_or(0, |r| r.at_b);
        let mut written = 0.0f32;
        let lfo_at = |c: f64| {
            if swing != 0.0 {
                swing * window.map_or_else(|| lfo(c), |w| averaged_triangle(c, w))
            } else {
                0.0
            }
        };
        for frame in io.iter_mut() {
            let dry = *frame;
            delay_a += (target_a - delay_a) * self.glide;
            delay_b += (target_b - delay_b) * self.glide;
            let (sway_l, sway_r) = (lfo_at(cycle), lfo_at(cycle + phase_r));
            cycle = fract(cycle + step);
            let xl = self.read(at_a, 0, (delay_a + spread[0] - sway_l).clamp(2.0, longest));
            let xr = self.read(at_a, 1, (delay_a + spread[1] - sway_r).clamp(2.0, longest));
            lp[0] = [
                flush(lp[0][0] + (xl - lp[0][0]) * damping),
                flush(lp[0][1] + (xr - lp[0][1]) * damping),
            ];
            hp[0] = [
                flush(hp[0][0] + (lp[0][0] - hp[0][0]) * low_cut),
                flush(hp[0][1] + (lp[0][1] - hp[0][1]) * low_cut),
            ];
            let mut ya = [lp[0][0] - hp[0][0], lp[0][1] - hp[0][1]];
            self.filter_head(&mut ya);
            let db_l = (delay_b + spread[0] - sway_l).clamp(2.0, longest);
            let db_r = (delay_b + spread[1] - sway_r).clamp(2.0, longest);
            let (bl, br) = self.replika.as_ref().map_or((0.0, 0.0), |r| {
                (r.read_b(at_b, 0, db_l), r.read_b(at_b, 1, db_r))
            });
            lp[1] = [
                flush(lp[1][0] + (bl - lp[1][0]) * damping),
                flush(lp[1][1] + (br - lp[1][1]) * damping),
            ];
            hp[1] = [
                flush(hp[1][0] + (lp[1][0] - hp[1][0]) * low_cut),
                flush(hp[1][1] + (lp[1][1] - hp[1][1]) * low_cut),
            ];
            let yb = [lp[1][0] - hp[1][0], lp[1][1] - hp[1][1]];
            let feed_back = if groove {
                apply(fb_m, yb)
            } else {
                apply(fb_m, ya)
            };
            let [in_a, in_b] = apply(inp_m, dry);
            let mut line_a = [in_a + feed_back[0], in_b + feed_back[1]];
            self.shape_and_noise(&mut line_a);
            written = written.max(line_a[0].abs()).max(line_a[1].abs());
            if let Some(slot) = self.ring.get_mut(at_a) {
                *slot = line_a;
            }
            at_a = if at_a + 1 >= len { 0 } else { at_a + 1 };
            let lb = if groove {
                let f = apply(fb_m, ya);
                [flush(f[0]), flush(f[1])]
            } else {
                [0.0; 2]
            };
            written = written.max(lb[0].abs()).max(lb[1].abs());
            if let Some(r) = &mut self.replika
                && let Some(slot) = r.ring_b.get_mut(at_b)
            {
                *slot = lb;
            }
            at_b = if at_b + 1 >= len { 0 } else { at_b + 1 };
            let combined = if groove {
                [
                    ya[0] * gain_a + yb[0] * gain_b,
                    ya[1] * gain_a + yb[1] * gain_b,
                ]
            } else {
                [ya[0] + yb[0], ya[1] + yb[1]]
            };
            let (diffused, duck) = match &mut self.replika {
                Some(r) => (r.diffuse_frame(combined), r.duck_gain(dry)),
                None => (combined, 1.0),
            };
            let [ol, or] = apply(out_m, diffused);
            *frame = [ol * duck + direct * dry[0], or * duck + direct * dry[1]];
        }
        (self.at, self.delay, self.cycle, self.lp, self.hp) = (at_a, Some(delay_a), cycle, lp, hp);
        if let Some(r) = &mut self.replika {
            (r.at_b, r.delay_b) = (at_b, Some(delay_b));
        }
        written
    }
    #[must_use]
    pub fn written(&self) -> f32 {
        self.written
    }
}
fn shaped(points: &[f32], x: f32) -> f32 {
    let spans = points.len().saturating_sub(1);
    if spans == 0 {
        return x;
    }
    let at = (x.clamp(-1.0, 1.0) + 1.0) * 0.5 * spans as f32;
    let i = (at as usize).min(spans - 1);
    let a = points.get(i).copied().unwrap_or(x);
    let b = points.get(i + 1).copied().unwrap_or(a);
    a + (b - a) * (at - i as f32)
}
pub const MAX_STAGES: usize = 24;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhaserSettings {
    pub stages: u8,
    pub triangle: bool,
    pub hz: f32,
    pub spread_hz: f32,
    pub exponent: f32,
    pub feedback: f32,
    pub lfo_hz: f32,
    pub phase: f32,
}
#[derive(Clone, Debug)]
pub struct Phaser {
    s: PhaserSettings,
    rate: f32,
    cycle: f64,
    x: [[f32; MAX_STAGES]; 2],
    y: [[f32; MAX_STAGES]; 2],
}
impl Phaser {
    #[must_use]
    pub fn new(s: PhaserSettings, rate: u32) -> Self {
        Self {
            s,
            rate: rate as f32,
            cycle: 0.0,
            x: [[0.0; MAX_STAGES]; 2],
            y: [[0.0; MAX_STAGES]; 2],
        }
    }
    pub fn set(&mut self, s: PhaserSettings) {
        self.s = s;
    }
    #[allow(
        clippy::indexing_slicing,
        reason = "hot DSP loop over fixed-size per-channel/per-line arrays and span-sized buffers"
    )]
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let s = self.s;
        let step = f64::from(s.lfo_hz / self.rate);
        let stages = usize::from(s.stages).clamp(1, MAX_STAGES);
        if self
            .x
            .iter()
            .all(|ch| ch.iter().take(stages).all(|&v| v == 0.0))
            && self
                .y
                .iter()
                .all(|ch| ch.iter().take(stages).all(|&v| v == 0.0))
            && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0)
        {
            self.cycle = fract(self.cycle + step * io.len() as f64);
            return;
        }
        let offset_r = f64::from(s.phase);
        let scale = std::f32::consts::PI / self.rate;
        let fb = s.feedback;
        let same_phase = s.phase == 0.0;
        let [xs_l, xs_r] = &mut self.x;
        let [ys_l, ys_r] = &mut self.y;
        let (Some(xs_l), Some(xs_r), Some(ys_l), Some(ys_r)) = (
            xs_l.get_mut(..stages),
            xs_r.get_mut(..stages),
            ys_l.get_mut(..stages),
            ys_r.get_mut(..stages),
        ) else {
            return;
        };
        let mut cycle = self.cycle;
        #[inline(always)]
        fn coeff_from_lfo(s: PhaserSettings, scale: f32, lfo_val: f32) -> f32 {
            let sweep = s.spread_hz * ((s.exponent * lfo_val).exp() - 1.0);
            let w = ((s.hz + sweep) * scale).clamp(1e-5, 0.99);
            (1.0 - w) / (1.0 + w)
        }
        let mut al_buf = [0.0f32; SPAN];
        let mut ar_buf = [0.0f32; SPAN];
        for chunk in io.chunks_mut(SPAN) {
            let n = chunk.len();
            if s.triangle {
                for i in 0..n {
                    let al = coeff_from_lfo(s, scale, triangle(cycle));
                    al_buf[i] = al;
                    ar_buf[i] = if same_phase {
                        al
                    } else {
                        coeff_from_lfo(s, scale, triangle(cycle + offset_r))
                    };
                    cycle = fract(cycle + step);
                }
            } else {
                let mut i = 0usize;
                while i + 4 <= n {
                    let c0 = cycle;
                    let c1 = fract(c0 + step);
                    let c2 = fract(c1 + step);
                    let c3 = fract(c2 + step);
                    cycle = fract(c3 + step);
                    let sl = kontra_dsp_core::simd::fx::sine_4_f64([c0, c1, c2, c3]);
                    let sr = if same_phase {
                        sl
                    } else {
                        kontra_dsp_core::simd::fx::sine_4_f64([
                            c0 + offset_r,
                            c1 + offset_r,
                            c2 + offset_r,
                            c3 + offset_r,
                        ])
                    };
                    for k in 0..4 {
                        let al = coeff_from_lfo(s, scale, -sl[k] as f32);
                        al_buf[i + k] = al;
                        ar_buf[i + k] = if same_phase {
                            al
                        } else {
                            coeff_from_lfo(s, scale, -sr[k] as f32)
                        };
                    }
                    i += 4;
                }
                while i < n {
                    let al = coeff_from_lfo(s, scale, lfo(cycle));
                    al_buf[i] = al;
                    ar_buf[i] = if same_phase {
                        al
                    } else {
                        coeff_from_lfo(s, scale, lfo(cycle + offset_r))
                    };
                    cycle = fract(cycle + step);
                    i += 1;
                }
            }
            if let (Some(al_s), Some(ar_s)) = (al_buf.get(..n), ar_buf.get(..n)) {
                kontra_dsp_core::simd::fx::phaser_allpass_block(
                    chunk, xs_l, ys_l, xs_r, ys_r, al_s, ar_s, fb,
                );
            }
        }
        self.cycle = cycle;
    }
}

#[cfg(test)]
mod tests {
    use super::{ModDelay, Settings, averaged_triangle, fract, round, sine, triangle, trunc};

    #[test]
    fn a_delay_is_deaf_only_when_every_input_gain_is_zero() {
        let mut s = Settings {
            direct: 0.0,
            ms: 10.0,
            depth_ms: 0.0,
            second_head: false,
            input: [[0.0; 2]; 2],
            feedback: [[0.0; 2]; 2],
            output: [[1.0, 0.0], [0.0, 1.0]],
            damping_hz: f32::INFINITY,
            low_cut_hz: 0.0,
            steep_low_cut: false,
            body: std::borrow::Cow::Borrowed(&[]),
            triangle_s: None,
            shape: std::borrow::Cow::Borrowed(&[]),
            noise: [0.0; 2],
            high_shelf: None,
            spread_ms: 0.0,
            lfo_hz: 1.0,
            phase: 0.0,
        };
        assert!(ModDelay::new(s.clone(), 48_000, 50.0).deaf());
        s.input[1][0] = 0.5;
        assert!(!ModDelay::new(s, 48_000, 50.0).deaf());
    }

    #[test]
    fn the_averaged_triangle_keeps_its_fundamental_by_the_window_sinc() {
        // Over a whole cycle it averages to nothing; a narrow window is the triangle itself.
        for c in [0.0, 0.1, 0.37, 0.8] {
            assert!(averaged_triangle(c, 1.0).abs() < 1e-6);
            assert!((averaged_triangle(c, 1e-6) - triangle(c)).abs() < 1e-4);
        }
        // Half a cycle: the fundamental scales by sinc(π/2) = 2/π (Replika Analogue's law).
        let n = 4096;
        let (fundamental, plain) = (0..n).fold((0.0, 0.0), |(f, p), i| {
            let c = f64::from(i) / f64::from(n);
            let s = -sine(c);
            (
                f + f64::from(averaged_triangle(c, 0.5)) * s,
                p + f64::from(triangle(c)) * s,
            )
        });
        assert!((fundamental / plain - 2.0 / std::f64::consts::PI).abs() < 1e-3);
    }

    #[test]
    fn the_rounding_matches_libm_bit_for_bit() {
        let edges = [
            0.0,
            -0.0,
            0.5,
            -0.5,
            1.5,
            -2.5,
            0.499_999_999_999_999_94,
            1.0 - f64::EPSILON,
            super::WHOLE - 0.5,
            super::WHOLE,
            1e300,
            f64::MIN_POSITIVE,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ];
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let random = std::iter::repeat_with(|| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        });
        let values = (edges.into_iter())
            .chain(random.take(100_000).map(f64::from_bits))
            .chain((-4000..4000).map(|i| f64::from(i) * 0.000_75));
        for x in values {
            for (ours, std) in [
                (trunc(x), x.trunc()),
                (fract(x), x.fract()),
                (round(x), x.round()),
            ] {
                assert!(
                    ours.to_bits() == std.to_bits() || ours.is_nan() && std.is_nan(),
                    "{x:e}"
                );
            }
        }
    }

    fn static_stereo_delay() -> Settings {
        Settings {
            ms: 0.675,
            depth_ms: 0.0,
            second_head: false,
            input: [[1.0, 0.0], [0.0, 1.0]],
            feedback: [[0.0; 2]; 2],
            output: [[1.0, 0.0], [0.0, 1.0]],
            damping_hz: f32::INFINITY,
            low_cut_hz: 0.0,
            steep_low_cut: false,
            body: std::borrow::Cow::Borrowed(&[]),
            triangle_s: None,
            shape: std::borrow::Cow::Borrowed(&[]),
            noise: [0.0; 2],
            high_shelf: None,
            spread_ms: 0.625,
            lfo_hz: 0.0,
            phase: 0.0,
            direct: 0.0,
        }
    }

    #[test]
    fn the_shallow_static_delay_path_matches_the_generic_span() {
        let s = static_stereo_delay();
        let mut fast = ModDelay::new(s.clone(), 48_000, 0.675);
        let mut slow = ModDelay::new(s, 48_000, 0.675);
        let mut input = vec![[0.0f32; 2]; 2048];
        for (i, frame) in input.iter_mut().enumerate() {
            let t = i as f32 / 48_000.0;
            *frame = [0.6 * (t * 997.0).sin(), 0.4 * (t * 311.0).cos()];
        }
        let mut a = input.clone();
        let mut b = input;
        for chunk in a.chunks_mut(64) {
            fast.process(chunk);
        }
        for chunk in b.chunks_mut(64) {
            slow.span_generic::<1>(chunk, 0.0);
        }
        assert_eq!(a, b);
    }

    #[test]
    fn a_fixed_delay_matches_its_six_second_ring_generic_path() {
        let s = static_stereo_delay();
        let mut input = vec![[0.0f32; 2]; 4096];
        for (i, frame) in input.iter_mut().enumerate() {
            let t = i as f32 / 48_000.0;
            *frame = [
                0.5 * (t * 1931.0).sin() + 0.2 * (t * 47.0).cos(),
                0.3 * (t * 733.0).cos(),
            ];
        }
        let run = |max_ms: f32, fast: bool| {
            let mut d = ModDelay::new(s.clone(), 48_000, max_ms);
            let mut buf = input.clone();
            for chunk in buf.chunks_mut(64) {
                if fast {
                    d.process(chunk);
                } else {
                    d.span_generic::<1>(chunk, 0.0);
                }
            }
            buf
        };
        let small = run(0.675, true);
        let reference = run(6000.0, false);
        assert_eq!(small, reference);
    }

    #[test]
    fn growing_a_delay_ring_on_set_keeps_longer_delay_times() {
        let mut s = static_stereo_delay();
        s.ms = 10.0;
        s.spread_ms = 0.0;
        let mut d = ModDelay::new(s.clone(), 48_000, 10.0);
        s.ms = 100.0;
        d.set(s.clone());
        let mut fresh = ModDelay::new(s, 48_000, 100.0);
        let mut input = vec![[0.0f32; 2]; 12_000];
        input[0] = [1.0, 1.0];
        let mut a = input.clone();
        let mut b = input;
        for chunk in a.chunks_mut(64) {
            d.process(chunk);
        }
        for chunk in b.chunks_mut(64) {
            fresh.process(chunk);
        }
        assert_eq!(a, b);
        // 100 ms at 48 kHz: the impulse belongs at frame 4800, not at the old ring tail.
        let peak = a
            .iter()
            .enumerate()
            .max_by(|x, y| x.1[0].abs().total_cmp(&y.1[0].abs()))
            .unwrap();
        assert_eq!(peak.0, 4800);
        assert!(peak.1[0].abs() > 0.5);
    }
}

kontra_dsp_core::impl_dsp_core!(DualDelay, Tremolo);
