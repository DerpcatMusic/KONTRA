//! A [`HadamardNetwork`], in 64-frame blocks: the input scaled to the
//! loop's loss and predelayed, through four allpasses per channel; `lines`
//! prime-length lines read at a sine-swung delay, scaled by their mid decay
//! over `√lines`, mixed by an unnormalised Hadamard transform and tapped
//! out; then each line's two-band decay filter, a 1 Hz DC blocker, its
//! input channel added, written back. Settings read physically: `seconds`
//! the mid band's 60 dB time, `size` the room's crossing time, s,
//! `diffusion` the allpass gain, `high_cut_hz` a one-pole on the output
//! below 19 999 Hz, `stereo` the taps' width; `modulation_ms` and
//! `modulation_hz` the swing of a line `size` long, a line `k` times longer
//! swinging `k` times as far at `1/k` the rate. `damping` and
//! `low_shelf_db` are not used.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use kontra_law::HadamardNetwork;

use crate::Settings;
use crate::fade::flush;
use kontra_dsp_core::DelayLine;
use kontra_dsp_core::math::fast_sin_cycles_f32;
use kontra_dsp_core::simd::reverb::{
    HadamardSoaState, hadamard_fdn_block_8, hadamard_fdn_block_16, hadamard_read_line_linear,
};

const BLOCK: usize = 64;
const MAX_LINES: usize = 16;
/// The prime table's last entry: no line is longer.
const MAX_PRIME: usize = 191_999;
/// The loop filters' highest corner, of the rate.
const MAX_CORNER: f32 = 0.499;
/// Parameter ramp duration for live updates (10 ms).
const RAMP_S: f32 = 0.010;
/// Minimum pre-allocated room crossing headroom (s) so live size growth never reallocates.
const MIN_LIVE_SIZE_S: f32 = 0.15;
/// Minimum pre-allocated modulation swing headroom (ms) for live depth increases.
const MIN_LIVE_SWING_MS: f32 = 5.0;
/// Minimum pre-allocated predelay headroom (ms) for live predelay increases.
const MIN_LIVE_PREDELAY_MS: f32 = 250.0;
/// Frames added to each channel's allpasses, in order.
const SKEW: [[usize; 4]; 2] = [[0, 23, 0, 23], [23, 0, 23, 0]];

/// A first-order section `(b0 + b1 z⁻¹)/(1 + a1 z⁻¹)`.
#[derive(Clone, Copy, Default)]
struct Section {
    b0: f32,
    b1: f32,
    a1: f32,
    x1: f32,
    y1: f32,
}

impl Section {
    fn new(b0: f32, b1: f32, a1: f32) -> Self {
        Self {
            b0,
            b1,
            a1,
            ..Self::default()
        }
    }

    /// DC at `dc`, Nyquist at `nyquist`, the turn at `f` of the rate.
    fn shelf(f: f32, dc: f32, nyquist: f32) -> Self {
        let t = (PI * f).tan();
        let s = (dc / nyquist).sqrt();
        let d = t / s + 1.0;
        Self::new(
            nyquist * (t * s + 1.0) / d,
            nyquist * (t * s - 1.0) / d,
            (t / s - 1.0) / d,
        )
    }

    /// Unity at DC; at Nyquist the analog one-pole's gain there.
    fn low_pass(f: f32) -> Self {
        let t = (PI * f).tan();
        let c = 1.0 / (1.0 + (0.5 / f).powi(2)).sqrt();
        Self::new(
            (t + c) / (t + 1.0),
            (t - c) / (t + 1.0),
            (t - 1.0) / (t + 1.0),
        )
    }

    fn high_pass(f: f32) -> Self {
        let t = (PI * f).tan();
        let u = 0.5 / f;
        let c = u / (1.0 + u * u).sqrt();
        Self::new(c / (t + 1.0), -c / (t + 1.0), (t - 1.0) / (t + 1.0))
    }

    /// Takes `to`'s coefficients, keeping the state.
    fn retune(&mut self, to: Self) {
        *self = Self {
            x1: self.x1,
            y1: self.y1,
            ..to
        };
    }

    fn tick(&mut self, x: f32) -> f32 {
        let y = flush(self.b0 * x + self.b1 * self.x1 - self.a1 * self.y1);
        self.x1 = x;
        self.y1 = y;
        y
    }
}

