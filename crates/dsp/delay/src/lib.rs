//! One modulated delay line (an echo, a chorus, a flanger) and one phaser;
//! design in docs/architecture-v3/03-DSP.md. Formats load their laws into
//! [`Settings`] and [`PhaserSettings`]. Both put out the wet signal only.

use moose_dsp::time::coeff;
use std::borrow::Cow;
use std::f64::consts::TAU;

use kontra_dsp_core::{Biquad, Side, high_pass, shelf};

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

/// The longest line [`ModDelay::new`] allocates, ms.
pub const MAX_MS: f32 = 6000.0;
/// The time a line takes to glide to a new length, so a change never clicks.
const GLIDE_S: f32 = 0.02;
/// The most frames [`ModDelay`] runs as one span.
const SPAN: usize = 64;
/// How far the second head's LFO runs ahead, cycles.
const SECOND_AHEAD: f64 = 0.015;

/// A delay line in physical units.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The head's delay at the LFO's centre.
    pub ms: f32,
    /// The LFO's swing either side of `ms`.
    pub depth_ms: f32,
    /// A second head at half the delay, its LFO slightly ahead.
    pub second_head: bool,
    /// The input channels into the lines; row `j` feeds line `j`.
    pub input: [[f32; 2]; 2],
    /// The heads back into the lines.
    pub feedback: [[f32; 2]; 2],
    /// The heads to the output.
    pub output: [[f32; 2]; 2],
    /// A one-pole low-pass on each head; `f32::INFINITY` for none.
    pub damping_hz: f32,
    /// A one-pole high-pass on each head; 0 for none.
    pub low_cut_hz: f32,
    /// The low cut is a second-order high-pass, Q ½, not the one-pole.
    pub steep_low_cut: bool,
    /// Sections on the heads' sum, inside the loop after the low cut and
    /// the shelf (a mode's own body: a tape's or a bucket brigade's tone);
    /// the first four run.
    pub body: Cow<'static, [kontra_law::Section]>,
    /// A triangle LFO averaged over this many seconds (0: sharp corners)
    /// instead of the sine; it falls first as the sine does.
    pub triangle_s: Option<f32>,
    /// A curve on what is written into the lines: points evenly over
    /// −1..=1, held beyond; empty for none.
    pub shape: Cow<'static, [f32]>,
    /// Noise written into the lines with what is shaped: white, its rms
    /// `level·rms^power` of the line's input (rms over 10 ms); level 0 for
    /// none (a bucket brigade's or tape's noise, heard only under sound).
    pub noise: [f32; 2],
    /// A high shelf on the heads, inside the loop.
    pub high_shelf: Option<Shelf>,
    /// How much shorter the left line runs and longer the right, ms.
    pub spread_ms: f32,
    /// The LFO's speed.
    pub lfo_hz: f32,
    /// Cycles the right LFO runs ahead of the left.
    pub phase: f32,
    /// The input straight to the output, with the heads.
    pub direct: f32,
}

/// A high shelf: `gain_db` above `hz`, its knee the cookbook's S.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shelf {
    pub hz: f32,
    pub gain_db: f32,
    pub slope: f32,
}

/// The LFO at `cycles`: a sine that falls first.
fn lfo(cycles: f64) -> f32 {
    -sine(cycles) as f32
}

/// `sin(2π·cycles)` from an odd polynomial on the quarter wave (Taylor to
/// x¹¹, error under 1e-7): a few multiplies where libm's `sin` is the
/// largest cost of a modulated delay.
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

/// Every f64 from here up is whole.
const WHOLE: f64 = 4_503_599_627_370_496.0;

/// [`f64::trunc`], exactly, without its libm call (baseline x86-64 has no
/// rounding instruction, and a call spills every register).
fn trunc(x: f64) -> f64 {
    // NaN and the infinities fail the test and pass through, as in libm.
    if x.abs() < WHOLE {
        (x as i64 as f64).copysign(x)
    } else {
        x
    }
}

/// [`f64::fract`], exactly.
fn fract(x: f64) -> f64 {
    x - trunc(x)
}

/// [`f64::round`] (half away from zero), exactly.
fn round(x: f64) -> f64 {
    let whole = trunc(x);
    // Exact: `x` and `whole` share their high bits.
    let rest = x - whole;
    if rest >= 0.5 {
        whole + 1.0
    } else if rest <= -0.5 {
        whole - 1.0
    } else {
        whole
    }
}

