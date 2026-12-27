//! An overdrive pedal: one-pole splits around a clipping curve run at four
//! times the rate (cubic interpolation up, a 16-tap FIR down), its dry path
//! and the shaped one mixed back through a tone low-pass, with a feedback
//! of the shaped band into the next frame's input split. Ported from v2
//! sampler-core dsp/color/skreamer.rs, itself checked against the native
//! core under emulation; the format translators carry the knob laws and
//! the curve. It is its own class because the native core
//! feeds the shaped band back into the input split, which `Shaper` cannot.
use std::borrow::Cow;
use std::f32::consts::TAU;
/// Four lanes: one per stage of the split, or one per upsampled phase.
type Lanes = [f32; 4];
/// Cubic interpolation rows for phases 1..=3 (phase 0 is exact `a[1]`).
const UP1: Lanes = [-0.070_312_5, 0.867_187_5, 0.226_562_5, -0.023_437_5];
const UP2: Lanes = [-0.0625, 0.5625, 0.5625, -0.0625];
const UP3: Lanes = [-0.023_437_5, 0.226_562_5, 0.867_187_5, -0.070_312_5];
/// The decimating FIR, by delay (now, 1, 2, 3) and phase, in 512ths.
/// Lane 3 is zero in c0, c2, c3 and `0.25` in c1.
const C0: [f32; 3] = [-3.0 / 512.0, -8.0 / 512.0, -9.0 / 512.0];
const C1: [f32; 3] = [29.0 / 512.0, 72.0 / 512.0, 111.0 / 512.0];
const C1_L3: f32 = 128.0 / 512.0;
const C2: [f32; 3] = [111.0 / 512.0, 72.0 / 512.0, 29.0 / 512.0];
const C3: [f32; 3] = [-9.0 / 512.0, -8.0 / 512.0, -3.0 / 512.0];
/// Frames per gain step: gains move in 32-frame blocks.
const BLOCK: u32 = 32;
/// How long the gains take to rise after `new` or `reset`: long enough not
/// to click.
const RAMP_SECONDS: f32 = 0.01;
/// The pedal's settings in physical terms.
#[derive(Clone, Debug, PartialEq)]
pub struct Voicing {
    /// The input split's three one-pole corners in Hz (bass, then two
    /// fixed high-passes).
    pub split_hz: [f32; 3],
    /// The output smoothers' corners in Hz: an envelope, the feedback band
    /// (bright) and the tone low-pass.
    pub smooth_hz: [f32; 3],
    /// Linear gain into the curve.
    pub drive: f32,
    /// Linear gain of the dry band.
    pub mix: f32,
    /// Linear output gain.
    pub level: f32,
    /// The clipping curve at 256 points over inputs -128..=127.
    pub curve: Cow<'static, [f32]>,
}
/// Fixed 3-pair (~78 dB, 20 kHz @ 48 kHz) HIIR allpass coefficients `[c0, c0, c1, c1]`.
const HI_COEFS: [Lanes; 3] = [
    [0.077_115_08, 0.077_115_08, 0.265_968_53, 0.265_968_53],
    [0.482_070_62, 0.482_070_62, 0.685_194_5, 0.685_194_5],
    [0.845_251_2, 0.845_251_2, 0.962_094_55, 0.962_094_55],
];
#[derive(Clone, Copy, Debug, PartialEq)]
struct HiBand {
    up: [Lanes; 3],
    down: [Lanes; 3],
    held_in: [f32; 2],
    held_out: [f32; 2],
    phase: bool,
}
impl HiBand {
    const fn new() -> Self {
        Self {
            up: [[0.0; 4]; 3],
            down: [[0.0; 4]; 3],
            held_in: [0.0; 2],
            held_out: [0.0; 2],
            phase: false,
        }
    }
    #[inline(always)]
    fn step(mem: &mut [Lanes; 3], mut v: Lanes) -> Lanes {
        for (c, s) in HI_COEFS.iter().zip(mem.iter_mut()) {
            let y = [
                c[0] * v[0] + s[0],
                c[1] * v[1] + s[1],
                c[2] * v[2] + s[2],
                c[3] * v[3] + s[3],
            ];
            *s = [
                kontra_dsp_core::flush_f32(v[0] - c[0] * y[0]),
                kontra_dsp_core::flush_f32(v[1] - c[1] * y[1]),
                kontra_dsp_core::flush_f32(v[2] - c[2] * y[2]),
                kontra_dsp_core::flush_f32(v[3] - c[3] * y[3]),
            ];
            v = y;
        }
        v
    }
    fn process_down2(&mut self, io: &mut [[f32; 2]], mut core: impl FnMut(&mut [[f32; 2]])) {
        let mut low = [[0.0f32; 2]; 32];
        for chunk in io.chunks_mut(64) {
            let (first_odd, mut count) = (usize::from(!self.phase), 0usize);
            for frame in chunk.iter_mut() {
                let x = *frame;
                if !self.phase {
                    (self.held_in, *frame, self.phase) = (x, self.held_out, true);
                } else {
                    let [a0, a1, b0, b1] = Self::step(
                        &mut self.down,
                        [x[0], x[1], self.held_in[0], self.held_in[1]],
                    );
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
                    let [u0, u1, u2, u3] = Self::step(&mut self.up, [yl, yr, yl, yr]);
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
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum HiRate {
    TwoX(HiBand),
    FourX(HiBand, HiBand),
}
const fn rate_plan(rate: u32) -> (u32, Option<HiRate>) {
    let r = if rate > 0 { rate } else { 1 };
    if r > 96_000 {
        let low = if r / 4 > 0 { r / 4 } else { 1 };
        (low, Some(HiRate::FourX(HiBand::new(), HiBand::new())))
    } else if r > 48_000 {
        let low = if r / 2 > 0 { r / 2 } else { 1 };
        (low, Some(HiRate::TwoX(HiBand::new())))
    } else {
        (r, None)
    }
}
/// A stereo overdrive and its state.
#[derive(Clone, Debug, PartialEq)]
pub struct Overdrive {
    split: Lanes,
    smooth: Lanes,
    target: Lanes,
    curve: Cow<'static, [f32]>,
    gain: Lanes,
    step: Lanes,
    blocks: u32,
    frames: u32,
    ramp: u32,
    ch: [[Lanes; 8]; 2],
    hi: Option<HiRate>,
}
fn coefficient(hz: f32, rate: u32) -> f32 {
    (TAU * hz / rate.max(1) as f32).clamp(0.0, 1.0)
}
impl Overdrive {
    /// At `v`, its gains rising from zero over about 10 ms.
    #[must_use]
    pub fn new(v: Voicing, rate: u32) -> Self {
        let (core_rate, hi) = rate_plan(rate);
        let ramp = ((core_rate as f32 * RAMP_SECONDS / BLOCK as f32 + 0.5) as u32).max(1);
        let mut o = Self {
            split: [0.0; 4],
            smooth: [0.0; 4],
            target: [0.0; 4],
            curve: Cow::Borrowed(&[]),
            gain: [0.0; 4],
            step: [0.0; 4],
            blocks: 0,
            frames: 0,
            ramp,
            ch: [[[0.0; 4]; 8]; 2],
            hi,
        };
        o.set(v, rate);
        o
    }
    /// Moves to `v`; the gains glide there over the same ramp, the state
    /// carries on.
    pub fn set(&mut self, v: Voicing, rate: u32) {
        let core_rate = if rate > 96_000 {
            if !matches!(self.hi.as_ref(), Some(HiRate::FourX(_, _))) {
                self.hi = rate_plan(rate).1;
            }
            (rate / 4).max(1)
        } else if rate > 48_000 {
            if !matches!(self.hi.as_ref(), Some(HiRate::TwoX(_))) {
                self.hi = rate_plan(rate).1;
            }
            (rate / 2).max(1)
        } else {
            self.hi = None;
            rate.max(1)
        };
        let [b, h1, h2] = v.split_hz.map(|hz| coefficient(hz, core_rate));
        let [e, bright, tone] = v.smooth_hz.map(|hz| coefficient(hz, core_rate));
        (self.split, self.smooth, self.curve) = ([b, h1, h2, 0.0], [e, bright, tone, 0.0], v.curve);
        let target = [v.drive, v.mix, v.level, 0.0].map(|g| if g.is_finite() { g } else { 0.0 });
        if target != self.target {
            self.target = target;
            let frames = (self.ramp * BLOCK) as f32;
            for ((s, t), g) in self.step.iter_mut().zip(target).zip(self.gain) {
                *s = (t - g) / frames;
            }
            (self.blocks, self.frames) = (self.ramp, 0);
        }
    }
    fn flush_ch(&mut self) {
        // The state feeds back and there is no FTZ on the audio thread:
        // a decaying tail must not go subnormal.
        for v in self.ch.as_flattened_mut().as_flattened_mut() {
            if v.abs() < f32::MIN_POSITIVE {
                *v = 0.0;
            }
        }
    }
    /// Drives `io` (frames of `[left, right]`) in place.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if let Some(mut hi) = self.hi.take() {
            match &mut hi {
                HiRate::TwoX(hb) => hb.process_down2(io, |low| self.process_core(low)),
                HiRate::FourX(outer, inner) => outer.process_down2(io, |mid| {
                    inner.process_down2(mid, |low| self.process_core(low));
                }),
            }
            self.hi = Some(hi);
            return;
        }
        self.process_core(io);
    }
    fn process_core(&mut self, mut io: &mut [[f32; 2]]) {
        let (split, smooth) = (self.split, self.smooth);
        while !io.is_empty() {
            if self.frames == 0 {
                if self.blocks == 0 {
                    (self.gain, self.step) = (self.target, [0.0; 4]);
                } else {
                    self.blocks -= 1;
                }
                self.frames = BLOCK;
                self.flush_ch();
            }
            let n = io.len().min(self.frames as usize);
            let (chunk, rest) = io.split_at_mut(n);
            io = rest;
            self.frames -= n as u32;
            let settled = self.blocks == 0 && self.step == [0.0; 4];
            let curve = self.curve.as_ref();
            let mut gain = self.gain;
            let step = self.step;
            #[allow(
                clippy::too_many_arguments,
                reason = "per-chunk kernel takes each state buffer and coefficient separately"
            )]
            fn run_chunk(
                ch: &mut [[[f32; 4]; 8]; 2],
                chunk: &mut [[f32; 2]],
                gain: &mut [f32; 4],
                step: [f32; 4],
                settled: bool,
                split: Lanes,
                smooth: Lanes,
                mut look: impl FnMut(f32) -> f32,
            ) {
                for frame in chunk {
                    if !settled {
                        for (g, s) in gain.iter_mut().zip(step) {
                            *g += s;
                        }
                    }
                    frame[0] = sample_core(&mut ch[0], frame[0], *gain, split, smooth, &mut look);
                    frame[1] = sample_core(&mut ch[1], frame[1], *gain, split, smooth, &mut look);
                }
            }
            if let Some(table) = curve.first_chunk::<256>() {
                kontra_dsp_core::simd::drive::overdrive_stereo_chunk(
                    &mut self.ch,
                    chunk,
                    &mut gain,
                    step,
                    settled,
                    split,
                    smooth,
                    table,
                );
            } else {
                run_chunk(
                    &mut self.ch,
                    chunk,
                    &mut gain,
                    step,
                    settled,
                    split,
                    smooth,
                    |m| lookup_curve(curve, m),
                );
            }
            if !settled {
                self.gain = gain;
            }
        }
    }
    /// Returns `true` when the initial gain ramp has settled and the clipping
    /// curve is a standard 256-point table eligible for SoA batch processing.
    #[must_use]
    #[inline]
    pub fn is_batch_ready(&self) -> bool {
        self.hi.is_none() && self.blocks == 0 && self.step == [0.0; 4] && self.curve.len() == 256
    }
    /// Returns the curve's raw data address when it is a 256-point table, for
    /// O(1) homogeneous batch grouping across voices.
    #[must_use]
    #[inline]
    pub fn curve_id(&self) -> usize {
        if self.curve.len() == 256 {
            self.curve.as_ptr() as usize
        } else {
            0
        }
    }
    /// Drives 4 stereo voices in lockstep using 8-lane AVX2+FMA SoA batching
    /// when all 4 voices are settled and share the same 256-point curve.
    #[inline]
    pub fn process_batch_4(mut units: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        let cid0 = units[0].curve_id();
        if cid0 == 0
            || !units
                .iter()
                .all(|u| u.is_batch_ready() && u.curve_id() == cid0)
        {
            for (u, buf) in units.iter_mut().zip(io.iter_mut()) {
                u.process(buf);
            }
            return;
        }
        let total = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if total == 0 {
            return;
        }
        let mut gains = [[0.0f32; 4]; 4];
        let mut splits = [[0.0f32; 4]; 4];
        let mut smooths = [[0.0f32; 4]; 4];
        for (v, u) in units.iter_mut().enumerate() {
            u.gain = u.target;
            u.frames = BLOCK.saturating_sub((total as u32) % BLOCK);
            if let (Some(g), Some(sp), Some(sm)) =
                (gains.get_mut(v), splits.get_mut(v), smooths.get_mut(v))
            {
                *g = u.gain;
                *sp = u.split;
                *sm = u.smooth;
            }
        }
        let [u0, u1, u2, u3] = &mut units;
        let [b0, b1, b2, b3] = &mut io;
        if let Some(table) = u0.curve.as_ref().first_chunk::<256>()
            && let (Some(s0), Some(s1), Some(s2), Some(s3)) = (
                b0.get_mut(..total),
                b1.get_mut(..total),
                b2.get_mut(..total),
                b3.get_mut(..total),
            )
        {
            kontra_dsp_core::simd::drive::overdrive_4voice_chunk(
                [&mut u0.ch, &mut u1.ch, &mut u2.ch, &mut u3.ch],
                [s0, s1, s2, s3],
                gains,
                splits,
                smooths,
                table,
            );
        }
        for u in &mut units {
            u.flush_ch();
        }
    }
    /// Drives 8 stereo voices in lockstep using 16-lane AVX-512 SoA batching
    /// when available (else 2x 4-voice AVX2).
    #[inline]
    pub fn process_batch_8(mut units: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        let cid0 = units[0].curve_id();
        if cid0 == 0
            || !units
                .iter()
                .all(|u| u.is_batch_ready() && u.curve_id() == cid0)
        {
            for (u, buf) in units.iter_mut().zip(io.iter_mut()) {
                u.process(buf);
            }
            return;
        }
        let total = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if total == 0 {
            return;
        }
        let mut gains = [[0.0f32; 4]; 8];
        let mut splits = [[0.0f32; 4]; 8];
        let mut smooths = [[0.0f32; 4]; 8];
        for (v, u) in units.iter_mut().enumerate() {
            u.gain = u.target;
            u.frames = BLOCK.saturating_sub((total as u32) % BLOCK);
            if let (Some(g), Some(sp), Some(sm)) =
                (gains.get_mut(v), splits.get_mut(v), smooths.get_mut(v))
            {
                *g = u.gain;
                *sp = u.split;
                *sm = u.smooth;
            }
        }
        let [u0, u1, u2, u3, u4, u5, u6, u7] = &mut units;
        let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
        if let Some(table) = u0.curve.as_ref().first_chunk::<256>()
            && let (Some(s0), Some(s1), Some(s2), Some(s3), Some(s4), Some(s5), Some(s6), Some(s7)) = (
                b0.get_mut(..total),
                b1.get_mut(..total),
                b2.get_mut(..total),
                b3.get_mut(..total),
                b4.get_mut(..total),
                b5.get_mut(..total),
                b6.get_mut(..total),
                b7.get_mut(..total),
            )
        {
            kontra_dsp_core::simd::drive::overdrive_8voice_chunk(
                [
                    &mut u0.ch, &mut u1.ch, &mut u2.ch, &mut u3.ch, &mut u4.ch, &mut u5.ch,
                    &mut u6.ch, &mut u7.ch,
                ],
                [s0, s1, s2, s3, s4, s5, s6, s7],
                gains,
                splits,
                smooths,
                table,
            );
        }
        for u in &mut units {
            u.flush_ch();
        }
    }
    /// Silence, the gains ramping in again.
    pub fn reset(&mut self) {
        self.ch = [[[0.0; 4]; 8]; 2];
        if let Some(hi) = self.hi.as_mut() {
            match hi {
                HiRate::TwoX(hb) => *hb = HiBand::new(),
                HiRate::FourX(outer, inner) => {
                    *outer = HiBand::new();
                    *inner = HiBand::new();
                }
            }
        }
        (self.gain, self.blocks, self.frames) = ([0.0; 4], self.ramp, 0);
        let frames = (self.ramp * BLOCK) as f32;
        self.step = self.target.map(|t| t / frames);
    }
}
#[inline(always)]
fn lookup_curve(curve: &[f32], m: f32) -> f32 {
    let m = if m.is_nan() {
        128.0
    } else {
        m.clamp(0.0, 255.0)
    };
    let i = m as usize;
    let a = curve.get(i).copied().unwrap_or(0.0);
    let b = curve.get(i + 1).copied().unwrap_or(a);
    a.algebraic_add((b.algebraic_sub(a)).algebraic_mul(m - i as f32))
}
#[inline(always)]
fn cubic_phase([a0, a1, a2, a3]: Lanes, u: Lanes) -> f32 {
    a1.algebraic_mul(u[1])
        .algebraic_add(a3.algebraic_mul(u[3]))
        .algebraic_add(a0.algebraic_mul(u[0]).algebraic_add(a2.algebraic_mul(u[2])))
        .algebraic_add(128.0)
}
#[inline(always)]
fn sample_core(
    l: &mut [Lanes; 8],
    x: f32,
    g: Lanes,
    split: Lanes,
    smooth: Lanes,
    mut look: impl FnMut(f32) -> f32,
) -> f32 {
    let [p, s, q, a, e, h0, h1, h2] = l;
    p[1] = x;
    let d0 = p[0].algebraic_sub(s[0]);
    let d1 = p[1].algebraic_sub(s[1]);
    let d2 = p[2].algebraic_sub(s[2]);
    *s = [
        s[0].algebraic_add(d0.algebraic_mul(split[0])),
        s[1].algebraic_add(d1.algebraic_mul(split[1])),
        s[2].algebraic_add(d2.algebraic_mul(split[2])),
        s[3],
    ];
    let v0 = d0.algebraic_mul(g[0]);
    let v1 = d1.algebraic_mul(g[1]);
    let v2 = d2.algebraic_mul(g[2]);
    let qn1 = q[0];
    *q = [q[2], qn1, q[3], v1];
    a[0] = v0;
    let av = *a;
    let [a0, a1, a2, _] = av;
    let y = [
        look(a1.algebraic_add(128.0)),
        look(cubic_phase(av, UP1)),
        look(cubic_phase(av, UP2)),
        look(cubic_phase(av, UP3)),
    ];
    let acc0 = y[0]
        .algebraic_mul(C0[0])
        .algebraic_add(h0[0].algebraic_mul(C1[0]))
        .algebraic_add(h1[0].algebraic_mul(C2[0]))
        .algebraic_add(h2[0].algebraic_mul(C3[0]));
    let acc1 = y[1]
        .algebraic_mul(C0[1])
        .algebraic_add(h0[1].algebraic_mul(C1[1]))
        .algebraic_add(h1[1].algebraic_mul(C2[1]))
        .algebraic_add(h2[1].algebraic_mul(C3[1]));
    let acc2 = y[2]
        .algebraic_mul(C0[2])
        .algebraic_add(h0[2].algebraic_mul(C1[2]))
        .algebraic_add(h1[2].algebraic_mul(C2[2]))
        .algebraic_add(h2[2].algebraic_mul(C3[2]));
    let acc3 = h0[3].algebraic_mul(C1_L3);
    (*h2, *h1, *h0) = (*h1, *h0, y);
    let f = acc1
        .algebraic_add(acc3)
        .algebraic_add(acc0.algebraic_add(acc2));
    *a = [a0, a0, a1, a2];
    let e0 =
        e[0].algebraic_add((v0.algebraic_mul(v0).algebraic_sub(e[0])).algebraic_mul(smooth[0]));
    let e1 = e[1].algebraic_add((f.algebraic_sub(e[1])).algebraic_mul(smooth[1]));
    let e2 = e[2].algebraic_add((v2.algebraic_sub(e[2])).algebraic_mul(smooth[2]));
    *e = [e0, e1, e2, e[3]];
    let fed = qn1.algebraic_add(e1);
    *p = [d1, d1, fed, fed];
    e2
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tail_never_goes_subnormal() {
        static CURVE: std::sync::LazyLock<[f32; 256]> =
            std::sync::LazyLock::new(|| std::array::from_fn(|i| (i as f32 - 128.0) / 128.0));
        let v = Voicing {
            split_hz: [20.0; 3],
            smooth_hz: [20.0; 3],
            drive: 0.5,
            mix: 0.5,
            level: 0.5,
            curve: Cow::Borrowed(CURVE.as_slice()),
        };
        let mut o = Overdrive::new(v, 48_000);
        let mut burst = [[0.5f32; 2]; 4800];
        o.process(&mut burst);
        let mut silence = [[0.0f32; 2]; 48_000];
        for _ in 0..2 {
            o.process(&mut silence);
        }
        let flat = o.ch.as_flattened().as_flattened();
        assert!(flat.iter().all(|v| *v == 0.0 || v.is_normal()));
    }

    #[test]
    fn a_sine_matches_the_native_core() {
        let bytes = include_bytes!("../tests/fixtures/skreamer.f32le");
        let mut curve = [0.0; 256];
        for (c, b) in curve.iter_mut().zip(bytes.as_chunks::<8>().0) {
            *c = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        }
        let curve: Cow<'static, [f32]> = Cow::Owned(curve.to_vec());
        let table = |i: f32| (i / 60.0 - 20.0).exp2();
        let hz = |c: f32| c * f32::from_bits(0x40c9_0e56) / TAU;
        let cases: [([f32; 5], [f32; 16]); 2] = [
            (
                [0.5; 5],
                [
                    0.232_342_91,
                    0.239_326_22,
                    0.246_271_86,
                    0.253_179_55,
                    0.260_048_75,
                    0.266_879_14,
                    0.273_670_44,
                    0.280_421_47,
                    0.287_130_54,
                    0.293_795_68,
                    0.300_414_83,
                    0.306_985_7,
                    0.313_505_6,
                    0.319_971_62,
                    0.326_380_8,
                    0.332_729_97,
                ],
            ),
            (
                [0.2, 1.0, 0.8, 0.3, 0.9],
                [
                    -0.399_847_54,
                    -0.355_867_6,
                    -0.312_060_54,
                    -0.268_421_05,
                    -0.224_945_72,
                    -0.181_632_9,
                    -0.138_482_66,
                    -0.095_496_58,
                    -0.052_677_79,
                    -0.010_030_765,
                    0.032_438_684,
                    0.074_723_55,
                    0.116_815_67,
                    0.158_705_86,
                    0.200_383_9,
                    0.241_838_7,
                ],
            ),
        ];
        for ([tone, drive, bass, bright, mix], native) in cases {
            let v = Voicing {
                split_hz: [
                    hz(table(570.0 - 400.0 * bass + 1_381.881_6)),
                    129.429_81 / TAU,
                    28.901_8 / TAU,
                ],
                smooth_hz: [
                    50.264 / TAU,
                    hz(table(200.0 * bright + 650.0 - 200.0 * drive + 1_381.881_6)),
                    hz(table(tone * tone * 225.0 + 1_716.881_6)),
                ],
                drive: table(199.315_67 * drive + 1_550.795_7) * 4.0,
                mix: table(398.631_35 * mix + 1_070.444_8) * 0.5,
                level: 0.447,
                curve: curve.clone(),
            };
            let mut o = Overdrive::new(v, 48_000);
            let mut io: Vec<[f32; 2]> = (0..976)
                .map(|t| {
                    let x = (0.5 * (std::f64::consts::TAU * 200.0 * f64::from(t) / 48_000.0).sin())
                        as f32;
                    [x, x]
                })
                .collect();
            o.process(&mut io);
            for (got, want) in io[960..].iter().zip(native) {
                assert!(
                    (got[0] - want).abs() < 1e-5 && got[0] == got[1],
                    "{got:?} vs {want}"
                );
            }
        }
    }

    #[test]
    fn batch_4_and_8_match_single_voice_overdrive_oracle() {
        static CURVE: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
            std::array::from_fn(|i| ((i as f32 - 128.0) / 36.0).tanh() * 0.72)
        });
        let make = |v: usize| {
            let mut o = Overdrive::new(
                Voicing {
                    split_hz: [220.0 + v as f32 * 30.0, 20.6, 4.6],
                    smooth_hz: [8.0, 1100.0 + v as f32 * 120.0, 3200.0 + v as f32 * 250.0],
                    drive: 4.0 + v as f32 * 0.5,
                    mix: 0.4,
                    level: 0.447,
                    curve: Cow::Borrowed(CURVE.as_slice()),
                },
                48_000,
            );
            let mut warm = [[0.0f32; 2]; 640];
            o.process(&mut warm);
            assert!(o.is_batch_ready());
            o
        };
        let mut ref_units: [Overdrive; 8] = std::array::from_fn(make);
        let mut b4_units: [Overdrive; 4] = std::array::from_fn(make);
        let mut b8_units = ref_units.clone();