struct Tap {
    line: DelayLine,
    len: f32,
    depth: f32,
    /// LFO cycles per frame, and where it is.
    inc: f32,
    phase: f32,
    /// The read delay at the end of the last block.
    delay: f32,
    gain: f32,
    gain_target: f32,
    low: Section,
    high: Section,
    dc: f32,
}

pub struct Hadamard {
    law: HadamardNetwork,
    rate: f32,
    taps: Box<[Tap]>,
    pre: [DelayLine; 2],
    pre_delay: f32,
    pre_target: f32,
    diffusers: [[DelayLine; 4]; 2],
    diffusion: f32,
    diffusion_target: f32,
    input: f32,
    input_target: f32,
    /// Even lines' and odd lines' weights into each channel.
    out: [[f32; 2]; 2],
    out_target: [[f32; 2]; 2],
    dc_pole: f32,
    rolloff: f32,
    rolloff_target: f32,
    rolled: [f32; 2],
    ramp_frames: usize,
    ramp_left: usize,
    last: Option<Settings>,
    w: usize,
}

impl Hadamard {
    /// Not real-time: allocates the delay lines with headroom for live size,
    /// swing, and predelay updates so [`Self::set`] never allocates on the
    /// audio thread.
    #[must_use]
    pub fn new(law: HadamardNetwork, s: Settings, rate: u32) -> Self {
        let rate = rate.max(1) as f32;
        let alloc_size = s.size.max(MIN_LIVE_SIZE_S);
        let alloc_lens = lengths(&law, alloc_size, rate);
        let n = lines(&law);
        let min_swing_frames = MIN_LIVE_SWING_MS * 0.001 * rate;
        let taps = alloc_lens
            .iter()
            .take(n)
            .map(|&cap_len| {
                let cap_swing = swing(s, cap_len as f32).max(min_swing_frames);
                Tap {
                    line: DelayLine::new(cap_len + cap_swing.ceil() as usize + 2),
                    len: cap_len as f32,
                    depth: 0.0,
                    inc: 0.0,
                    phase: 0.0,
                    delay: cap_len as f32,
                    gain: 0.0,
                    gain_target: 0.0,
                    low: Section::default(),
                    high: Section::default(),
                    dc: 0.0,
                }
            })
            .collect();
        let pre_cap = (s.predelay_ms.max(MIN_LIVE_PREDELAY_MS) * 0.001 * rate).ceil() as usize + 2;
        let diffuser = |c: usize| {
            std::array::from_fn(|k| {
                let skew = SKEW.get(c).and_then(|s| s.get(k)).copied().unwrap_or(0);
                let ms = law.diffuser_ms * FRAC_PI_2.powi(k as i32);
                DelayLine::new((rate * 0.001 * ms).round().max(1.0) as usize + skew)
            })
        };
        let mut h = Self {
            law,
            rate,
            taps,
            pre: [DelayLine::new(pre_cap), DelayLine::new(pre_cap)],
            pre_delay: 0.0,
            pre_target: 0.0,
            diffusers: [diffuser(0), diffuser(1)],
            diffusion: 0.0,
            diffusion_target: 0.0,
            input: 0.0,
            input_target: 0.0,
            out: [[0.0; 2]; 2],
            out_target: [[0.0; 2]; 2],
            dc_pole: (-TAU / rate).exp(),
            rolloff: 0.0,
            rolloff_target: 0.0,
            rolled: [0.0; 2],
            ramp_frames: (RAMP_S * rate).round().max(1.0) as usize,
            ramp_left: 0,
            last: None,
            w: 0,
        };
        h.set(s);
        for t in h.taps.iter_mut() {
            t.delay = t.len;
        }
        h
    }