/// A triangle at `cycles` that falls first, as [`lfo`].
fn triangle(cycles: f64) -> f32 {
    (4.0 * ((cycles + 0.25).rem_euclid(1.0) - 0.5).abs() - 1.0) as f32
}

/// [`triangle`] averaged over `window` cycles centred on `cycles`: the
/// difference of its integral across the window, over the window.
fn averaged_triangle(cycles: f64, window: f64) -> f32 {
    if window < 1e-9 {
        return triangle(cycles);
    }
    // The integral of the triangle from where it crosses 0 falling, one
    // period long and back to 0 at its end (the triangle averages 0).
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

/// One-pole coefficient for a corner at `hz`; 1 passes everything.
fn one_pole(hz: f32, rate: f32) -> f32 {
    1.0 - (-std::f32::consts::TAU * hz.max(0.0) / rate).exp()
}

/// `m·x`.
fn apply(m: [[f32; 2]; 2], x: [f32; 2]) -> [f32; 2] {
    m.map(|[a, b]| a * x[0] + b * x[1])
}

/// A stereo delay line with one or two LFO-swept heads whose filtered sum
/// matrices mix back into the lines and out; see [`Settings`].
#[derive(Debug)]
pub struct ModDelay {
    s: Settings,
    rate: f32,
    ring: Box<[[f32; 2]]>,
    /// Where the next frame goes.
    at: usize,
    /// The head's delay as it glides, frames; `None` until the first frame.
    delay: Option<f32>,
    glide: f32,
    damping: f32,
    low_cut: f32,
    /// The left LFO's phase, cycles.
    cycle: f64,
    /// Each head's low-pass state, per channel.
    lp: [[f32; 2]; 2],
    /// Each head's high-pass (its own low-pass) state, per channel.
    hp: [[f32; 2]; 2],
    /// The steep low cut and the shelf, on the heads' sum.
    cut: Option<Biquad>,
    shelf: Option<Biquad>,
    body: [Option<Biquad>; 4],
    /// The loudest value the last [`Self::process`] wrote into the ring.
    written: f32,
    /// Each line input's mean square (over 10 ms) and the noise's state.
    power: [f32; 2],
    seed: u32,
    smooth: f32,
}

impl ModDelay {
    /// Room for `max_ms` of delay plus the swing (at most [`MAX_MS`]). Not
    /// real-time: allocates.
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
        };
        d.set(s);
        d
    }

    /// Changes the settings while it plays; never allocates. The delay
    /// glides to its new length.
    pub fn set(&mut self, s: Settings) {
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
        // A moved filter keeps its state, so a sweep never clicks.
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

    /// The sample `d` frames (at least 2) before write point `at` (below
    /// the ring's length), 4-point cubic.
    #[inline(always)]
    fn read(&self, at: usize, c: usize, d: f32) -> f32 {
        let n = self.ring.len();
        // `max` maps NaN to the floor, so the index never underflows.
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
        // Catmull-Rom from y0 (t = 0) to y1 (t = 1).
        let a = -0.5 * ym1 + 1.5 * y0 - 1.5 * y1 + 0.5 * y2;
        let b = ym1 - 2.5 * y0 + 2.0 * y1 - 0.5 * y2;
        let k = -0.5 * ym1 + 0.5 * y1;
        ((a * t + b) * t + k) * t + y0
    }

    /// Whether every input gain is 0: the input never reaches the ring.
    #[must_use]
    pub fn deaf(&self) -> bool {
        self.s.input == [[0.0; 2]; 2] && self.s.direct == 0.0
    }

    /// The ring's length, frames: how long silent input can still echo.
    #[must_use]
    pub fn memory(&self) -> usize {
        self.ring.len()
    }

    /// Lets `frames` silent frames pass without reading the ring: the LFO,
    /// the head's glide and the write point move on as [`Self::process`]
    /// would move them.
    pub fn idle(&mut self, frames: usize) {
        let longest = self.ring.len().saturating_sub(3) as f32;
        let per_ms = 0.001 * self.rate;
        let target = (self.s.ms * per_ms).max(0.0).min(longest);
        // The glide's own f32 steps, not its closed form: they stall a
        // little short of the target, and a modulated head hears that.
        let mut delay = self.delay.unwrap_or(target);
        for _ in 0..frames {
            let next = delay + (target - delay) * self.glide;
            if next == delay {
                break;
            }
            delay = next;
        }
        self.delay = Some(delay);
        self.at = (self.at + frames) % self.ring.len().max(1);
        let step = f64::from(self.s.lfo_hz / self.rate);
        self.cycle = fract(self.cycle + step * frames as f64);
    }

    /// Replaces `io` with the wet signal.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        let written = match self.s.second_head {
            true => self.run::<2>(io),
            false => self.run::<1>(io),
        };
        // The heads' filters hold state too, heard or not.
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

    /// [`Self::process`] with `H` heads, a span at a time; the loudest
    /// value written.
    fn run<const H: usize>(&mut self, io: &mut [[f32; 2]]) -> f32 {
        let mut written = 0.0f32;
        for span in io.chunks_mut(SPAN) {
            written = self.span::<H>(span, written);
        }
        written
    }

    /// Up to [`SPAN`] frames: every head's read point first (they follow
    /// the glide and the LFO, never the sound); then, when every read
    /// reaches back before the span, every read; then the filters, mixes
    /// and writes in order. Each value comes from the same operations as
    /// frame by frame.
    #[allow(
        clippy::indexing_slicing,
        reason = "hot DSP loop over fixed-size per-channel/per-line arrays and span-sized buffers"
    )]
    fn span<const H: usize>(&mut self, io: &mut [[f32; 2]], mut written: f32) -> f32 {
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
            // Compute all 4 `(head, channel)` sine LFOs in one bit-exact AVX2 `__m256d` pass!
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

        // Reads at least `n + 1` back see no frame written in the span.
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
        let has_shape = self.s.shape.len() > 1;
        let [noise_level, noise_power] = self.s.noise;
        let has_noise = noise_level > 0.0;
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
                if let Some(filt) = &mut self.cut {
                    filt.process(std::slice::from_mut(&mut y));
                }
                if let Some(filt) = &mut self.shelf {
                    filt.process(std::slice::from_mut(&mut y));
                }
                for filt in self.body.iter_mut().flatten() {
                    filt.process(std::slice::from_mut(&mut y));
                }
            }
            let [a, b] = apply(inp_m, *frame);
            let [c, d_fb] = apply(fb_m, y);
            let mut line = [a + c, b + d_fb];
            if has_shape || has_noise {
                for (v, p) in line.iter_mut().zip(&mut self.power) {
                    if has_shape {
                        *v = shaped(&self.s.shape, *v);
                    }
                    if has_noise {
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
                line = [flush(line[0]), flush(line[1])];
            }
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

    /// The loudest value the last [`Self::process`] left in the ring and
    /// the heads' filters (infinite while a filter rings): what may still
    /// sound whether or not the output matrix lets it through now.
    #[must_use]
    pub fn written(&self) -> f32 {
        self.written
    }
}

/// `x` through `points` spread evenly over −1..=1 (held beyond); `x` itself
/// when there are fewer than two.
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

/// The most allpasses a [`Phaser`] runs.
pub const MAX_STAGES: usize = 24;

/// A phaser in physical units: `stages` first-order allpasses whose corner
/// the LFO sweeps, `hz + spread_hz·(e^(exponent·lfo) − 1)`, around a feedback
/// loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhaserSettings {
    /// 1..=[`MAX_STAGES`].
    pub stages: u8,
    /// A triangle LFO instead of the sine (both fall first).
    pub triangle: bool,
    /// The allpasses' corner with the LFO at its centre.
    pub hz: f32,
    /// How far the corner moves for an exponent's worth of LFO.
    pub spread_hz: f32,
    /// The sweep's curvature: the LFO is scaled by it inside `e^x`.
    pub exponent: f32,
    /// The last stage's output back into the first.
    pub feedback: f32,
    /// The LFO's speed.
    pub lfo_hz: f32,
    /// Cycles the right LFO runs ahead of the left.
    pub phase: f32,
}

/// LFO-swept first-order allpasses around a feedback loop; see
/// [`PhaserSettings`].
#[derive(Clone, Debug)]
pub struct Phaser {
    s: PhaserSettings,
    rate: f32,
    cycle: f64,
    /// Each stage's last input and output, per channel.
    x: [[f32; MAX_STAGES]; 2],
    y: [[f32; MAX_STAGES]; 2],
}

impl Phaser {
    /// A phaser at `rate` Hz; it never allocates.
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

    /// Changes the settings while it plays.
    pub fn set(&mut self, s: PhaserSettings) {
        self.s = s;
    }

    /// Replaces `io` with the wet signal.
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
                // Compute 4 LFO sine values at a time in bit-exact AVX2 `__m256d`.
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
}

kontra_dsp_core::impl_dsp_core!(DualDelay, Tremolo);
