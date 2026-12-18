//! A 2x polyphase IIR halfband (Laurent de Soras' HIIR design): two branches
//! of first-order allpasses `y = (x − y₁)·c + x₁`, passband to 20 kHz, ~78 dB stopband.
const MAX: usize = 8;
const PAIRS: usize = MAX / 2;
type Lanes = [f32; 4];

#[derive(Clone, Debug, PartialEq)]
pub struct Halfband {
    coefs: [Lanes; PAIRS],
    pairs: usize,
    up: [[Lanes; 2]; PAIRS],
    down: [[Lanes; 2]; PAIRS],
    phase: bool,
    held_in: [f32; 2],
    held_out: [f32; 2],
}

#[inline(always)]
fn step(coefs: &[Lanes], mem: &mut [[Lanes; 2]], mut v: Lanes) -> Lanes {
    for (c, [x, y]) in coefs.iter().zip(mem) {
        let t = [
            (v[0] - y[0]) * c[0] + x[0],
            (v[1] - y[1]) * c[1] + x[1],
            (v[2] - y[2]) * c[2] + x[2],
            (v[3] - y[3]) * c[3] + x[3],
        ];
        (*x, *y, v) = (v, t, t);
    }
    v
}

#[inline(always)]
fn flush_mem(mem: &mut [[Lanes; 2]]) {
    for v in mem.iter_mut().flatten().flatten() {
        if v.abs() < 1e-20 {
            *v = 0.0;
        }
    }
}

impl Halfband {
    #[must_use]
    pub fn new(rate: u32) -> Self {
        thread_local! {
            static LAST: std::cell::Cell<Option<(u32, [Lanes; PAIRS], usize)>> =
                const { std::cell::Cell::new(None) };
        }
        let (coefs, pairs) = match LAST.get() {
            Some((r, coefs, pairs)) if r == rate => (coefs, pairs),
            _ => {
                let ref_hz = f64::from(rate.clamp(1, 48_000));
                let edge = 20_000f64.min(0.45 * ref_hz);
                let (c, count) = design(edge / ref_hz / 2.0, 78.0);
                let mut coefs = [[0.0; 4]; PAIRS];
                for (lanes, [c0, c1]) in coefs.iter_mut().zip(c.as_chunks::<2>().0) {
                    *lanes = [*c0, *c0, *c1, *c1];
                }
                LAST.set(Some((rate, coefs, count / 2)));
                (coefs, count / 2)
            }
        };
        Self {
            coefs,
            pairs,
            up: [[[0.0; 4]; 2]; PAIRS],
            down: [[[0.0; 4]; 2]; PAIRS],
            phase: false,
            held_in: [0.0; 2],
            held_out: [0.0; 2],
        }
    }
    #[must_use]
    pub const fn pairs(&self) -> usize {
        self.pairs
    }
    #[inline]
    pub fn process(&mut self, io: &mut [[f32; 2]], mut f: impl FnMut([f32; 2]) -> [f32; 2]) {
        let pairs = self.pairs.min(PAIRS);
        let coefs = self.coefs.get(..pairs).unwrap_or_default();
        let (up, down) = (
            self.up.get_mut(..pairs).unwrap_or_default(),
            self.down.get_mut(..pairs).unwrap_or_default(),
        );
        for frame in io.iter_mut() {
            let [l, r] = *frame;
            let [a0, a1, b0, b1] = step(coefs, up, [l, r, l, r]);
            let ([a0, a1], [b0, b1]) = (f([a0, a1]), f([b0, b1]));
            let [a0, a1, b0, b1] = step(coefs, down, [b0, b1, a0, a1]);
            *frame = [0.5 * (a0 + b0), 0.5 * (a1 + b1)];
        }
        flush_mem(up);
        flush_mem(down);
    }
    #[inline]
    pub fn process_down2(&mut self, io: &mut [[f32; 2]], mut core: impl FnMut(&mut [[f32; 2]])) {
        let pairs = self.pairs.min(PAIRS);
        let coefs = self.coefs.get(..pairs).unwrap_or_default();
        let (up, down) = (
            self.up.get_mut(..pairs).unwrap_or_default(),
            self.down.get_mut(..pairs).unwrap_or_default(),
        );
        let mut low = [[0.0f32; 2]; 32];
        for chunk in io.chunks_mut(64) {
            let (first_odd, mut count) = (usize::from(!self.phase), 0usize);
            for frame in chunk.iter_mut() {
                let x = *frame;
                if !self.phase {
                    (self.held_in, *frame, self.phase) = (x, self.held_out, true);
                } else {
                    let [a0, a1, b0, b1] =
                        step(coefs, down, [x[0], x[1], self.held_in[0], self.held_in[1]]);
                    flush_mem(down);
                    if let Some(dst) = low.get_mut(count) {
                        *dst = [0.5 * (a0 + b0), 0.5 * (a1 + b1)];
                        count += 1;
                    }
                    self.phase = false;
                }
            }
            if let Some(low_slice) = low.get_mut(..count)
                && !low_slice.is_empty()
            {
                core(low_slice);
                let n = chunk.len();
                for (k, &[yl, yr]) in low_slice.iter().enumerate() {
                    let [u0, u1, u2, u3] = step(coefs, up, [yl, yr, yl, yr]);
                    flush_mem(up);
                    let oi = first_odd + 2 * k;
                    if let Some(dst) = chunk.get_mut(oi) {
                        *dst = [u0, u1];
                    }
                    if let Some(dst) = chunk.get_mut(oi + 1)
                        && oi + 1 < n
                    {
                        *dst = [u2, u3];
                    } else {
                        self.held_out = [u2, u3];
                    }
                }
            }
        }
    }