    /// Updates network parameters in place with zero allocations. On live
    /// updates after load, gains, diffusion, stereo weights, output rolloff,
    /// and predelay glide smoothly over 10 ms to avoid clicks.
    pub fn set(&mut self, s: Settings) {
        if self.last == Some(s) {
            return;
        }
        let initial = self.last.is_none();
        self.last = Some(s);
        let (law, rate) = (self.law, self.rate);
        let lens = lengths(&law, s.size, rate);
        let n = self.taps.len() as f32;
        let fl = (law.low_hz / rate).clamp(1e-6, MAX_CORNER);
        let fh = (law.high_hz / rate).clamp(1e-6, MAX_CORNER);
        let per_s = if law.freeze {
            -0.006
        } else {
            -60.0 / s.seconds.max(1e-3)
        };
        let mut power = 0.0;
        for (t, &len) in self.taps.iter_mut().zip(&lens) {
            let depth = swing(s, len as f32);
            let reach = t.line.reach() as f32;
            t.len = (len as f32).min(reach - depth - 2.0).max(1.0);
            t.depth = depth.min(t.len - 1.0).max(0.0);
            t.inc = s.modulation_hz.max(0.0) * s.size.max(1e-4) / t.len;
            let loss = t.len / rate * per_s;
            let mid = 10f32.powf(loss / 20.0);
            let band = |decay: f32| 10f32.powf(loss / (20.0 * decay.max(1e-3)));
            t.gain_target = mid / n.sqrt();
            t.low.retune(if law.low_cut {
                Section::high_pass(fl)
            } else {
                Section::shelf(fl, band(law.decay_low) / mid, 1.0)
            });
            t.high.retune(if law.high_cut {
                Section::low_pass(fh)
            } else {
                Section::shelf(fh, 1.0, band(law.decay_high) / mid)
            });
            power += mid * mid;
        }
        let m = power / n;
        self.input_target = ((1.0 - m) / (1.0 + m)).max(0.0).sqrt();
        let (sin, cos) = ((1.0 - s.stereo.clamp(0.0, 1.0)) * FRAC_PI_4).sin_cos();
        let g = (2.0 / n).sqrt();
        self.out_target = [[cos * g, sin * g], [sin * g, cos * g]];
        self.diffusion_target = s.diffusion.clamp(0.0, 0.99);
        let max_pre = self
            .pre
            .first()
            .map_or(0, DelayLine::reach)
            .saturating_sub(2) as f32;
        self.pre_target = (s.predelay_ms.max(0.0) * 0.001 * rate).clamp(0.0, max_pre);
        self.rolloff_target = if s.high_cut_hz < 19_999.0 {
            (-TAU * s.high_cut_hz.clamp(1.0, 0.49 * rate) / rate).exp()
        } else {
            0.0
        };
        if initial {
            for t in self.taps.iter_mut() {
                t.gain = t.gain_target;
            }
            self.input = self.input_target;
            self.out = self.out_target;
            self.diffusion = self.diffusion_target;
            self.pre_delay = self.pre_target;
            self.rolloff = self.rolloff_target;
            self.rolled = [0.0; 2];
            self.ramp_left = 0;
        } else {
            self.ramp_left = self.ramp_frames;
        }
    }

