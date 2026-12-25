//! A 2x polyphase IIR halfband (Laurent de Soras' HIIR design): two branches
//! of first-order allpasses `y = (x − y₁)·c + x₁`, passband to 20 kHz, ~78 dB stopband.
/// 78 dB takes three pairs at every sample rate: the band edge stays
/// between 0.208 and 0.225 of the doubled rate (tested below).
const MAX: usize = 6;
pub(crate) const PAIRS: usize = MAX / 2;
pub(crate) type Lanes = [f32; 4];

#[derive(Clone, Debug, PartialEq)]
pub struct Halfband {
    pub(crate) coefs: [Lanes; PAIRS],
    pub(crate) up: [[Lanes; 2]; PAIRS],
    pub(crate) down: [[Lanes; 2]; PAIRS],
}

#[inline(always)]
fn step_lanes_4(v: Lanes, c: Lanes, x: &mut Lanes, y: &mut Lanes) -> Lanes {
    let t = [
        v[0].algebraic_sub(y[0])
            .algebraic_mul(c[0])
            .algebraic_add(x[0]),
        v[1].algebraic_sub(y[1])
            .algebraic_mul(c[1])
            .algebraic_add(x[1]),
        v[2].algebraic_sub(y[2])
            .algebraic_mul(c[2])
            .algebraic_add(x[2]),
        v[3].algebraic_sub(y[3])
            .algebraic_mul(c[3])
            .algebraic_add(x[3]),
    ];
    *x = v;
    *y = t;
    t
}

#[inline(always)]
fn flush_mem(mem: &mut [[Lanes; 2]]) {
    for v in mem.iter_mut().flatten().flatten() {
        if !v.is_finite() || v.abs() < 1e-20 {
            *v = 0.0;
        }
    }
}

impl Halfband {
    #[must_use]
    pub fn new(rate: u32) -> Self {
        thread_local! {
            static LAST: std::cell::Cell<Option<(u32, [Lanes; PAIRS])>> =
                const { std::cell::Cell::new(None) };
        }
        let coefs = match LAST.get() {
            Some((r, coefs)) if r == rate => coefs,
            _ => {
                let c = design(band_edge(rate));
                let mut coefs = [[0.0; 4]; PAIRS];
                for (lanes, [c0, c1]) in coefs.iter_mut().zip(c.as_chunks::<2>().0) {
                    *lanes = [*c0, *c0, *c1, *c1];
                }
                LAST.set(Some((rate, coefs)));
                coefs
            }
        };
        Self {
            coefs,
            up: [[[0.0; 4]; 2]; PAIRS],
            down: [[[0.0; 4]; 2]; PAIRS],
        }
    }

    #[inline(always)]
    pub(crate) fn flush_states(&mut self) {
        flush_mem(&mut self.up);
        flush_mem(&mut self.down);
    }

    /// Runs 2x oversampled stereo `f` inside an already-dispatched
    /// `moose_simd::vectorize` region (avoids nested CPU-tier dispatch).
    #[inline(always)]
    pub(crate) fn process_in_vectorize(
        &mut self,
        io: &mut [[f32; 2]],
        mut f: impl FnMut([f32; 2]) -> [f32; 2],
    ) {
        let [c0, c1, c2] = self.coefs;
        let [[mut ux0, mut uy0], [mut ux1, mut uy1], [mut ux2, mut uy2]] = self.up;
        let [[mut dx0, mut dy0], [mut dx1, mut dy1], [mut dx2, mut dy2]] = self.down;
        for frame in io.iter_mut() {
            let [l, r] = *frame;
            let t0 = step_lanes_4([l, r, l, r], c0, &mut ux0, &mut uy0);
            let t1 = step_lanes_4(t0, c1, &mut ux1, &mut uy1);
            let [a0, a1, b0, b1] = step_lanes_4(t1, c2, &mut ux2, &mut uy2);
            let ([sa0, sa1], [sb0, sb1]) = (f([a0, a1]), f([b0, b1]));
            let t0 = step_lanes_4([sb0, sb1, sa0, sa1], c0, &mut dx0, &mut dy0);
            let t1 = step_lanes_4(t0, c1, &mut dx1, &mut dy1);
            let [o0, o1, o2, o3] = step_lanes_4(t1, c2, &mut dx2, &mut dy2);
            *frame = [
                0.5f32.algebraic_mul(o0.algebraic_add(o2)),
                0.5f32.algebraic_mul(o1.algebraic_add(o3)),
            ];
        }
        self.up[0] = [ux0, uy0];
        self.up[1] = [ux1, uy1];
        self.up[2] = [ux2, uy2];
        self.down[0] = [dx0, dy0];
        self.down[1] = [dx1, dy1];
        self.down[2] = [dx2, dy2];
        self.flush_states();
    }