    /// The oversampler's input-to-output delay in whole frames at `rate`.
    #[must_use]
    pub fn latency(rate: u32) -> u32 {
        crate::halfband::impulse_delay(|io| Self::new(rate).process(io, |f| f))
    }

    /// Whether all allpass states have decayed below `-200 dB`.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        let pairs = self.pairs.min(PAIRS);
        let (up, down) = (
            self.up.get(..pairs).unwrap_or_default(),
            self.down.get(..pairs).unwrap_or_default(),
        );
        self.held_in
            .iter()
            .chain(&self.held_out)
            .all(|v| v.abs() < 1e-10)
            && up
                .iter()
                .chain(down)
                .flatten()
                .flatten()
                .all(|v| v.abs() < 1e-10)
    }
    pub fn reset(&mut self) {
        (self.up, self.down) = ([[[0.0; 4]; 2]; PAIRS], [[[0.0; 4]; 2]; PAIRS]);
        (self.phase, self.held_in, self.held_out) = (false, [0.0; 2], [0.0; 2]);
    }
}

fn design(t: f64, attenuation: f64) -> ([f32; MAX], usize) {
    use std::f64::consts::PI;
    let k = (PI * t).tan().powi(2);
    let s = (1.0 - k * k).sqrt().sqrt();
    let e = ((1.0 - s) * 0.5) / (s + 1.0);
    let (e4, e5) = (e.powi(4), e.powi(5));
    let q = e5 * e4 * e4 * 150.0 + e5 * e4 * 15.0 + e + 2.0 * e5;
    let d = 10f64.powf(attenuation * -0.05);
    let a = (d * d) / (1.0 - d * d);
    let n = (((a * a * 0.0625).ln() / q.ln() - 1.0) * 0.5)
        .ceil()
        .max(1.0);
    let n = (n as usize).next_multiple_of(2).min(MAX);
    let (order, q4, mut out) = ((n * 2 + 1) as f64, q.powf(0.25), [0f32; MAX]);
    for (c, slot) in out.iter_mut().take(n).enumerate() {
        let c = (c + 1) as f64;
        let num: f64 = (0..4)
            .map(|i| {
                let i = f64::from(i);
                q.powf((i + 1.0) * i) * (-1f64).powf(i) * ((2.0 * i + 1.0) * PI / order * c).sin()
            })
            .sum();
        let den: f64 = (1..4)
            .map(|i| {
                let i = f64::from(i);
                q.powf(i * i) * (-1f64).powf(i) * (2.0 * i * PI / order * c).cos()
            })
            .sum();
        let ww = (2.0 * q4 * num / (2.0 * den + 1.0)).powi(2);
        let x = ((1.0 - ww / k) * (1.0 - ww * k)).sqrt() / (ww + 1.0);
        *slot = ((1.0 - x) / (x + 1.0)) as f32;
    }
    (out, n)
}

/// Whole-frame centroid delay of `process`'s response to a stereo unit impulse
/// (the oversamplers' latency, used to align parallel chains).
pub(crate) fn impulse_delay(process: impl FnOnce(&mut [[f32; 2]])) -> u32 {
    let mut frame = [[0.0f32; 2]; 128];
    frame[0] = [1.0; 2];
    process(&mut frame);
    let (num, den) = frame
        .iter()
        .enumerate()
        .fold((0.0f64, 0.0f64), |(n, d), (i, f)| {
            let x = 0.5 * (f64::from(f[0]) + f64::from(f[1]));
            (n + i as f64 * x, d + x)
        });
    (num / den).round().max(1.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halfband_keeps_three_allpass_pairs_across_all_standard_rates() {
        for rate in [44_100, 48_000, 88_200, 96_000, 176_400, 192_000] {
            assert_eq!(Halfband::new(rate).pairs(), 3, "rate={rate}");
        }
    }

    #[test]
    fn process_down2_is_bit_exact_across_odd_and_even_block_splits() {
        let src: Vec<[f32; 2]> = (0..257)
            .map(|i| {
                let t = i as f32 * 0.09;
                [0.7 * t.sin(), 0.5 * (t * 1.31).cos()]
            })
            .collect();
        let run = |bsz: usize| {
            let mut outer = Halfband::new(192_000);
            let mut inner = Halfband::new(96_000);
            let mut st = [0.0f32; 2];
            let mut out = src.clone();
            for c in out.chunks_mut(bsz) {
                outer.process_down2(c, |mid| {
                    inner.process_down2(mid, |low| {
                        for f in low {
                            st = [
                                0.85 * st[0] + 0.15 * (2.5 * f[0]).tanh(),
                                0.85 * st[1] + 0.15 * (2.5 * f[1]).tanh(),
                            ];
                            *f = st;
                        }
                    });
                });
            }
            out
        };
        let whole = run(257);
        for bsz in [1, 7, 13, 64] {
            assert_eq!(run(bsz), whole, "bsz={bsz}");
        }
    }
}