    pub fn reset(&mut self) {
        self.w = 0;
        self.rolled = [0.0; 2];
        for line in self
            .pre
            .iter_mut()
            .chain(self.diffusers.iter_mut().flatten())
        {
            line.reset();
        }
        for tap in &mut self.taps {
            tap.line.reset();
            tap.phase = 0.0;
            tap.delay = tap.len;
            tap.dc = 0.0;
            for section in [&mut tap.low, &mut tap.high] {
                section.x1 = 0.0;
                section.y1 = 0.0;
            }
        }
    }

    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        for block in io.chunks_mut(BLOCK) {
            self.block(block);
        }
    }

    fn block(&mut self, io: &mut [[f32; 2]]) {
        let len = io.len();
        if len == 0 {
            return;
        }
        let frames = len as f32;
        let n = self.taps.len();
        let ramping = self.ramp_left > 0;
        let (ramp_take, ramp_inv) = if ramping {
            (len.min(self.ramp_left), 1.0 / self.ramp_left as f32)
        } else {
            (0, 0.0)
        };
        // Smoothly glide predelay at most 1 frame/frame so live predelay changes
        // never jump the read pointer.
        let pre_change = (self.pre_target - self.pre_delay).clamp(-(frames - 1e-3), frames - 1e-3);
        let pre_from = self.pre_delay;
        let pre_step = pre_change / frames;
        self.pre_delay += pre_change;
        let pre_active = pre_from > 0.0 || self.pre_delay > 0.0;

        // Each line's delay glides to where its LFO is at the block's end,
        // moving at most a frame per frame.
        let mut from = [0.0; MAX_LINES];
        let mut step = [0.0; MAX_LINES];
        let mut min_delay = f32::INFINITY;
        for ((t, from), step) in self.taps.iter_mut().zip(&mut from).zip(&mut step) {
            t.phase = (t.phase + t.inc * frames).fract();
            let to = t.len + t.depth * fast_sin_cycles_f32(t.phase);
            let change = (to - t.delay).clamp(-(frames - 1e-3), frames - 1e-3);
            *from = t.delay;
            *step = change / frames;
            let d0 = (t.delay + *step).max(1.0);
            t.delay += change;
            let d1 = t.delay.max(1.0);
            min_delay = min_delay.min(d0).min(d1);
        }

        let keep = 1.0 - self.dc_pole;
        let in_start = self.input;
        let in_delta = self.input_target - in_start;
        let diff_start = self.diffusion;
        let diff_delta = self.diffusion_target - diff_start;
        // Pre-pass: predelay + 4 stereo allpass diffusers (decoupled from FDN
        // delay lines so each diffuser ring streams hot in L1).
        let mut fed = [[0.0f32; 2]; BLOCK];
        let w0 = self.w;
        for c in 0..2 {
            let (Some(pre), Some(aps)) = (self.pre.get_mut(c), self.diffusers.get_mut(c)) else {
                continue;
            };
            let mut chan = [0.0f32; BLOCK];
            if let Some(dst) = chan.get_mut(..len) {
                for (k, (d, frame)) in dst.iter_mut().zip(io.iter()).enumerate() {
                    let w = w0.wrapping_add(k);
                    let inp = if ramping {
                        let frac = ((k + 1).min(ramp_take) as f32) * ramp_inv;
                        in_start + in_delta * frac
                    } else {
                        in_start
                    };
                    let sample = frame.get(c).copied().unwrap_or(0.0) * inp;
                    pre.write_at(w, sample);
                    *d = if pre_active {
                        let pd = (pre_from + pre_step * (k + 1) as f32).max(0.0);
                        pre.read_linear_at(w, pd)
                    } else {
                        sample
                    };
                }
                if self.law.diffusers {
                    for ap in aps {
                        for (k, v) in dst.iter_mut().enumerate() {
                            let w = w0.wrapping_add(k);
                            let g = if ramping {
                                let frac = ((k + 1).min(ramp_take) as f32) * ramp_inv;
                                diff_start + diff_delta * frac
                            } else {
                                diff_start
                            };
                            let held = ap.read_at(w);
                            let u = *v - g * held;
                            ap.write_at(w, flush(u));
                            *v = held + g * u;
                        }
                    }
                }
                for (f, &v) in fed.iter_mut().zip(dst.iter()) {
                    if let Some(slot) = f.get_mut(c) {
                        *slot = v;
                    }
                }
            }
        }

        // Fast SIMD SoA path for steady-state 16-line and 8-line networks when
        // every delay line exceeds the block length (`floor(delay) >= len`
        // guarantees block reads never alias current-block writes).
        if !ramping && min_delay >= (len as f32 + 1.0) && (n == 16 || n == 8) {
            if n == 16 {
                self.block_simd_16(io, &fed, &from, &step, keep);
            } else {
                self.block_simd_8(io, &fed, &from, &step, keep);
            }
            if self.rolloff > 0.0 {
                let p = self.rolloff;
                for frame in io.iter_mut() {
                    for (r, wet) in self.rolled.iter_mut().zip(frame.iter_mut()) {
                        *r = flush(*wet + p * (*r - *wet));
                        *wet = *r;
                    }
                }
            }
            self.w = w0.wrapping_add(len);
            return;
        }

        // General scalar path (2/4 lines, tiny rooms, or active 10 ms live
        // parameter ramp with per-sample gain/stereo/rolloff interpolation).
        let roll_start = self.rolloff;
        let roll_delta = self.rolloff_target - roll_start;
        let roll_active = roll_start > 0.0 || self.rolloff_target > 0.0;
        let [[o00, o01], [o10, o11]] = self.out;
        let [[t00, t01], [t10, t11]] = self.out_target;
        let out_delta = [[t00 - o00, t01 - o01], [t10 - o10, t11 - o11]];
        let [[d00, d01], [d10, d11]] = out_delta;
        for (k, (frame, fed_k)) in io.iter_mut().zip(&fed).enumerate() {
            let w = w0.wrapping_add(k);
            let frac = if ramping {
                ((k + 1).min(ramp_take) as f32) * ramp_inv
            } else {
                0.0
            };
            let mut y = [0.0; MAX_LINES];
            let at = (k + 1) as f32;
            for (((y, t), from), step) in y.iter_mut().zip(&*self.taps).zip(&from).zip(&step) {
                let gain = if ramping {
                    t.gain + (t.gain_target - t.gain) * frac
                } else {
                    t.gain
                };
                *y = t.line.read_linear_at(w, (from + step * at).max(1.0)) * gain;
            }
            let lines = y.get_mut(..n).unwrap_or_default();
            fwht(lines);
            let out_k = if ramping {
                [
                    [o00 + d00 * frac, o01 + d01 * frac],
                    [o10 + d10 * frac, o11 + d11 * frac],
                ]
            } else {
                [[o00, o01], [o10, o11]]
            };
            let mut wet = [0.0; 2];
            for (i, y) in lines.iter().enumerate() {
                let weights = out_k.get(i % 2).copied().unwrap_or_default();
                for (wet, weight) in wet.iter_mut().zip(weights) {
                    *wet += y * weight;
                }
            }
            for (i, (y, t)) in lines.iter().zip(self.taps.iter_mut()).enumerate() {
                let v = t.high.tick(t.low.tick(*y));
                t.dc = flush(t.dc + keep * (v - t.dc));
                let back = v - t.dc + fed_k.get(i % 2).copied().unwrap_or(0.0);
                t.line.write_at(w, flush(back));
            }
            if roll_active {
                let p = if ramping {
                    roll_start + roll_delta * frac
                } else {
                    roll_start
                };
                for (r, wet) in self.rolled.iter_mut().zip(&mut wet) {
                    *r = flush(*wet + p * (*r - *wet));
                    *wet = *r;
                }
            }
            *frame = wet;
        }
        if ramping {
            if ramp_take >= self.ramp_left {
                for t in self.taps.iter_mut() {
                    t.gain = t.gain_target;
                }
                self.input = self.input_target;
                self.diffusion = self.diffusion_target;
                self.out = self.out_target;
                self.rolloff = self.rolloff_target;
                self.ramp_left = 0;
            } else {
                let alpha = ramp_take as f32 * ramp_inv;
                for t in self.taps.iter_mut() {
                    t.gain += (t.gain_target - t.gain) * alpha;
                }
                self.input += in_delta * alpha;
                self.diffusion += diff_delta * alpha;
                for (row, d_row) in self.out.iter_mut().zip(&out_delta) {
                    for (slot, &d) in row.iter_mut().zip(d_row) {
                        *slot += d * alpha;
                    }
                }
                self.rolloff += roll_delta * alpha;
                self.ramp_left -= ramp_take;
            }
        }
        self.w = w0.wrapping_add(len);
    }

    fn block_simd_16(
        &mut self,
        io: &mut [[f32; 2]],
        fed: &[[f32; 2]; BLOCK],
        from: &[f32; MAX_LINES],
        step: &[f32; MAX_LINES],
        keep: f32,
    ) {
        let len = io.len();
        let w0 = self.w;
        let mut taps_io = [[0.0f32; 16]; BLOCK];
        let Some(taps_slice) = taps_io.get_mut(..len) else {
            return;
        };
        let Some(fed_slice) = fed.get(..len) else {
            return;
        };
        let mut low_b0 = [0.0f32; 16];
        let mut low_b1 = [0.0f32; 16];
        let mut low_a1 = [0.0f32; 16];
        let mut low_x1 = [0.0f32; 16];
        let mut low_y1 = [0.0f32; 16];
        let mut high_b0 = [0.0f32; 16];
        let mut high_b1 = [0.0f32; 16];
        let mut high_a1 = [0.0f32; 16];
        let mut high_x1 = [0.0f32; 16];
        let mut high_y1 = [0.0f32; 16];
        let mut dc = [0.0f32; 16];

        for (i, ((t, &f), &s)) in self.taps.iter().zip(from).zip(step).enumerate() {
            hadamard_read_line_linear(t.line.as_slice(), w0, f, s, t.gain, i, taps_slice);
            if let (Some(lb0), Some(lb1), Some(la1), Some(lx1), Some(ly1)) = (
                low_b0.get_mut(i),
                low_b1.get_mut(i),
                low_a1.get_mut(i),
                low_x1.get_mut(i),
                low_y1.get_mut(i),
            ) {
                (*lb0, *lb1, *la1, *lx1, *ly1) = (t.low.b0, t.low.b1, t.low.a1, t.low.x1, t.low.y1);
            }
            if let (Some(hb0), Some(hb1), Some(ha1), Some(hx1), Some(hy1), Some(d)) = (
                high_b0.get_mut(i),
                high_b1.get_mut(i),
                high_a1.get_mut(i),
                high_x1.get_mut(i),
                high_y1.get_mut(i),
                dc.get_mut(i),
            ) {
                (*hb0, *hb1, *ha1, *hx1, *hy1, *d) =
                    (t.high.b0, t.high.b1, t.high.a1, t.high.x1, t.high.y1, t.dc);
            }
        }

        let mut st = HadamardSoaState {
            low_b0: &low_b0,
            low_b1: &low_b1,
            low_a1: &low_a1,
            low_x1: &mut low_x1,
            low_y1: &mut low_y1,
            high_b0: &high_b0,
            high_b1: &high_b1,
            high_a1: &high_a1,
            high_x1: &mut high_x1,
            high_y1: &mut high_y1,
            dc: &mut dc,
            keep,
            out_weights: self.out,
        };
        hadamard_fdn_block_16(taps_slice, fed_slice, io, &mut st);

        let mut write_buf = [0.0f32; BLOCK];
        if let Some(wb) = write_buf.get_mut(..len) {
            for (i, t) in self.taps.iter_mut().enumerate() {
                if let (Some(&lx1), Some(&ly1), Some(&hx1), Some(&hy1), Some(&d)) = (
                    low_x1.get(i),
                    low_y1.get(i),
                    high_x1.get(i),
                    high_y1.get(i),
                    dc.get(i),
                ) {
                    (t.low.x1, t.low.y1, t.high.x1, t.high.y1, t.dc) = (lx1, ly1, hx1, hy1, d);
                }
                for (dst, row) in wb.iter_mut().zip(taps_slice.iter()) {
                    *dst = flush(row.get(i).copied().unwrap_or(0.0));
                }
                t.line.write_slice_at(w0, wb);
            }
        }
    }

    fn block_simd_8(
        &mut self,
        io: &mut [[f32; 2]],
        fed: &[[f32; 2]; BLOCK],
        from: &[f32; MAX_LINES],
        step: &[f32; MAX_LINES],
        keep: f32,
    ) {
        let len = io.len();
        let w0 = self.w;
        let mut taps_io = [[0.0f32; 8]; BLOCK];
        let Some(taps_slice) = taps_io.get_mut(..len) else {
            return;
        };
        let Some(fed_slice) = fed.get(..len) else {
            return;
        };
        let mut low_b0 = [0.0f32; 8];
        let mut low_b1 = [0.0f32; 8];
        let mut low_a1 = [0.0f32; 8];
        let mut low_x1 = [0.0f32; 8];
        let mut low_y1 = [0.0f32; 8];
        let mut high_b0 = [0.0f32; 8];
        let mut high_b1 = [0.0f32; 8];
        let mut high_a1 = [0.0f32; 8];
        let mut high_x1 = [0.0f32; 8];
        let mut high_y1 = [0.0f32; 8];
        let mut dc = [0.0f32; 8];

        for (i, ((t, &f), &s)) in self.taps.iter().zip(from).zip(step).enumerate() {
            hadamard_read_line_linear(t.line.as_slice(), w0, f, s, t.gain, i, taps_slice);
            if let (Some(lb0), Some(lb1), Some(la1), Some(lx1), Some(ly1)) = (
                low_b0.get_mut(i),
                low_b1.get_mut(i),
                low_a1.get_mut(i),
                low_x1.get_mut(i),
                low_y1.get_mut(i),
            ) {
                (*lb0, *lb1, *la1, *lx1, *ly1) = (t.low.b0, t.low.b1, t.low.a1, t.low.x1, t.low.y1);
            }
            if let (Some(hb0), Some(hb1), Some(ha1), Some(hx1), Some(hy1), Some(d)) = (
                high_b0.get_mut(i),
                high_b1.get_mut(i),
                high_a1.get_mut(i),
                high_x1.get_mut(i),
                high_y1.get_mut(i),
                dc.get_mut(i),
            ) {
                (*hb0, *hb1, *ha1, *hx1, *hy1, *d) =
                    (t.high.b0, t.high.b1, t.high.a1, t.high.x1, t.high.y1, t.dc);
            }
        }

        let mut st = HadamardSoaState {
            low_b0: &low_b0,
            low_b1: &low_b1,
            low_a1: &low_a1,
            low_x1: &mut low_x1,
            low_y1: &mut low_y1,
            high_b0: &high_b0,
            high_b1: &high_b1,
            high_a1: &high_a1,
            high_x1: &mut high_x1,
            high_y1: &mut high_y1,
            dc: &mut dc,
            keep,
            out_weights: self.out,
        };
        hadamard_fdn_block_8(taps_slice, fed_slice, io, &mut st);

        let mut write_buf = [0.0f32; BLOCK];
        if let Some(wb) = write_buf.get_mut(..len) {
            for (i, t) in self.taps.iter_mut().enumerate() {
                if let (Some(&lx1), Some(&ly1), Some(&hx1), Some(&hy1), Some(&d)) = (
                    low_x1.get(i),
                    low_y1.get(i),
                    high_x1.get(i),
                    high_y1.get(i),
                    dc.get(i),
                ) {
                    (t.low.x1, t.low.y1, t.high.x1, t.high.y1, t.dc) = (lx1, ly1, hx1, hy1, d);
                }
                for (dst, row) in wb.iter_mut().zip(taps_slice.iter()) {
                    *dst = flush(row.get(i).copied().unwrap_or(0.0));
                }
                t.line.write_slice_at(w0, wb);
            }
        }
    }
}