    #[inline]
    pub fn process(&mut self, io: &mut [[f32; 2]], f: impl FnMut([f32; 2]) -> [f32; 2]) {
        struct Work<'a, F> {
            hb: &'a mut Halfband,
            io: &'a mut [[f32; 2]],
            f: F,
        }
        impl<F: FnMut([f32; 2]) -> [f32; 2]> moose_simd::Vectorize for Work<'_, F> {
            type Output = ();
            #[inline(always)]
            fn run(self) {
                self.hb.process_in_vectorize(self.io, self.f);
            }
        }
        moose_simd::vectorize(Work { hb: self, io, f });
    }

    /// The oversampler's input-to-output delay in whole frames at `rate`.
    #[must_use]
    pub fn latency(rate: u32) -> u32 {
        crate::halfband::impulse_delay(|io| Self::new(rate).process(io, |f| f))
    }

    /// Whether all allpass states have decayed below `-200 dB`.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.up
            .iter()
            .chain(&self.down)
            .flatten()
            .flatten()
            .all(|v| v.abs() < 1e-10)
    }
    pub fn reset(&mut self) {
        (self.up, self.down) = ([[[0.0; 4]; 2]; PAIRS], [[[0.0; 4]; 2]; PAIRS]);
    }
}

/// 20 kHz, or 0.45 of a rate too low for that, as a part of the doubled rate.
fn band_edge(rate: u32) -> f64 {
    let ref_hz = f64::from(rate.clamp(1, 48_000));
    20_000f64.min(0.45 * ref_hz) / ref_hz / 2.0
}

/// The elliptic filter's `k` and nome `q` for band edge `t` (of the doubled rate).
fn nome(t: f64) -> (f64, f64) {
    let k = (std::f64::consts::PI * t).tan().powi(2);
    let s = (1.0 - k * k).sqrt().sqrt();
    let e = ((1.0 - s) * 0.5) / (s + 1.0);
    let (e4, e5) = (e.powi(4), e.powi(5));
    (k, e5 * e4 * e4 * 150.0 + e5 * e4 * 15.0 + e + 2.0 * e5)
}

fn design(t: f64) -> [f32; MAX] {
    use std::f64::consts::PI;
    let (k, q) = nome(t);
    let (order, q4, mut out) = ((MAX * 2 + 1) as f64, q.powf(0.25), [0f32; MAX]);
    for (c, slot) in out.iter_mut().enumerate() {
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
    out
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
    fn three_pairs_reach_the_stopband_at_every_rate() {
        for rate in [1, 8_000, 22_050, 32_000, 44_100, 44_445, 48_000, 192_000] {
            let d = 10f64.powf(78.0 * -0.05);
            let a = (d * d) / (1.0 - d * d);
            let (_, q) = nome(band_edge(rate));
            let n = (((a * a * 0.0625).ln() / q.ln() - 1.0) * 0.5).ceil();
            assert_eq!((n as usize).next_multiple_of(2), MAX, "rate={rate}");
        }
    }
}