        let src: Vec<Vec<[f32; 2]>> = (0..8)
            .map(|v| {
                (0..128)
                    .map(|i| {
                        let t = (i as f32 + v as f32 * 5.0) * 0.12;
                        [0.45 * t.sin(), 0.4 * (t * 1.37).cos()]
                    })
                    .collect()
            })
            .collect();

        let mut ref_io = src.clone();
        for (u, io) in ref_units.iter_mut().zip(&mut ref_io) {
            u.process(io);
        }

        let mut io4: Vec<Vec<[f32; 2]>> = src.iter().take(4).cloned().collect();
        {
            let [u0, u1, u2, u3] = &mut b4_units;
            if let [b0, b1, b2, b3] = io4.as_mut_slice() {
                Overdrive::process_batch_4([u0, u1, u2, u3], [b0, b1, b2, b3]);
            }
        }
        let err4 = io4
            .iter()
            .zip(&ref_io)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err4 < 1e-5, "Overdrive::process_batch_4 err={err4:e}");

        let mut io8 = src;
        {
            let [u0, u1, u2, u3, u4, u5, u6, u7] = &mut b8_units;
            if let [b0, b1, b2, b3, b4, b5, b6, b7] = io8.as_mut_slice() {
                Overdrive::process_batch_8(
                    [u0, u1, u2, u3, u4, u5, u6, u7],
                    [b0, b1, b2, b3, b4, b5, b6, b7],
                );
            }
        }
        let err8 = io8
            .iter()
            .zip(&ref_io)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err8 < 1e-5, "Overdrive::process_batch_8 err={err8:e}");
    }
}