fn lines(law: &HadamardNetwork) -> usize {
    usize::from(law.lines)
        .clamp(2, MAX_LINES)
        .next_power_of_two()
}

/// How far, in frames, a line `len` frames long swings.
fn swing(s: Settings, len: f32) -> f32 {
    (s.modulation_ms.max(0.0) * 0.001 * len / s.size.max(1e-4)).max(0.0)
}

/// The lines' lengths, frames, shortest first: geometric from the room's
/// crossing at `size` s, each the next prime.
fn lengths(law: &HadamardNetwork, size: f32, rate: f32) -> [usize; MAX_LINES] {
    let n = lines(law) as f32;
    let a = (n / 2.0).powf(law.shape);
    let r = (2.0 * a).powf(-1.0 / (n - 1.0));
    let crossing = size.max(1e-4) * rate;
    let base = n * crossing * (1.0 - r) / (1.0 - r.powf(n + 1.0));
    let mut lens = [0; MAX_LINES];
    for (k, len) in lens.iter_mut().take(lines(law)).enumerate() {
        *len = next_prime((base * r.powi(k as i32)) as usize);
    }
    lens.get_mut(..lines(law))
        .unwrap_or_default()
        .sort_unstable();
    lens
}

/// The first prime at or above `n`, at most [`MAX_PRIME`].
fn next_prime(n: usize) -> usize {
    let prime = |p: usize| {
        p >= 2
            && (2..)
                .take_while(|d| d * d <= p)
                .all(|d| !p.is_multiple_of(d))
    };
    (n.max(2)..MAX_PRIME)
        .find(|&p| prime(p))
        .unwrap_or(MAX_PRIME)
}

/// The unnormalised fast Walsh–Hadamard transform of `y`, a power of two
/// long.
pub(crate) fn fwht(y: &mut [f32]) {
    kontra_dsp_core::simd::reverb::fwht_inplace(y);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_twenty_metre_room_has_eight_primes_an_octave_apart() {
        let law = HadamardNetwork {
            lines: 8,
            shape: 0.0,
            diffusers: true,
            diffuser_ms: 5.0,
            decay_low: 1.0,
            decay_high: 1.0,
            low_hz: 250.0,
            high_hz: 12_000.0,
            low_cut: false,
            high_cut: false,
            freeze: false,
        };
        let lens = lengths(&law, 20.0 / 340.0, 48_000.0);
        let lens = &lens[..8];
        assert!(lens.iter().all(|&l| next_prime(l) == l), "{lens:?}");
        assert!(lens.is_sorted(), "{lens:?}");
        let spread = lens[7] as f32 / lens[0] as f32;
        assert!((spread - 2.0).abs() < 0.01, "{lens:?}");
    }

    #[test]
    fn the_transform_squared_is_n_times_identity() {
        let mut y = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
        fwht(&mut y);
        fwht(&mut y);
        assert_eq!(y, [8.0, 16.0, 24.0, 32.0, 40.0, 48.0, 56.0, 64.0]);
    }

    #[test]
    fn live_updates_ramp_smoothly_and_honor_grown_predelay_and_size() {
        let law = HadamardNetwork {
            lines: 8,
            shape: 0.0,
            diffusers: true,
            diffuser_ms: 5.0,
            decay_low: 1.0,
            decay_high: 1.0,
            low_hz: 250.0,
            high_hz: 12_000.0,
            low_cut: false,
            high_cut: false,
            freeze: false,
        };
        let initial = Settings {
            seconds: 1.0,
            size: 10.0 / 340.0,
            damping: 0.0,
            diffusion: 0.4,
            predelay_ms: 0.0,
            high_cut_hz: 20_000.0,
            low_shelf_db: 0.0,
            stereo: 1.0,
            modulation_ms: 0.0,
            modulation_hz: 1.0,
        };
        let mut h = Hadamard::new(law, initial, 48_000);
        // Prime the tank with a smooth sine burst so the tail is populated.
        let mut buf = [[0.0f32; 2]; 256];
        for (i, frame) in buf.iter_mut().enumerate() {
            let s = (i as f32 * 0.04).sin() * 0.25;
            *frame = [s, s];
        }
        h.process(&mut buf);
        let tail_before = buf[255];

        // Live parameter change: longer decay, larger room, non-zero predelay,
        // higher diffusion, narrower stereo, active rolloff, non-zero modulation.
        let updated = Settings {
            seconds: 6.0,
            size: 40.0 / 340.0,
            damping: 0.0,
            diffusion: 0.85,
            predelay_ms: 40.0,
            high_cut_hz: 4_000.0,
            low_shelf_db: 0.0,
            stereo: 0.2,
            modulation_ms: 3.0,
            modulation_hz: 0.8,
        };
        h.set(updated);
        assert!(
            h.ramp_left > 0,
            "live update should engage smooth 10 ms ramp"
        );
        // Headroom allocation must let grown predelay and room length take effect.
        assert!(
            (h.pre_target - 40.0 * 48.0).abs() < 1.0,
            "grown predelay should not be clamped to 0: {}",
            h.pre_target
        );
        let expected_lens = lengths(&law, updated.size, 48_000.0);
        assert!(
            (h.taps[7].len - expected_lens[7] as f32).abs() < 1.0,
            "grown room length should not be clamped: {} vs {}",
            h.taps[7].len,
            expected_lens[7]
        );

        // Process across the 10 ms ramp and verify finite, click-free output.
        let mut max_jump = 0.0f32;
        let mut prev = tail_before;
        let mut out = [[0.0f32; 2]; 1024];
        h.process(&mut out);
        for frame in &out {
            assert!(frame[0].is_finite() && frame[1].is_finite());
            max_jump = max_jump
                .max((frame[0] - prev[0]).abs())
                .max((frame[1] - prev[1]).abs());
            prev = *frame;
        }
        assert_eq!(
            h.ramp_left, 0,
            "10 ms ramp must complete within 1024 frames"
        );
        assert!(
            max_jump < 0.25,
            "live update produced click/jump={max_jump}"
        );
        assert!(
            (h.diffusion - 0.85).abs() < 1e-5 && h.rolloff > 0.0,
            "targets must settle cleanly after ramp"
        );
    }
}
